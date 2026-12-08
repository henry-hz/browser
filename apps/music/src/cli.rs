use std::num::NonZeroUsize;
use std::path::PathBuf;

use clap::{Args, Parser, Subcommand, ValueEnum};

use crate::format::AudioFormat;
use crate::manifest::Status;

/// Keep a music folder in step with a Cloudflare R2 bucket (`sync`), and fill the
/// bucket from an Apple Music library export with yt-dlp (`upload`).
#[derive(Debug, Parser)]
#[command(version)]
pub struct Cli {
    /// Library export (Music → File → Library → Export Library…)
    #[arg(
        long,
        global = true,
        default_value = "Library.xml",
        env = "MUSICSYNC_LIBRARY"
    )]
    pub library: PathBuf,

    /// Hand-written Latin spellings for file names: `original<TAB>latin` per line
    #[arg(
        long,
        global = true,
        default_value = "transliterations.tsv",
        env = "MUSICSYNC_TRANSLITERATIONS"
    )]
    pub transliterations: PathBuf,

    /// Track list: every song with its status (pending, downloaded, uploaded, ...)
    #[arg(
        long,
        global = true,
        default_value = "musicsync-state.json",
        env = "MUSICSYNC_STATE"
    )]
    pub state: PathBuf,

    #[command(subcommand)]
    pub command: Command,
}

#[derive(Debug, Subcommand)]
pub enum Command {
    /// Make the music folder match the bucket. Never changes the bucket
    Sync(MirrorArgs),
    /// Download the library's tracks not done yet from YouTube and upload them to the bucket
    Upload(UploadArgs),
    /// Rebuild the track list from the library, the bucket and the local folder (no downloads)
    Scan(StorageArgs),
    /// Show the track list: totals per status, or the tracks with one status
    Status(StatusArgs),
    /// Print the library tracks a selection covers, with their file paths
    List(Selection),
    /// Print the library's playlists
    Playlists,
}

#[derive(Debug, Args)]
pub struct Selection {
    /// Only tracks from this playlist
    #[arg(long)]
    pub playlist: Option<String>,

    /// Process at most N tracks
    #[arg(long, value_name = "N")]
    pub limit: Option<usize>,
}

#[derive(Debug, Args)]
pub struct MirrorArgs {
    /// Folder to keep in step with the bucket
    #[arg(long, default_value_os_t = music_dir())]
    pub out_dir: PathBuf,

    /// Key prefix (folder) inside the R2 bucket, e.g. "music"
    #[arg(long, default_value = "", env = "R2_PREFIX")]
    pub prefix: String,

    /// Files downloaded in parallel
    #[arg(short, long, default_value = "5", env = "MUSICSYNC_JOBS")]
    pub jobs: NonZeroUsize,

    /// Say what would be downloaded and deleted, without doing it
    #[arg(long)]
    pub dry_run: bool,
}

/// `~/Music` of whoever runs the program.
fn music_dir() -> PathBuf {
    std::env::home_dir().unwrap_or_default().join("Music")
}

/// Where files go and what they are called.
#[derive(Debug, Args)]
pub struct StorageArgs {
    /// Where finished files go; R2 reads credentials from the environment / .env
    #[arg(long, value_enum, default_value_t = Destination::R2)]
    pub dest: Destination,

    /// Local folder. --dest local: the destination. --dest r2: every download is
    /// kept here too, and files already here are uploaded without downloading again.
    #[arg(long, default_value_os_t = music_dir())]
    pub out_dir: PathBuf,

    /// Key prefix (folder) inside the R2 bucket, e.g. "music"
    #[arg(long, default_value = "", env = "R2_PREFIX")]
    pub prefix: String,

    #[arg(long, value_enum, default_value_t = AudioFormat::Mp3)]
    pub format: AudioFormat,
}

#[derive(Debug, Args)]
pub struct UploadArgs {
    #[command(flatten)]
    pub selection: Selection,

    #[command(flatten)]
    pub storage: StorageArgs,

    /// Tracks processed in parallel
    #[arg(short, long, default_value = "5", env = "MUSICSYNC_JOBS")]
    pub jobs: NonZeroUsize,

    /// Search again for tracks marked not-found (skipped by default)
    #[arg(long)]
    pub retry_not_found: bool,

    /// Upload again tracks that were deleted from the bucket (skipped by default)
    #[arg(long)]
    pub retry_removed: bool,

    /// Max difference in seconds between the library duration and a search result
    #[arg(long, default_value_t = 15, value_name = "SECS")]
    pub duration_tolerance: u64,

    /// Extra argument for yt-dlp, repeatable: --yt-dlp-arg=--cookies-from-browser --yt-dlp-arg=chrome
    #[arg(long = "yt-dlp-arg", value_name = "ARG", allow_hyphen_values = true)]
    pub yt_dlp_args: Vec<String>,

    /// uv project that provides yt-dlp (directory with pyproject.toml)
    #[arg(long, default_value = ".", env = "MUSICSYNC_TOOLS")]
    pub tools: PathBuf,
}

#[derive(Debug, Args)]
pub struct StatusArgs {
    /// List the tracks with this status instead of the totals
    #[arg(long, value_enum)]
    pub show: Option<Status>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum Destination {
    /// Cloudflare R2 bucket
    R2,
    /// Local directory (--out-dir)
    Local,
}
