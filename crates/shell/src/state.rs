//! Process-wide state for the browser process, set once before CEF starts.

use policy::{Policy, Usage};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, RwLock};

/// Root-owned location: a child account can read it but not edit it.
pub const SYSTEM_POLICY: &str = "/etc/safe-browser/policy.json";

pub struct Shared {
    /// Replaced when the policy file changes (see `reload_policy`).
    pub active: RwLock<Active>,
    pub resolver: youtube::Resolver,
    pub usage: Mutex<Usage>,
    pub data_dir: PathBuf,
}

static SHARED: OnceLock<Shared> = OnceLock::new();

pub fn init(shared: Shared) {
    if SHARED.set(shared).is_err() {
        panic!("state::init called twice");
    }
}

pub fn get() -> &'static Shared {
    SHARED.get().expect("state::init must run before CEF starts")
}

pub struct Active {
    pub policy: Arc<Policy>,
    /// Set when the policy could not be loaded; `policy` is then a lockdown.
    pub error: Option<String>,
    /// Identity of the file `policy` came from, to notice edits.
    pub stamp: Option<Stamp>,
}

/// The policy file and the site files next to it (`sites/*.yaml`), each by path,
/// inode, size and modification time: an edit, an atomic replace, a new or a
/// deleted file changes it.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Stamp {
    pub path: PathBuf,
    files: Vec<(PathBuf, u64, u64, i64, i64)>,
}

fn file_stamp(path: &Path) -> Option<(PathBuf, u64, u64, i64, i64)> {
    let m = std::fs::metadata(path).ok()?;
    Some((path.to_path_buf(), m.ino(), m.size(), m.mtime(), m.mtime_nsec()))
}

fn stamp(path: &Path) -> Option<Stamp> {
    let mut files = vec![file_stamp(path)?];
    let sites = path.with_file_name(policy::sites::SITES_DIR);
    let mut names: Vec<PathBuf> = std::fs::read_dir(&sites).into_iter().flatten().flatten().map(|e| e.path()).collect();
    names.sort();
    files.extend(names.iter().filter_map(|p| file_stamp(p)));
    Some(Stamp { path: path.to_path_buf(), files })
}

pub fn today() -> String {
    chrono::Local::now().format("%Y-%m-%d").to_string()
}

/// `$XDG_DATA_HOME/safe-browser` or `~/.local/share/safe-browser`: everything the
/// browser writes. Ours at the top (`history/`, `usage.json`), Chromium's in
/// `browser/`. The settings are not here: they are root-owned in /etc.
pub fn data_dir() -> PathBuf {
    let base = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share")))
        .unwrap_or_else(std::env::temp_dir);
    base.join("safe-browser")
}

/// Chromium's files: cookies and logins (`profile/`), caches, `chrome_debug.log`.
pub fn browser_dir(data_dir: &Path) -> PathBuf {
    data_dir.join("browser")
}

/// Our files at the top of the data folder; everything else there is Chromium's.
const OURS: [&str; 4] = ["browser", "history", "usage.json", "usage.json.tmp"];

/// Earlier versions kept Chromium's files directly in the data folder. Move them
/// into `browser/` once, so logins are kept. Not while that browser still runs.
pub fn move_old_browser_files(data_dir: &Path) {
    let dest = browser_dir(data_dir);
    if dest.exists() || !data_dir.join("profile").exists() {
        return;
    }
    // Chromium's SingletonLock is a link to "hostname-pid".
    let running = std::fs::read_link(data_dir.join("SingletonLock"))
        .ok()
        .and_then(|t| t.to_string_lossy().rsplit('-').next()?.parse::<u32>().ok())
        .is_some_and(|pid| Path::new(&format!("/proc/{pid}")).exists());
    if running {
        eprintln!("another Safe Browser is running; its files move to {} next time", dest.display());
        return;
    }
    let moved = std::fs::create_dir(&dest).and_then(|()| {
        for entry in std::fs::read_dir(data_dir)?.flatten() {
            let name = entry.file_name();
            if !OURS.iter().any(|o| name == *o) {
                std::fs::rename(entry.path(), dest.join(&name))?;
            }
        }
        Ok(())
    });
    if let Err(e) = moved {
        eprintln!("could not move the old browser files into {}: {e}", dest.display());
    }
}

