//! One-way mirror, bucket → local folder. Nothing here writes to the bucket.
//!
//! A hidden record in the folder lists the files that came from the bucket. Only
//! those are ever deleted, once their object is gone; anything else in the folder
//! is yours. A file deleted locally is simply downloaded again.

use std::collections::BTreeMap;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use futures::StreamExt;
use serde::{Deserialize, Serialize};
use tracing::{info, warn};

use crate::storage::{Object, Storage};

const RECORD: &str = ".musicsync-mirror.json";
/// Save the record after this many downloads.
const SAVE_EVERY: usize = 50;

/// The version of an object a local file was made from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Version {
    size: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    e_tag: Option<String>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct Record {
    /// Bucket and prefix the files came from.
    source: String,
    files: BTreeMap<String, Version>,
}

impl Record {
    /// A record made from another bucket or prefix says nothing about this one,
    /// so it is dropped: switching must not delete anything.
    fn load(dir: &Path, source: &str) -> Result<Self> {
        let path = dir.join(RECORD);
        let record = match std::fs::read(&path) {
            Ok(bytes) => serde_json::from_slice::<Record>(&bytes)
                .with_context(|| format!("parsing {}", path.display()))?,
            Err(e) if e.kind() == ErrorKind::NotFound => Record::default(),
            Err(e) => return Err(e).with_context(|| format!("reading {}", path.display())),
        };
        Ok(if record.source == source {
            record
        } else {
            Record {
                source: source.to_owned(),
                files: BTreeMap::new(),
            }
        })
    }

    fn save(&self, dir: &Path) -> Result<()> {
        let path = dir.join(RECORD);
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, serde_json::to_vec(self)?)
            .with_context(|| format!("writing {}", tmp.display()))?;
        std::fs::rename(&tmp, &path).with_context(|| format!("replacing {}", path.display()))
    }
}

#[derive(Debug, Default)]
struct Plan {
    /// New in the bucket, changed there, or missing locally.
    download: Vec<Object>,
    /// Came from the bucket and is no longer in it.
    delete: Vec<String>,
    /// Local files that differ from an object but did not come from this mirror.
    conflicts: Vec<String>,
    unchanged: usize,
}

/// Decides what to do, and records files that already match their object.
fn plan(dir: &Path, record: &mut Record, objects: Vec<Object>) -> Plan {
    let mut plan = Plan::default();
    let mut gone = record.files.clone();
    for object in objects {
        gone.remove(&object.path);
        let version = Version {
            size: object.size,
            e_tag: object.e_tag.clone(),
        };
        let local = std::fs::metadata(dir.join(&object.path)).ok();
        match (record.files.get(&object.path), local) {
            (_, None) => plan.download.push(object),
            (Some(known), Some(_)) if *known == version => plan.unchanged += 1,
            (Some(_), Some(_)) => plan.download.push(object),
            (None, Some(file)) if file.is_file() && file.len() == object.size => {
                record.files.insert(object.path, version);
                plan.unchanged += 1;
            }
            (None, Some(_)) => plan.conflicts.push(object.path),
        }
    }
    plan.delete = gone.into_keys().collect();
    plan
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Report {
    pub downloaded: usize,
    pub deleted: usize,
    pub unchanged: usize,
    pub conflicts: usize,
    pub failed: usize,
    pub cancelled: bool,
}

impl std::fmt::Display for Report {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{} downloaded, {} deleted, {} unchanged, {} left alone, {} failed",
            self.downloaded, self.deleted, self.unchanged, self.conflicts, self.failed
        )
    }
}

/// Makes `dir` match the bucket. With `dry_run`, only says what would happen.
pub async fn run(
    storage: &Storage,
    dir: &Path,
    jobs: usize,
    dry_run: bool,
    stop: impl Future<Output = ()>,
) -> Result<Report> {
    let objects: Vec<Object> = storage
        .list_objects()
        .await?
        .into_iter()
        .filter(|o| !o.path.starts_with(".musicsync-"))
        .collect();
    let mut record = Record::load(dir, &storage.to_string())?;
    // A wrong prefix or an emptied bucket looks the same; neither should wipe the folder.
    if objects.is_empty() && !record.files.is_empty() {
        bail!(
            "{storage} is empty: not deleting the {} files synced from it",
            record.files.len()
        );
    }

    let plan = plan(dir, &mut record, objects);
    let mut report = Report {
        unchanged: plan.unchanged,
        conflicts: plan.conflicts.len(),
        ..Report::default()
    };
    for path in &plan.conflicts {
        warn!("left alone, differs from the bucket's file: {path}");
    }
    if dry_run {
        for path in &plan.delete {
            info!("would delete {path}");
        }
        for object in &plan.download {
            info!("would download {}", object.path);
        }
        report.downloaded = plan.download.len();
        report.deleted = plan.delete.len();
        return Ok(report);
    }

    std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
    for path in plan.delete {
        match delete(dir, &path) {
            Ok(()) => {
                info!("deleted {path}");
                record.files.remove(&path);
                report.deleted += 1;
            }
            Err(e) => {
                warn!("{e:#}");
                report.failed += 1;
            }
        }
    }
    record.save(dir)?;

    let total = plan.download.len();
    let mut downloads = futures::stream::iter(plan.download)
        .map(|object| async move {
            let result = storage.download(&object, &dir.join(&object.path)).await;
            (object, result)
        })
        .buffer_unordered(jobs);
    let mut stop = std::pin::pin!(stop);
    loop {
        let next = tokio::select! {
            next = downloads.next() => next,
            // Dropping the unfinished downloads removes their partial files.
            () = &mut stop => {
                report.cancelled = true;
                break;
            }
        };
        let Some((object, result)) = next else { break };
        match result {
            Ok(()) => {
                report.downloaded += 1;
                info!(
                    "[{}/{total}] {}",
                    report.downloaded + report.failed,
                    object.path
                );
                record.files.insert(
                    object.path,
                    Version {
                        size: object.size,
                        e_tag: object.e_tag,
                    },
                );
                if report.downloaded.is_multiple_of(SAVE_EVERY) {
                    record.save(dir)?;
                }
            }
            Err(e) => {
                warn!("{e:#}");
                report.failed += 1;
            }
        }
    }
    record.save(dir)?;
    Ok(report)
}

