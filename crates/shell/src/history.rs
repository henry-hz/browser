//! Writes the browsing history (see `policy::history`): every page opened in a
//! tab and every page blocked, with page titles. Only main frames are logged;
//! ads and other embedded content would drown the pages that matter.

use crate::state;
use policy::history::{Event, HISTORY_DIR, KEEP_DAYS, Kind, MAX_TEXT, MAX_URL, clean, day_file, file_day};
use std::collections::HashMap;
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;
use std::sync::Mutex;

/// What was last written per tab, so repeats (redirect checks, title updates
/// with the same text) are written once.
#[derive(Default)]
struct TabLog {
    page: Option<(Kind, String)>,
    title: Option<String>,
}

static TABS: Mutex<Option<HashMap<i32, TabLog>>> = Mutex::new(None);

fn loggable(url: &str) -> bool {
    !(url.is_empty() || url.starts_with("safe:") || url == "about:blank")
}

pub fn visit(tab: i32, url: &str) {
    page(tab, Kind::Visit, url, None);
}

pub fn blocked(tab: i32, url: &str, reason: &str) {
    page(tab, Kind::Blocked, url, Some(reason));
}

fn page(tab: i32, kind: Kind, url: &str, reason: Option<&str>) {
    if !loggable(url) {
        return;
    }
    let url = clean(url, MAX_URL);
    let mut tabs = TABS.lock().unwrap_or_else(|p| p.into_inner());
    let t = tabs.get_or_insert_with(HashMap::new).entry(tab).or_default();
    let key = (kind, url);
    if t.page.as_ref() == Some(&key) {
        return;
    }
    let url = key.1.clone();
    *t = TabLog { page: Some(key), title: None };
    write(Event { time: now(), tab, kind, url, text: reason.map(|r| clean(r, MAX_TEXT)) });
}

/// A tab's title changed; `url` is its current page.
pub fn title(tab: i32, url: &str, title: &str) {
    let url = clean(url, MAX_URL);
    let title = clean(title, MAX_TEXT);
    let mut tabs = TABS.lock().unwrap_or_else(|p| p.into_inner());
    let Some(t) = tabs.get_or_insert_with(HashMap::new).get_mut(&tab) else { return };
    // Only for the page last opened in this tab, and only real titles (not the
    // address shown while the page loads).
    if t.page.as_ref() != Some(&(Kind::Visit, url.clone())) || title.is_empty() || url.ends_with(&title) {
        return;
    }
    if t.title.as_deref() == Some(title.as_str()) {
        return;
    }
    t.title = Some(title.clone());
    write(Event { time: now(), tab, kind: Kind::Title, url, text: Some(title) });
}

pub fn tab_closed(tab: i32) {
    if let Some(tabs) = TABS.lock().unwrap_or_else(|p| p.into_inner()).as_mut() {
        tabs.remove(&tab);
    }
}

fn now() -> String {
    chrono::Local::now().format("%H:%M:%S").to_string()
}

/// Append one line to today's file. Readable only by the child's account (and root).
fn write(event: Event) {
    let dir = state::get().data_dir.join(HISTORY_DIR);
    let Ok(mut line) = serde_json::to_string(&event) else { return };
    line.push('\n');
    let result = std::fs::create_dir_all(&dir).and_then(|()| {
        std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .mode(0o600)
            .open(dir.join(day_file(&state::today())))?
            .write_all(line.as_bytes())
    });
    if let Err(e) = result {
        eprintln!("cannot write the history in {}: {e}", dir.display());
    }
}

/// Delete day files older than `KEEP_DAYS`.
pub fn prune(data_dir: &Path) {
    let cutoff = (chrono::Local::now() - chrono::Duration::days(KEEP_DAYS)).format("%Y-%m-%d").to_string();
    let Ok(entries) = std::fs::read_dir(data_dir.join(HISTORY_DIR)) else { return };
    for e in entries.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        if file_day(&name).is_some_and(|d| d < cutoff.as_str()) {
            let _ = std::fs::remove_file(e.path());
        }
    }
}
