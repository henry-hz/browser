//! The track list (`musicsync-state.json`): every song of the library with what
//! has happened to it — downloaded, uploaded, not found, failed — so a run can stop
//! at any point and the next one continues where it left off.
//!
//! The list is never trusted blindly: before each sync or scan it is checked against
//! what really exists (the bucket listing and the local folder), then updated as
//! tracks finish. Deleting the file only loses history, never progress.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use anyhow::{Context, Result, bail};
use clap::ValueEnum;
use serde::{Deserialize, Serialize};

use crate::pipeline::Outcome;
use crate::track::Track;

const VERSION: u32 = 1;
/// Save after this many finished tracks; a hard abort loses at most these
/// records, and the next run re-checks reality anyway.
const SAVE_EVERY: usize = 10;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ValueEnum)]
#[serde(rename_all = "kebab-case")]
pub enum Status {
    /// Nothing done yet.
    Pending,
    /// Saved in the local folder, not (yet) in the bucket.
    Downloaded,
    /// In the bucket.
    Uploaded,
    /// Was in the bucket and has been deleted from it; not uploaded again.
    Removed,
    /// No search result matched the library duration.
    NotFound,
    /// The last attempt failed; see `error`.
    Failed,
}

impl Status {
    pub const ALL: [Status; 6] = [
        Status::Uploaded,
        Status::Downloaded,
        Status::Pending,
        Status::NotFound,
        Status::Failed,
        Status::Removed,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Status::Pending => "pending",
            Status::Downloaded => "downloaded",
            Status::Uploaded => "uploaded",
            Status::Removed => "removed",
            Status::NotFound => "not-found",
            Status::Failed => "failed",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Entry {
    /// Track ID in Library.xml.
    pub id: u64,
    pub artist: String,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub album: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_secs: Option<u64>,
    /// File path, relative to the local folder and to the bucket prefix.
    pub path: String,
    pub status: Status,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub downloaded_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub uploaded_at: Option<String>,
    /// When the track was first seen to be gone from the bucket.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub removed_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bytes: Option<u64>,
    /// The YouTube page the audio came from.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    /// Why the last attempt produced no file, or why its upload failed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error_at: Option<String>,
}

impl Entry {
    fn new(track: &Track, path: String) -> Self {
        Self {
            id: track.id,
            artist: track.artist().to_owned(),
            title: track.title.clone(),
            album: track.album.clone(),
            duration_secs: track.duration.map(|d| d.as_secs()),
            path,
            status: Status::Pending,
            downloaded_at: None,
            uploaded_at: None,
            removed_at: None,
            bytes: None,
            source: None,
            error: None,
            error_at: None,
        }
    }

    /// Derives `status` from the facts: uploaded beats downloaded beats the last
    /// error; an error is dropped once the track is uploaded.
    fn settle(&mut self) {
        self.status = if self.uploaded_at.is_some() {
            self.error = None;
            self.error_at = None;
            Status::Uploaded
        } else if self.removed_at.is_some() {
            Status::Removed
        } else if self.downloaded_at.is_some() {
            Status::Downloaded
        } else if self.error.is_some() && matches!(self.status, Status::NotFound | Status::Failed) {
            self.status
        } else {
            Status::Pending
        };
    }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Summary {
    pub total: usize,
    pub uploaded: usize,
    pub downloaded: usize,
    pub pending: usize,
    pub not_found: usize,
    pub failed: usize,
    #[serde(default)]
    pub removed: usize,
}

impl Summary {
    pub fn count(&self, status: Status) -> usize {
        match status {
            Status::Pending => self.pending,
            Status::Downloaded => self.downloaded,
            Status::Uploaded => self.uploaded,
            Status::NotFound => self.not_found,
            Status::Failed => self.failed,
            Status::Removed => self.removed,
        }
    }
}

impl std::fmt::Display for Summary {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{} uploaded, {} downloaded only, {} pending, {} not found, {} failed, {} removed (of {})",
            self.uploaded,
            self.downloaded,
            self.pending,
            self.not_found,
            self.failed,
            self.removed,
            self.total
        )
    }
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct Document {
    version: u32,
    #[serde(default)]
    library: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    destination: Option<String>,
    /// The last bucket checked, kept across runs with a local destination.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    bucket: Option<String>,
    #[serde(default)]
    updated_at: String,
    #[serde(default)]
    summary: Summary,
    #[serde(default)]
    tracks: Vec<Entry>,
}

/// Where files live, for checking what exists and what counts as done.
#[derive(Debug, Clone)]
pub struct Layout {
    /// Folder holding a copy of every downloaded file.
    pub local_dir: PathBuf,
    /// Key prefix in the bucket (e.g. `"music/"`) when the destination is remote;
    /// `None` when the destination is the local folder itself.
    pub remote_prefix: Option<String>,
}

pub struct Manifest {
    path: PathBuf,
    doc: Document,
    index: HashMap<u64, usize>,
    layout: Option<Layout>,
    unsaved: usize,
}

impl Manifest {
    /// Opens the list at `path`; a missing file gives an empty list.
    pub fn load(path: &Path) -> Result<Self> {
        let doc = match std::fs::read(path) {
            Ok(bytes) => {
                let doc: Document = serde_json::from_slice(&bytes)
                    .with_context(|| format!("parsing {}", path.display()))?;
                if doc.version > VERSION {
                    bail!(
                        "{} was written by a newer musicsync (version {})",
                        path.display(),
                        doc.version
                    );
                }
                doc
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Document {
                version: VERSION,
                ..Document::default()
            },
            Err(e) => return Err(e).with_context(|| format!("reading {}", path.display())),
        };
        let mut manifest = Self {
            path: path.to_owned(),
            doc,
            index: HashMap::new(),
            layout: None,
            unsaved: 0,
        };
        manifest.reindex();
        Ok(manifest)
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Makes the list mirror the library: one entry per song, in library order.
    /// Known tracks keep their history; tracks gone from the library are dropped.
    pub fn set_library(&mut self, library: &Path, tracks: &[Track], ext: &str) {
        let mut old: HashMap<u64, Entry> = std::mem::take(&mut self.doc.tracks)
            .into_iter()
            .map(|e| (e.id, e))
            .collect();
        self.doc.library = library.display().to_string();
        self.doc.tracks = tracks
            .iter()
            .map(|track| {
                let path = format!("{}.{ext}", track.path_stem);
                let mut entry = Entry::new(track, path.clone());
                if let Some(previous) = old.remove(&track.id) {
                    // Same file as before: keep its history.
                    if previous.path == path {
                        entry = Entry {
                            artist: entry.artist,
                            title: entry.title,
                            album: entry.album,
                            duration_secs: entry.duration_secs,
                            ..previous
                        };
                    }
                }
                entry
            })
            .collect();
        self.reindex();
    }

    /// Updates every entry from what exists: `remote_keys` (the bucket listing,
    /// ignored for a local destination) and the files in the local folder.
    pub fn reconcile(&mut self, layout: Layout, remote_keys: &HashSet<String>, destination: &str) {
        let now = now();
        // Only the same bucket can tell that something was deleted from it.
        let same_bucket = self.doc.bucket.as_deref() == Some(destination);
        for entry in &mut self.doc.tracks {
            if let Some(prefix) = &layout.remote_prefix {
                let exists = remote_keys.contains(&format!("{prefix}{}", entry.path));
                if exists || !same_bucket {
                    entry.removed_at = None;
                } else if entry.uploaded_at.is_some() {
                    entry.removed_at = Some(now.clone());
                }
                observe(&mut entry.uploaded_at, exists, &now);
            }
            let local = layout.local_dir.join(&entry.path);
            observe(&mut entry.downloaded_at, local.is_file(), &now);
            if entry.bytes.is_none() {
                entry.bytes = std::fs::metadata(&local).ok().map(|m| m.len());
            }
            entry.settle();
        }
        if layout.remote_prefix.is_some() {
            self.doc.bucket = Some(destination.to_owned());
        }
        self.doc.destination = Some(destination.to_owned());
        self.layout = Some(layout);
    }

    /// Whether an upload still has to process this track.
    pub fn needs_work(&self, id: u64, retry_not_found: bool, retry_removed: bool) -> bool {
        let Some(entry) = self.entry(id) else {
            return true;
        };
        let done = match self.layout.as_ref().map(|l| l.remote_prefix.is_some()) {
            Some(false) => entry.downloaded_at.is_some() || entry.uploaded_at.is_some(),
            _ => entry.uploaded_at.is_some(),
        };
        !done
            && (retry_not_found || entry.status != Status::NotFound)
            && (retry_removed || entry.removed_at.is_none())
    }

    /// Records what a sync did with a track, and what is now on disk.
    pub fn record(&mut self, id: u64, outcome: &Outcome) {
        let Some(&i) = self.index.get(&id) else {
            return;
        };
        let remote = self
            .layout
            .as_ref()
            .is_some_and(|l| l.remote_prefix.is_some());
        let local_dir = self.layout.as_ref().map(|l| l.local_dir.clone());
        let entry = &mut self.doc.tracks[i];
        let now = now();

        match outcome {
            Outcome::Uploaded { bytes, source, .. } => {
                if remote {
                    entry.uploaded_at = Some(now.clone());
                    entry.removed_at = None;
                }
                entry.bytes = Some(*bytes);
                if source.is_some() {
                    entry.source.clone_from(source);
                }
                entry.error = None;
                entry.error_at = None;
            }
            Outcome::AlreadyStored => {
                if remote {
                    entry.uploaded_at.get_or_insert_with(|| now.clone());
                }
            }
            Outcome::NotFound => {
                entry.status = Status::NotFound;
                entry.error = Some("no search result within the duration tolerance".into());
                entry.error_at = Some(now.clone());
            }
            Outcome::Failed(message) => {
                entry.status = Status::Failed;
                entry.error = Some(message.clone());
                entry.error_at = Some(now.clone());
            }
        }
        if let Some(dir) = local_dir {
            observe(
                &mut entry.downloaded_at,
                dir.join(&entry.path).is_file(),
                &now,
            );
        }
        entry.settle();
        self.unsaved += 1;
    }

    pub fn save_if_due(&mut self) -> Result<()> {
        if self.unsaved >= SAVE_EVERY {
            self.save()?;
        }
        Ok(())
    }

    /// Writes the list atomically (temp file + rename), so a crash mid-write
    /// never leaves a truncated file behind.
    pub fn save(&mut self) -> Result<()> {
        self.doc.version = VERSION;
        self.doc.updated_at = now();
        self.doc.summary = self.summary();

        let json = serde_json::to_vec_pretty(&self.doc)?;
        let tmp = self.path.with_extension("json.tmp");
        std::fs::write(&tmp, json).with_context(|| format!("writing {}", tmp.display()))?;
        std::fs::rename(&tmp, &self.path)
            .with_context(|| format!("replacing {}", self.path.display()))?;
        self.unsaved = 0;
        Ok(())
    }

    pub fn summary(&self) -> Summary {
        let mut s = Summary {
            total: self.doc.tracks.len(),
            ..Summary::default()
        };
        for entry in &self.doc.tracks {
            match entry.status {
                Status::Pending => s.pending += 1,
                Status::Downloaded => s.downloaded += 1,
                Status::Uploaded => s.uploaded += 1,
                Status::NotFound => s.not_found += 1,
                Status::Failed => s.failed += 1,
                Status::Removed => s.removed += 1,
            }
        }
        s
    }

    pub fn entries(&self) -> &[Entry] {
        &self.doc.tracks
    }

    pub fn updated_at(&self) -> &str {
        &self.doc.updated_at
    }

    pub fn destination(&self) -> Option<&str> {
        self.doc.destination.as_deref()
    }

    fn entry(&self, id: u64) -> Option<&Entry> {
        self.index.get(&id).map(|&i| &self.doc.tracks[i])
    }

    fn reindex(&mut self) {
        self.index = self
            .doc
            .tracks
            .iter()
            .enumerate()
            .map(|(i, e)| (e.id, i))
            .collect();
    }
}

/// Keeps the first-seen time of something that exists; clears it if it no longer does.
fn observe(at: &mut Option<String>, exists: bool, now: &str) {
    if !exists {
        *at = None;
    } else if at.is_none() {
        *at = Some(now.to_owned());
    }
}

fn now() -> String {
    humantime::format_rfc3339_seconds(SystemTime::now()).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn track(id: u64, stem: &str) -> Track {
        Track {
            id,
            title: format!("Song {id}"),
            artist: Some("Band".into()),
            album_artist: None,
            album: Some("Record".into()),
            genre: None,
            duration: None,
            track_number: None,
            track_count: None,
            disc_number: None,
            disc_count: None,
            year: None,
            compilation: false,
            path_stem: stem.into(),
        }
    }

    struct Fixture {
        dir: tempfile::TempDir,
        tracks: Vec<Track>,
    }

    impl Fixture {
        /// Three tracks: `a` uploaded and local, `b` only local, `c` nowhere.
        fn new() -> Self {
            let dir = tempfile::tempdir().unwrap();
            for stem in ["band/record/a", "band/record/b"] {
                let file = dir.path().join("local").join(format!("{stem}.mp3"));
                std::fs::create_dir_all(file.parent().unwrap()).unwrap();
                std::fs::write(file, b"12345").unwrap();
            }
            let tracks = vec![
                track(1, "band/record/a"),
                track(2, "band/record/b"),
                track(3, "band/record/c"),
            ];
            Self { dir, tracks }
        }

        fn manifest(&self, remote: bool) -> Manifest {
            let mut m = Manifest::load(&self.dir.path().join("state.json")).unwrap();
            m.set_library(Path::new("Library.xml"), &self.tracks, "mp3");
            let keys = HashSet::from(["music/band/record/a.mp3".to_owned()]);
            let layout = Layout {
                local_dir: self.dir.path().join("local"),
                remote_prefix: remote.then(|| "music/".to_owned()),
            };
            m.reconcile(layout, &keys, "test");
            m
        }
    }

    fn statuses(m: &Manifest) -> Vec<Status> {
        m.entries().iter().map(|e| e.status).collect()
    }

    #[test]
    fn reconcile_marks_what_exists_remotely_and_locally() {
        let f = Fixture::new();
        let m = f.manifest(true);
        assert_eq!(
            statuses(&m),
            [Status::Uploaded, Status::Downloaded, Status::Pending]
        );
        assert_eq!(m.entries()[1].bytes, Some(5));
        assert!(!m.needs_work(1, false, false));
        assert!(m.needs_work(2, false, false));
        assert!(m.needs_work(3, false, false));
        assert!(m.needs_work(99, false, false));
    }

    #[test]
    fn local_destination_counts_downloads_as_done() {
        let f = Fixture::new();
        let m = f.manifest(false);
        assert_eq!(
            statuses(&m),
            [Status::Downloaded, Status::Downloaded, Status::Pending]
        );
        assert!(!m.needs_work(2, false, false));
        assert!(m.needs_work(3, false, false));
    }

    #[test]
    fn records_outcomes_and_skips_not_found_unless_retrying() {
        let f = Fixture::new();
        let mut m = f.manifest(true);

        m.record(3, &Outcome::NotFound);
        assert_eq!(m.entries()[2].status, Status::NotFound);
        assert!(!m.needs_work(3, false, false));
        assert!(m.needs_work(3, true, false));

        // An upload failure keeps the local copy visible and the error for review.
        m.record(2, &Outcome::Failed("timeout".into()));
        assert_eq!(m.entries()[1].status, Status::Downloaded);
        assert_eq!(m.entries()[1].error.as_deref(), Some("timeout"));

        m.record(
            2,
            &Outcome::Uploaded {
                key: "music/band/record/b.mp3".into(),
                bytes: 5,
                reused: true,
                source: None,
            },
        );
        let b = &m.entries()[1];
        assert_eq!(b.status, Status::Uploaded);
        assert!(b.error.is_none() && b.uploaded_at.is_some());
        assert!(!m.needs_work(2, false, false));
    }

    #[test]
    fn saves_and_reloads_with_history_and_follows_library_changes() {
        let f = Fixture::new();
        let mut m = f.manifest(true);
        m.record(3, &Outcome::Failed("boom".into()));
        m.save().unwrap();

        let mut reloaded = Manifest::load(m.path()).unwrap();
        assert_eq!(statuses(&reloaded), statuses(&m));
        assert_eq!(reloaded.summary(), m.summary());
        assert_eq!(reloaded.summary().failed, 1);

        // Track 1 left the library; track 3 kept its history.
        reloaded.set_library(Path::new("Library.xml"), &f.tracks[1..], "mp3");
        assert_eq!(reloaded.entries().len(), 2);
        assert_eq!(reloaded.entries()[1].error.as_deref(), Some("boom"));
    }

    #[test]
    fn tracks_deleted_from_the_bucket_are_not_uploaded_again() {
        let f = Fixture::new();
        let mut m = f.manifest(true);
        let layout = m.layout.clone().unwrap();

        // Gone from the bucket, though the local copy is still there.
        m.reconcile(layout.clone(), &HashSet::new(), "test");
        assert_eq!(m.entries()[0].status, Status::Removed);
        assert!(!m.needs_work(1, false, false));
        assert!(m.needs_work(1, false, true));

        // Still remembered on the next run.
        m.reconcile(layout.clone(), &HashSet::new(), "test");
        assert_eq!(m.entries()[0].status, Status::Removed);

        // Another bucket says nothing about deletions.
        m.reconcile(layout, &HashSet::new(), "elsewhere");
        assert!(m.needs_work(1, false, false));
    }

    #[test]
    fn rejects_a_corrupt_file_instead_of_overwriting_it() {
        let f = Fixture::new();
        let path = f.dir.path().join("state.json");
        std::fs::write(&path, b"{ not json").unwrap();
        assert!(Manifest::load(&path).is_err());
    }
}