/// Removes a file, then the folders that left empty (never `dir` itself).
fn delete(dir: &Path, path: &str) -> Result<()> {
    let file = dir.join(path);
    match std::fs::remove_file(&file) {
        Ok(()) => {}
        Err(e) if e.kind() == ErrorKind::NotFound => {}
        Err(e) => return Err(e).with_context(|| format!("deleting {}", file.display())),
    }
    let mut parent: Option<PathBuf> = Path::new(path).parent().map(Path::to_owned);
    while let Some(folder) = parent.filter(|p| !p.as_os_str().is_empty()) {
        // Fails, and stops the climb, as soon as a folder still holds something.
        if std::fs::remove_dir(dir.join(&folder)).is_err() {
            break;
        }
        parent = folder.parent().map(Path::to_owned);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fixture {
        bucket: tempfile::TempDir,
        music: tempfile::TempDir,
    }

    impl Fixture {
        fn new() -> Self {
            Self {
                bucket: tempfile::tempdir().unwrap(),
                music: tempfile::tempdir().unwrap(),
            }
        }

        async fn sync(&self) -> Result<Report> {
            let storage = Storage::local(self.bucket.path()).unwrap();
            run(
                &storage,
                self.music.path(),
                2,
                false,
                std::future::pending(),
            )
            .await
        }

        fn files(&self) -> (&Path, &Path) {
            (self.bucket.path(), self.music.path())
        }
    }

    fn write(root: &Path, path: &str, content: &str) {
        let file = root.join(path);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, content).unwrap();
    }

    fn read(root: &Path, path: &str) -> Option<String> {
        std::fs::read_to_string(root.join(path)).ok()
    }

    #[tokio::test]
    async fn downloads_follows_changes_and_deletions() {
        let f = Fixture::new();
        let (bucket, music) = f.files();
        write(bucket, "band/record/a.mp3", "aaa");
        write(bucket, "band/record/b.mp3", "bbb");
        write(music, "mine/own.mp3", "own");

        assert_eq!(f.sync().await.unwrap().downloaded, 2);
        assert_eq!(read(music, "band/record/a.mp3").as_deref(), Some("aaa"));

        write(bucket, "band/record/a.mp3", "new version");
        std::fs::remove_file(bucket.join("band/record/b.mp3")).unwrap();
        let report = f.sync().await.unwrap();
        assert_eq!((report.downloaded, report.deleted), (1, 1));
        assert_eq!(
            read(music, "band/record/a.mp3").as_deref(),
            Some("new version")
        );
        assert_eq!(read(music, "band/record/b.mp3"), None);
        assert_eq!(read(music, "mine/own.mp3").as_deref(), Some("own"));
    }

    #[tokio::test]
    async fn local_deletion_never_reaches_the_bucket() {
        let f = Fixture::new();
        let (bucket, music) = f.files();
        write(bucket, "band/record/a.mp3", "aaa");
        f.sync().await.unwrap();

        std::fs::remove_dir_all(music.join("band")).unwrap();
        let report = f.sync().await.unwrap();
        assert_eq!((report.downloaded, report.deleted), (1, 0));
        assert_eq!(read(bucket, "band/record/a.mp3").as_deref(), Some("aaa"));
        assert_eq!(read(music, "band/record/a.mp3").as_deref(), Some("aaa"));
    }

    #[tokio::test]
    async fn adopts_matching_files_and_leaves_different_ones() {
        let f = Fixture::new();
        let (bucket, music) = f.files();
        write(bucket, "band/same.mp3", "same");
        write(bucket, "band/other.mp3", "bucket's");
        write(music, "band/same.mp3", "same");
        write(music, "band/other.mp3", "mine");

        let report = f.sync().await.unwrap();
        assert_eq!(
            (report.downloaded, report.unchanged, report.conflicts),
            (0, 1, 1)
        );
        assert_eq!(read(music, "band/other.mp3").as_deref(), Some("mine"));

        // The adopted file now follows the bucket; the other one never does.
        std::fs::remove_dir_all(bucket.join("band")).unwrap();
        write(bucket, "keep.mp3", "keep");
        assert_eq!(f.sync().await.unwrap().deleted, 1);
        assert_eq!(read(music, "band/same.mp3"), None);
        assert_eq!(read(music, "band/other.mp3").as_deref(), Some("mine"));
    }

    #[tokio::test]
    async fn an_empty_bucket_deletes_nothing() {
        let f = Fixture::new();
        let (bucket, music) = f.files();
        write(bucket, "a.mp3", "aaa");
        f.sync().await.unwrap();

        std::fs::remove_file(bucket.join("a.mp3")).unwrap();
        assert!(f.sync().await.is_err());
        assert_eq!(read(music, "a.mp3").as_deref(), Some("aaa"));
    }
}
