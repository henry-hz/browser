//! Process-wide state for the browser process, set once before CEF starts.

use policy::{Policy, Usage};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

/// Root-owned location: a child account can read it but not edit it.
pub const SYSTEM_POLICY: &str = "/etc/safe-browser/policy.json";

pub struct Shared {
    pub policy: Policy,
    /// Set when the policy could not be loaded; `policy` is then a lockdown.
    pub policy_error: Option<String>,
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

pub fn today() -> String {
    chrono::Local::now().format("%Y-%m-%d").to_string()
}

/// `$XDG_DATA_HOME/safe-browser` or `~/.local/share/safe-browser`.
pub fn data_dir() -> PathBuf {
    let base = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share")))
        .unwrap_or_else(std::env::temp_dir);
    base.join("safe-browser")
}

/// Release builds read only the system policy. Debug builds fall back to the
/// repository's example so the browser can be tried without root.
pub fn load_policy() -> (Policy, Option<String>) {
    let mut candidates = vec![PathBuf::from(SYSTEM_POLICY)];
    if cfg!(debug_assertions) {
        candidates.push(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../config/policy.json"));
    }
    match candidates.iter().find(|p| p.exists()) {
        Some(path) => match Policy::load(path) {
            Ok(p) => (p, None),
            Err(e) => (Policy::lockdown(), Some(e.to_string())),
        },
        None => (Policy::lockdown(), Some(format!("no policy file found at {SYSTEM_POLICY}"))),
    }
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
    pub fn remaining_secs(&self) -> Option<u64> {
        let usage = self.usage.lock().ok()?;
        usage.remaining(&today(), self.policy.daily_limit_minutes)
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
