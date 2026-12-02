//! Browsing history: every page the child opens or is stopped from opening.
//!
//! The browser appends one JSON line per event to `history/YYYY-MM-DD.jsonl` in
//! its data folder; `safe-browser-admin log` turns them into a readable report.
//! A page's title arrives after the page itself, so it is a separate event that
//! the reader attaches to the visit it belongs to.

use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// Folder inside the browser's data folder.
pub const HISTORY_DIR: &str = "history";
/// Older day files are deleted when the browser starts.
pub const KEEP_DAYS: i64 = 90;
pub const MAX_URL: usize = 2000;
pub const MAX_TEXT: usize = 300;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    /// A page was opened.
    Visit,
    /// A page was stopped; `text` is the reason.
    Blocked,
    /// The open page's title; `text` is the title.
    Title,
}

/// One line of a day file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Event {
    /// Local time, `HH:MM:SS`.
    pub time: String,
    /// Browser tab id, to attach titles to the right visit.
    pub tab: i32,
    pub kind: Kind,
    pub url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
}

/// A visit or blocked attempt, ready to show.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Visit {
    pub time: String,
    pub url: String,
    pub title: Option<String>,
    /// The reason, if the page was blocked.
    pub blocked: Option<String>,
}

/// Day file name for `date` (`YYYY-MM-DD`).
pub fn day_file(date: &str) -> String {
    format!("{date}.jsonl")
}

/// The date of a day file name, if it is one.
pub fn file_day(name: &str) -> Option<&str> {
    let d = name.strip_suffix(".jsonl")?;
    let b = d.as_bytes();
    let ok = b.len() == 10
        && b.iter().enumerate().all(|(i, c)| if i == 4 || i == 7 { *c == b'-' } else { c.is_ascii_digit() });
    ok.then_some(d)
}

/// Make untrusted text safe to show: no control characters (terminal escape
/// sequences) or direction overrides, whitespace collapsed, at most `max` chars.
/// The child can edit the history file, so the reader cleans it again.
pub fn clean(s: &str, max: usize) -> String {
    let mut out = String::new();
    let mut count = 0;
    let mut space = false;
    for c in s.chars() {
        if c.is_whitespace() {
            space = !out.is_empty();
            continue;
        }
        if c.is_control() || matches!(c, '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}') {
            continue;
        }
        if count + usize::from(space) >= max {
            out.push('…');
            return out;
        }
        if space {
            out.push(' ');
            count += 1;
            space = false;
        }
        out.push(c);
        count += 1;
    }
    out
}

/// Parse a day file into visits, in order. Bad lines are skipped; titles go to
/// the latest visit in the same tab with the same address.
pub fn visits(text: &str) -> Vec<Visit> {
    let mut out: Vec<Visit> = Vec::new();
    let mut last_in_tab: HashMap<i32, usize> = HashMap::new();
    for line in text.lines() {
        let Ok(e) = serde_json::from_str::<Event>(line) else { continue };
        let url = clean(&e.url, MAX_URL);
        let text = e.text.as_deref().map(|t| clean(t, MAX_TEXT)).filter(|t| !t.is_empty());
        let time = clean(&e.time, 8);
        match e.kind {
            Kind::Visit | Kind::Blocked => {
                let blocked = match e.kind {
                    Kind::Blocked => Some(text.unwrap_or_else(|| "Blocked.".into())),
                    _ => None,
                };
                last_in_tab.insert(e.tab, out.len());
                out.push(Visit { time, url, title: None, blocked });
            }
            Kind::Title => {
                if let Some(v) = last_in_tab.get(&e.tab).and_then(|&i| out.get_mut(i))
                    && v.url == url
                    && v.blocked.is_none()
                {
                    v.title = text;
                }
            }
        }
    }
    out
}

/// `https://www.example.org/a?b` → `("example.org", "/a?b")`; other addresses
/// come back whole as the first part.
pub fn split_url(url: &str) -> (String, String) {
    match url::Url::parse(url) {
        Ok(u) if matches!(u.scheme(), "http" | "https") && u.host_str().is_some() => {
            let host = u.host_str().unwrap_or_default();
            let host = host.strip_prefix("www.").unwrap_or(host).to_string();
            let mut rest = u.path().to_string();
            if let Some(q) = u.query() {
                rest.push('?');
                rest.push_str(q);
            }
            (host, rest)
        }
        _ => (url.to_string(), String::new()),
    }
}
