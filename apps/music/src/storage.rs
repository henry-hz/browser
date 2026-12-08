//! Destination for finished files: Cloudflare R2 (S3 API) or a local directory,
//! behind the same `object_store` interface.

use std::collections::HashSet;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use futures::TryStreamExt;
use object_store::aws::AmazonS3Builder;
use object_store::local::LocalFileSystem;
use object_store::path::Path as Key;
use object_store::{
    Attribute, Attributes, ClientOptions, ObjectStore, ObjectStoreExt, PutOptions, PutPayload,
};
use tokio::io::AsyncWriteExt;

use crate::format::AudioFormat;
use crate::track::Track;

/// A file goes up in one request. With several workers sharing a slow uplink, a
/// 10 MB upload can take minutes; object_store's 30 s default cut every one off.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(600);

pub struct Storage {
    store: Arc<dyn ObjectStore>,
    prefix: String,
    /// Content-Type is only sent where the backend supports object attributes.
    remote: bool,
    description: String,
}

/// A file in the destination.
#[derive(Debug, Clone)]
pub struct Object {
    /// Relative to the prefix, so also the path inside the local folder.
    pub path: String,
    pub size: u64,
    pub e_tag: Option<String>,
}

/// Cloudflare R2 credentials, read from the environment (or `.env`).
pub struct R2Config {
    pub endpoint: String,
    pub bucket: String,
    pub access_key_id: String,
    pub secret_access_key: String,
}

impl R2Config {
    /// `R2_ENDPOINT` wins over `R2_ACCOUNT_ID` (needed for EU / FedRAMP jurisdictions).
    pub fn from_env() -> Result<Self> {
        let var = |name: &str| std::env::var(name).ok().filter(|v| !v.trim().is_empty());

        let endpoint = var("R2_ENDPOINT").or_else(|| {
            var("R2_ACCOUNT_ID").map(|id| format!("https://{id}.r2.cloudflarestorage.com"))
        });
        let bucket = var("R2_BUCKET");
        let access_key_id = var("R2_ACCESS_KEY_ID");
        let secret_access_key = var("R2_SECRET_ACCESS_KEY");

        let mut missing = Vec::new();
        if endpoint.is_none() {
            missing.push("R2_ACCOUNT_ID");
        }
        if bucket.is_none() {
            missing.push("R2_BUCKET");
        }
        if access_key_id.is_none() {
            missing.push("R2_ACCESS_KEY_ID");
        }
        if secret_access_key.is_none() {
            missing.push("R2_SECRET_ACCESS_KEY");
        }
        let (Some(endpoint), Some(bucket), Some(access_key_id), Some(secret_access_key)) =
            (endpoint, bucket, access_key_id, secret_access_key)
        else {
            bail!(
                "missing {} (copy .env.example to .env in the repository root)",
                missing.join(", ")
            );
        };

        Ok(Self {
            endpoint,
            bucket,
            access_key_id,
            secret_access_key,
        })
    }
}

impl Storage {
    pub fn r2(config: R2Config, prefix: &str) -> Result<Self> {
        let store = AmazonS3Builder::new()
            .with_endpoint(&config.endpoint)
            .with_region("auto")
            .with_bucket_name(&config.bucket)
            .with_access_key_id(config.access_key_id)
            .with_secret_access_key(config.secret_access_key)
            .with_client_options(ClientOptions::new().with_timeout(REQUEST_TIMEOUT))
            .build()
            .context("configuring R2 client")?;
        Ok(Self {
            store: Arc::new(store),
            prefix: normalize_prefix(prefix),
            remote: true,
            description: format!("r2://{}/{}", config.bucket, normalize_prefix(prefix)),
        })
    }

    /// A local folder, same layout as the bucket (the bucket prefix does not apply).
    pub fn local(dir: &Path) -> Result<Self> {
        std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
        let store = LocalFileSystem::new_with_prefix(dir)
            .with_context(|| format!("opening {}", dir.display()))?;
        Ok(Self {
            store: Arc::new(store),
            prefix: String::new(),
            remote: false,
            description: format!("{}/", dir.display()),
        })
    }

    pub fn is_remote(&self) -> bool {
        self.remote
    }

    /// Key prefix, `""` or ending in `/`.
    pub fn prefix(&self) -> &str {
        &self.prefix
    }

    /// Every key under the prefix: one paginated listing (1000 keys per request),
    /// far cheaper than checking thousands of tracks one by one.
    pub async fn list_keys(&self) -> Result<HashSet<String>> {
        let prefix = (!self.prefix.is_empty()).then(|| Key::from(self.prefix.as_str()));
        self.store
            .list(prefix.as_ref())
            .map_ok(|meta| meta.location.to_string())
            .try_collect()
            .await
            .with_context(|| format!("listing {}", self.description))
    }

    /// Every file under the prefix, with what is needed to notice a change.
    pub async fn list_objects(&self) -> Result<Vec<Object>> {
        let prefix = (!self.prefix.is_empty()).then(|| Key::from(self.prefix.as_str()));
        let metas: Vec<_> = self
            .store
            .list(prefix.as_ref())
            .try_collect()
            .await
            .with_context(|| format!("listing {}", self.description))?;
        Ok(metas
            .into_iter()
            .filter_map(|meta| {
                let path = meta.location.as_ref().strip_prefix(&self.prefix)?;
                Some(Object {
                    path: path.to_owned(),
                    size: meta.size,
                    e_tag: meta.e_tag,
                })
            })
            .collect())
    }

