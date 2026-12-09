//! What happens to one track: skip if already stored → reuse a local copy, or
//! download → tag → keep a local copy → upload.
//!
//! Both ends are the resume state: an object in the destination means "done", a
//! file in the local folder means "downloaded". Nothing else needs recording, so
//! a run can stop at any point and the next one carries on from there.

use std::path::PathBuf;

use anyhow::{Context, Result};
use tempfile::TempDir;

use crate::downloader::{Downloaded, YtDlp};
use crate::format::AudioFormat;
use crate::storage::Storage;
use crate::tagger;
use crate::track::Track;

#[derive(Debug, Clone)]
pub enum Outcome {
    /// `reused`: sent from a local copy instead of downloaded again.
    /// `source`: the page a fresh download came from.
    Uploaded {
        key: String,
        bytes: u64,
        reused: bool,
        source: Option<String>,
    },
    AlreadyStored,
    NotFound,
    Failed(String),
}

pub struct Pipeline {
    downloader: YtDlp,
    storage: Storage,
    format: AudioFormat,
    /// Local copy of every file, same layout as the destination. Finished downloads
    /// are moved here before uploading, so a failed or interrupted upload never
    /// costs a second download. `None` when the destination itself is local.
    local_dir: Option<PathBuf>,
}

impl Pipeline {
    pub fn new(
        downloader: YtDlp,
        storage: Storage,
        format: AudioFormat,
        local_dir: Option<PathBuf>,
    ) -> Self {
        Self {
            downloader,
            storage,
            format,
            local_dir,
        }
    }

    /// Never fails: errors become `Outcome::Failed` so one bad track can't stop the run.
    pub async fn run(&self, track: &Track) -> Outcome {
        self.try_run(track)
            .await
            .unwrap_or_else(|e| Outcome::Failed(format!("{e:#}")))
    }

    async fn try_run(&self, track: &Track) -> Result<Outcome> {
        let key = self.storage.key(track, self.format)?;
        if self.storage.exists(&key).await? {
            return Ok(Outcome::AlreadyStored);
        }
        if let Some(copy) = self.local_copy(track) {
            let bytes = self.storage.upload(&key, &copy, self.format).await?;
            return Ok(Outcome::Uploaded {
                key: key.to_string(),
                bytes,
                reused: true,
                source: None,
            });
        }

        // Removed (with any partial download) when it goes out of scope.
        let workdir = self.workdir()?;
        let Some(Downloaded { file, source }) =
            self.downloader.download(track, workdir.path()).await?
        else {
            return Ok(Outcome::NotFound);
        };

        let (tag_file, tag_track) = (file.clone(), track.clone());
        tokio::task::spawn_blocking(move || tagger::apply(&tag_file, &tag_track))
            .await
            .context("tagging task panicked")??;

        let file = match self.local_path(track) {
            Some(keep) => {
                if let Some(parent) = keep.parent() {
                    tokio::fs::create_dir_all(parent).await?;
                }
                tokio::fs::rename(&file, &keep)
                    .await
                    .with_context(|| format!("saving {}", keep.display()))?;
                keep
            }
            None => file,
        };

        let bytes = self.storage.upload(&key, &file, self.format).await?;
        Ok(Outcome::Uploaded {
            key: key.to_string(),
            bytes,
            reused: false,
            source,
        })
    }

    fn local_path(&self, track: &Track) -> Option<PathBuf> {
        let dir = self.local_dir.as_ref()?;
        Some(dir.join(format!("{}.{}", track.path_stem, self.format.ext())))
    }

    fn local_copy(&self, track: &Track) -> Option<PathBuf> {
        self.local_path(track).filter(|path| path.is_file())
    }

    /// Scratch space for one download. Inside the local folder when there is one,
    /// so the finished file is moved into place with an atomic same-disk rename.
    fn workdir(&self) -> Result<TempDir> {
        let builder = tempfile::Builder::new().prefix(".partial-").clone();
        match &self.local_dir {
            Some(dir) => builder.tempdir_in(dir),
            None => builder.tempdir(),
        }
        .context("creating temp dir")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn track() -> Track {
        Track {
            id: 7,
            title: "לכה דודי".into(),
            artist: Some("Aaron Razel".into()),
            album_artist: None,
            album: Some("להיות מחובר".into()),
            genre: None,
            duration: None,
            track_number: Some(4),
            track_count: None,
            disc_number: None,
            disc_count: None,
            year: None,
            compilation: false,
            path_stem: "aaron-razel/lihyot-mechubar/04-lecha-dodi".into(),
        }
    }

    #[tokio::test]
    async fn uploads_local_copy_instead_of_downloading() {
        let (dest, copies) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let rel = "aaron-razel/lihyot-mechubar/04-lecha-dodi.mp3";
        std::fs::create_dir_all(copies.path().join(rel).parent().unwrap()).unwrap();
        std::fs::write(copies.path().join(rel), b"ID3 fake").unwrap();

        let pipeline = Pipeline::new(
            YtDlp::unavailable(AudioFormat::Mp3),
            Storage::local(dest.path()).unwrap(),
            AudioFormat::Mp3,
            Some(copies.path().to_path_buf()),
        );

        match pipeline.run(&track()).await {
            Outcome::Uploaded { bytes, reused, .. } => assert_eq!((bytes, reused), (8, true)),
            other => panic!("expected upload, got {other:?}"),
        }
        assert!(dest.path().join(rel).is_file());
        assert!(matches!(
            pipeline.run(&track()).await,
            Outcome::AlreadyStored
        ));
    }
}
