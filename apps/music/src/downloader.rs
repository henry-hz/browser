//! Finds and downloads one track with `yt-dlp` from the uv-managed environment,
//! so the Python tooling (yt-dlp, its JS-challenge solver and deno) stays pinned
//! in `uv.lock`.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::{Output, Stdio};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use tokio::process::Command;

use crate::format::AudioFormat;
use crate::track::Track;

/// Search results inspected per source before giving up on it.
const CANDIDATES: u32 = 5;
/// yt-dlp exit code when `--max-downloads` stopped it: our success path.
const EXIT_MAX_DOWNLOADS: i32 = 101;
/// Output file name (without extension) inside the per-job directory.
const OUTPUT_NAME: &str = "audio";
/// Crops YouTube's 16:9 thumbnails to square cover art.
const SQUARE_COVER: &str =
    r#"ThumbnailsConvertor+FFmpeg_o:-c:v mjpeg -vf crop="'min(iw,ih)':'min(iw,ih)'""#;

/// Where to look for a track, in order. YouTube Music's "songs" results are
/// the official album tracks; plain YouTube catches everything else.
#[derive(Debug, Clone, Copy)]
enum Source {
    YoutubeMusic,
    Youtube,
}

impl Source {
    const ALL: [Source; 2] = [Source::YoutubeMusic, Source::Youtube];

    fn search_url(self, query: &str) -> String {
        match self {
            Source::YoutubeMusic => {
                let q: String = form_urlencoded::byte_serialize(query.as_bytes()).collect();
                format!("https://music.youtube.com/search?q={q}#songs")
            }
            Source::Youtube => format!("ytsearch{CANDIDATES}:{query}"),
        }
    }
}

/// A finished download.
#[derive(Debug)]
pub struct Downloaded {
    pub file: PathBuf,
    /// The page the audio came from, when yt-dlp reported it.
    pub source: Option<String>,
}

#[derive(Debug, Clone)]
pub struct YtDlp {
    /// `bin` directory of the uv environment: yt-dlp and deno live here.
    bin_dir: PathBuf,
    /// `PATH` for yt-dlp, with `bin_dir` first so it finds deno.
    path_env: OsString,
    format: AudioFormat,
    duration_tolerance: Duration,
    extra_args: Vec<String>,
}

impl YtDlp {
    /// Asks uv where the environment of `tools_project` lives. yt-dlp is then run
    /// from there directly rather than through `uv run`, which would sit between
    /// us and the Python process: killing it on abort would orphan yt-dlp.
    pub async fn locate(
        tools_project: &Path,
        format: AudioFormat,
        duration_tolerance: Duration,
        extra_args: Vec<String>,
    ) -> Result<Self> {
        let out = Command::new("uv")
            .arg("run")
            .arg("--project")
            .arg(tools_project)
            .args(["--no-sync", "--quiet", "python", "-c"])
            .arg("import sysconfig; print(sysconfig.get_path('scripts'))")
            .stdin(Stdio::null())
            .output()
            .await
            .context("running `uv` (is it installed?)")?;
        if !out.status.success() {
            bail!(
                "no uv environment in {}, run `make setup`: {}",
                tools_project.display(),
                error_summary(&out)
            );
        }
        let bin_dir = PathBuf::from(String::from_utf8_lossy(&out.stdout).trim());

        let inherited = std::env::var_os("PATH").unwrap_or_default();
        let path_env = std::env::join_paths(
            std::iter::once(bin_dir.clone()).chain(std::env::split_paths(&inherited)),
        )
        .context("building PATH for yt-dlp")?;

        Ok(Self {
            bin_dir,
            path_env,
            format,
            duration_tolerance,
            extra_args,
        })
    }

    /// A downloader pointing nowhere, for tests that must not reach the network.
    #[cfg(test)]
    pub fn unavailable(format: AudioFormat) -> Self {
        Self {
            bin_dir: "/nonexistent".into(),
            path_env: OsString::new(),
            format,
            duration_tolerance: Duration::from_secs(15),
            extra_args: Vec::new(),
        }
    }

    /// Verifies that yt-dlp and ffmpeg run; returns the yt-dlp version.
    pub async fn check(&self) -> Result<String> {
        let out = self
            .command()
            .arg("--version")
            .output()
            .await
            .with_context(|| {
                format!(
                    "yt-dlp not found in {}, run `make setup`",
                    self.bin_dir.display()
                )
            })?;
        if !out.status.success() {
            bail!("yt-dlp does not run: {}", error_summary(&out));
        }
        let ffmpeg = Command::new("ffmpeg")
            .arg("-version")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .await;
        if !ffmpeg.is_ok_and(|s| s.success()) {
            bail!("ffmpeg is required for audio conversion (brew install ffmpeg)");
        }
        Ok(String::from_utf8_lossy(&out.stdout).trim().to_owned())
    }

    /// Downloads the best match for `track` into `dir`.
    /// `Ok(None)` means no source had a result within the duration tolerance.
    pub async fn download(&self, track: &Track, dir: &Path) -> Result<Option<Downloaded>> {
        let expected = dir.join(format!("{OUTPUT_NAME}.{}", self.format.ext()));
        let mut last_error = None;

        for source in Source::ALL {
            let out = self
                .command()
                .args(self.args(source, track, dir))
                .output()
                .await
                .context("spawning yt-dlp")?;

            if expected.is_file() {
                return Ok(Some(Downloaded {
                    file: expected,
                    source: source_url(&out.stdout),
                }));
            }
            let code = out.status.code();
            if code != Some(0) && code != Some(EXIT_MAX_DOWNLOADS) {
                last_error = Some(format!("{source:?}: {}", error_summary(&out)));
            }
        }

        match last_error {
            Some(err) => bail!("yt-dlp failed ({err})"),
            None => Ok(None),
        }
    }