    /// Streams `object` into `file`, which only appears once it is complete.
    pub async fn download(&self, object: &Object, file: &Path) -> Result<()> {
        let raw = format!("{}{}", self.prefix, object.path);
        let key = Key::parse(&raw).with_context(|| format!("invalid object key {raw:?}"))?;
        let parent = file.parent().context("file without a folder")?;
        tokio::fs::create_dir_all(parent)
            .await
            .with_context(|| format!("creating {}", parent.display()))?;

        let mut builder = tempfile::Builder::new();
        builder.prefix(".partial-");
        // Temp files are private by default; music gets the usual permissions.
        #[cfg(unix)]
        builder.permissions(std::os::unix::fs::PermissionsExt::from_mode(0o666));
        // Removed on drop unless persisted.
        let (handle, partial) = builder.tempfile_in(parent)?.into_parts();
        let mut out = tokio::fs::File::from_std(handle);

        let failed = || format!("downloading {key}");
        let mut stream = self
            .store
            .get(&key)
            .await
            .with_context(failed)?
            .into_stream();
        let mut written = 0;
        while let Some(chunk) = stream.try_next().await.with_context(failed)? {
            written += chunk.len() as u64;
            out.write_all(&chunk).await.with_context(failed)?;
        }
        out.flush().await.with_context(failed)?;
        if written != object.size {
            bail!("{key}: got {written} of {} bytes", object.size);
        }
        partial
            .persist(file)
            .with_context(|| format!("saving {}", file.display()))
    }

    /// Fails fast on bad credentials or a missing bucket, before any download.
    pub async fn check(&self) -> Result<()> {
        let prefix = (!self.prefix.is_empty()).then(|| Key::from(self.prefix.as_str()));
        self.store
            .list_with_delimiter(prefix.as_ref())
            .await
            .with_context(|| format!("cannot access {}", self.description))?;
        Ok(())
    }

    /// Object key for `track`. Built with `Key::parse`, which keeps non-ASCII
    /// names as they are; `Key::from` would percent-encode them (`%D7%A9...`).
    pub fn key(&self, track: &Track, format: AudioFormat) -> Result<Key> {
        let raw = format!("{}{}.{}", self.prefix, track.path_stem, format.ext());
        Key::parse(&raw).with_context(|| format!("invalid object key {raw:?}"))
    }

    pub async fn exists(&self, key: &Key) -> Result<bool> {
        match self.store.head(key).await {
            Ok(_) => Ok(true),
            Err(object_store::Error::NotFound { .. }) => Ok(false),
            Err(e) => Err(e).with_context(|| format!("checking {key}")),
        }
    }

    /// Uploads `file` to `key`; returns the number of bytes written.
    pub async fn upload(&self, key: &Key, file: &Path, format: AudioFormat) -> Result<u64> {
        let bytes = tokio::fs::read(file)
            .await
            .with_context(|| format!("reading {}", file.display()))?;
        let size = bytes.len() as u64;

        let mut attributes = Attributes::new();
        if self.remote {
            attributes.insert(Attribute::ContentType, format.mime().into());
        }
        let options = PutOptions {
            attributes,
            ..PutOptions::default()
        };

        self.store
            .put_opts(key, PutPayload::from(bytes), options)
            .await
            .with_context(|| format!("uploading {key}"))?;
        Ok(size)
    }
}

impl std::fmt::Display for Storage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.description)
    }
}

/// `"music"`, `"/music/"` → `"music/"`; empty stays empty.
fn normalize_prefix(prefix: &str) -> String {
    let trimmed = prefix.trim().trim_matches('/');
    if trimmed.is_empty() {
        String::new()
    } else {
        format!("{trimmed}/")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prefix_is_normalized() {
        assert_eq!(normalize_prefix(""), "");
        assert_eq!(normalize_prefix("/"), "");
        assert_eq!(normalize_prefix("music"), "music/");
        assert_eq!(normalize_prefix("/music/lib/"), "music/lib/");
    }

    fn track(path_stem: &str) -> Track {
        Track {
            id: 1,
            title: "Song".into(),
            artist: None,
            album_artist: None,
            album: None,
            genre: None,
            duration: None,
            track_number: Some(1),
            track_count: None,
            disc_number: None,
            disc_count: None,
            year: None,
            compilation: false,
            path_stem: path_stem.into(),
        }
    }

    #[tokio::test]
    async fn local_storage_round_trip() {
        let root = tempfile::tempdir().unwrap();
        let storage = Storage::local(root.path()).unwrap();
        storage.check().await.unwrap();

        let src = root.path().join("src.mp3");
        std::fs::write(&src, b"ID3 fake").unwrap();
        let key = storage
            .key(
                &track("2kizz/shirim-letiyul/01-2-serdechka-live"),
                AudioFormat::Mp3,
            )
            .unwrap();
        assert_eq!(key.as_ref(), "2kizz/shirim-letiyul/01-2-serdechka-live.mp3");

        assert!(!storage.exists(&key).await.unwrap());
        assert_eq!(
            storage.upload(&key, &src, AudioFormat::Mp3).await.unwrap(),
            8
        );
        assert!(storage.exists(&key).await.unwrap());
        assert!(storage.list_keys().await.unwrap().contains(key.as_ref()));
        assert!(
            root.path()
                .join("2kizz/shirim-letiyul/01-2-serdechka-live.mp3")
                .is_file()
        );
    }
}