fn policy_candidates() -> Vec<PathBuf> {
    // Debug builds only: `SAFE_BROWSER_DEV_POLICY` points at a test policy, so
    // tests don't touch the policy a running development browser is using.
    #[cfg(debug_assertions)]
    if let Some(p) = std::env::var_os("SAFE_BROWSER_DEV_POLICY") {
        return vec![PathBuf::from(p)];
    }
    let mut candidates = vec![PathBuf::from(SYSTEM_POLICY)];
    if cfg!(debug_assertions) {
        candidates.push(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../config/policy.json"));
    }
    candidates
}

/// Release builds read only the system policy. Debug builds fall back to the
/// repository's example so the browser can be tried without root.
pub fn load_policy() -> Active {
    let Some(path) = policy_candidates().into_iter().find(|p| p.exists()) else {
        return Active {
            policy: Arc::new(Policy::lockdown()),
            error: Some(format!("no policy file found at {SYSTEM_POLICY}")),
            stamp: None,
        };
    };
    let stamp = stamp(&path);
    match Policy::load(&path) {
        Ok(p) => Active { policy: Arc::new(p), error: None, stamp },
        Err(e) => Active { policy: Arc::new(Policy::lockdown()), error: Some(e.to_string()), stamp },
    }
}

/// The YouTube API key: `youtube.api_key` in the policy, else the key file next
/// to the policy, else `$YOUTUBE_API_KEY`. Malformed keys are ignored.
pub fn api_key_for(active: &Active) -> Option<String> {
    let valid = |k: String| Some(k.trim().to_string()).filter(|k| policy::valid_api_key(k));
    if let Some(k) = active.policy.youtube.api_key.clone() {
        return Some(k);
    }
    let dir = active.stamp.as_ref().and_then(|s| s.path.parent());
    dir.and_then(|d| std::fs::read_to_string(d.join(policy::API_KEY_FILE)).ok())
        .and_then(valid)
        .or_else(|| std::env::var("YOUTUBE_API_KEY").ok().and_then(valid))
}

fn usage_path(dir: &Path) -> PathBuf {
    dir.join("usage.json")
}

pub fn load_usage(dir: &Path) -> Usage {
    std::fs::read_to_string(usage_path(dir))
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}

impl Shared {
    pub fn policy(&self) -> Arc<Policy> {
        self.active.read().unwrap_or_else(|p| p.into_inner()).policy.clone()
    }

    pub fn api_key(&self) -> Option<String> {
        api_key_for(&self.active.read().unwrap_or_else(|p| p.into_inner()))
    }

    pub fn policy_error(&self) -> Option<String> {
        self.active.read().unwrap_or_else(|p| p.into_inner()).error.clone()
    }

    /// Re-reads the policy file if it changed. Returns `true` if the active policy
    /// was replaced. A file that fails validation is ignored and the current rules
    /// stay (a typo must neither open everything nor lock the child out), unless the
    /// browser is already in lockdown, where the error shown is updated.
    pub fn reload_policy(&self) -> bool {
        // `make site-check` sets its own test policies.
        #[cfg(debug_assertions)]
        if crate::sitecheck::active() {
            return false;
        }
        let fresh = load_policy();
        let mut active = self.active.write().unwrap_or_else(|p| p.into_inner());
        if fresh.stamp.is_none() || fresh.stamp == active.stamp {
            return false;
        }
        match &fresh.error {
            None => {
                eprintln!("policy reloaded");
                *active = fresh;
                true
            }
            Some(e) if active.error.is_some() => {
                eprintln!("policy still invalid: {e}");
                *active = fresh;
                true
            }
            Some(e) => {
                eprintln!("policy change ignored, keeping the previous rules: {e}");
                active.stamp = fresh.stamp;
                false
            }
        }
    }

    pub fn remaining_secs(&self) -> Option<u64> {
        let usage = self.usage.lock().ok()?;
        let today = today();
        usage.remaining(&today, self.policy().limit_on(&today))
    }

    pub fn time_up(&self) -> bool {
        self.remaining_secs() == Some(0)
    }

    pub fn record_usage(&self, seconds: u64, host: Option<&str>) {
        let Ok(mut usage) = self.usage.lock() else { return };
        usage.add(&today(), seconds, host);
        let path = usage_path(&self.data_dir);
        let tmp = path.with_extension("json.tmp");
        if let Ok(text) = serde_json::to_string_pretty(&*usage)
            && std::fs::write(&tmp, text).is_ok()
        {
            let _ = std::fs::rename(&tmp, &path);
        }
    }
}