    fn command(&self) -> Command {
        let mut cmd = Command::new(self.bin_dir.join("yt-dlp"));
        cmd.env("PATH", &self.path_env)
            .stdin(Stdio::null())
            // Killed if we abort (second Ctrl-C) ...
            .kill_on_drop(true);
        // ... but a terminal Ctrl-C reaches only us, so in-flight tracks can finish.
        #[cfg(unix)]
        cmd.process_group(0);
        cmd
    }

    fn args(&self, source: Source, track: &Track, dir: &Path) -> Vec<String> {
        let mut args = vec![
            source.search_url(&track.search_query()),
            "--playlist-items".into(),
            format!("1:{CANDIDATES}"),
            "--max-downloads".into(),
            "1".into(),
            "--match-filter".into(),
            self.match_filter(track),
            "--format".into(),
            "bestaudio/best".into(),
            "--extract-audio".into(),
            "--audio-format".into(),
            self.format.ext().into(),
            "--audio-quality".into(),
            "0".into(),
            "--embed-thumbnail".into(),
            "--convert-thumbnails".into(),
            "jpg".into(),
            "--postprocessor-args".into(),
            SQUARE_COVER.into(),
            "--no-progress".into(),
            // The only stdout line: which video was used (kept in the track list).
            "--print".into(),
            "after_move:webpage_url".into(),
            "--no-overwrites".into(),
            "--paths".into(),
            dir.display().to_string(),
            "--output".into(),
            format!("{OUTPUT_NAME}.%(ext)s"),
        ];
        args.extend(self.extra_args.iter().cloned());
        args
    }

    /// Rejects live streams and, when the library knows the length, results whose
    /// duration is off by more than the tolerance (live cuts, music videos, mixes).
    fn match_filter(&self, track: &Track) -> String {
        let mut filter = String::from("!is_live");
        if let Some(duration) = track.duration {
            let secs = duration.as_secs();
            let tolerance = self.duration_tolerance.as_secs();
            let lo = secs.saturating_sub(tolerance);
            let hi = secs + tolerance;
            filter.push_str(&format!(" & duration >= {lo} & duration <= {hi}"));
        }
        filter
    }
}

/// The URL printed by `--print after_move:webpage_url`.
fn source_url(stdout: &[u8]) -> Option<String> {
    String::from_utf8_lossy(stdout)
        .lines()
        .map(str::trim)
        .rfind(|l| l.starts_with("https://"))
        .map(str::to_owned)
}

/// The most useful line of a failed run: the last `ERROR:` line, else the last line.
fn error_summary(out: &Output) -> String {
    let stderr = String::from_utf8_lossy(&out.stderr);
    let lines: Vec<&str> = stderr
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect();
    let line = lines
        .iter()
        .rev()
        .find(|l| l.starts_with("ERROR:"))
        .or(lines.last())
        .copied()
        .unwrap_or("no output");
    let status = out
        .status
        .code()
        .map_or_else(|| "killed by signal".to_owned(), |c| format!("exit {c}"));
    format!("{status}: {}", line.chars().take(300).collect::<String>())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn track(duration: Option<Duration>) -> Track {
        Track {
            id: 1,
            title: "Café & Co".into(),
            artist: Some("Ana".into()),
            album_artist: None,
            album: None,
            genre: None,
            duration,
            track_number: None,
            track_count: None,
            disc_number: None,
            disc_count: None,
            year: None,
            compilation: false,
            path_stem: String::new(),
        }
    }

    fn ytdlp() -> YtDlp {
        YtDlp {
            bin_dir: ".venv/bin".into(),
            path_env: ".venv/bin".into(),
            format: AudioFormat::Mp3,
            duration_tolerance: Duration::from_secs(15),
            extra_args: vec!["--cookies-from-browser".into(), "chrome".into()],
        }
    }

    #[test]
    fn source_url_is_the_last_printed_url() {
        assert_eq!(
            source_url(b"noise\nhttps://music.youtube.com/watch?v=abc\n").as_deref(),
            Some("https://music.youtube.com/watch?v=abc")
        );
        assert_eq!(source_url(b""), None);
    }

    #[test]
    fn search_urls_are_encoded_per_source() {
        assert_eq!(
            Source::YoutubeMusic.search_url("Ana Café & Co"),
            "https://music.youtube.com/search?q=Ana+Caf%C3%A9+%26+Co#songs"
        );
        assert_eq!(Source::Youtube.search_url("Ana Café"), "ytsearch5:Ana Café");
    }

    #[test]
    fn match_filter_brackets_library_duration() {
        let y = ytdlp();
        assert_eq!(
            y.match_filter(&track(Some(Duration::from_millis(200_900)))),
            "!is_live & duration >= 185 & duration <= 215"
        );
        assert_eq!(
            y.match_filter(&track(Some(Duration::from_secs(5)))),
            "!is_live & duration >= 0 & duration <= 20"
        );
        assert_eq!(y.match_filter(&track(None)), "!is_live");
    }

    #[test]
    fn args_target_job_dir_and_append_extra_args() {
        let args = ytdlp().args(Source::Youtube, &track(None), Path::new("/tmp/job"));
        assert_eq!(args[0], "ytsearch5:Ana Café & Co");
        let paths = args.iter().position(|a| a == "--paths").unwrap();
        assert_eq!(args[paths + 1], "/tmp/job");
        assert!(args.ends_with(&["--cookies-from-browser".into(), "chrome".into()]));
    }
}
