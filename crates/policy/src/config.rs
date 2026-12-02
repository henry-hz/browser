//! Policy file format and validation.
//!
//! The policy is the trust boundary between the parent (who writes it) and the
//! browser. Anything that does not validate is rejected as a whole; the shell then
//! falls back to [`Policy::lockdown`] (deny everything) rather than guessing.

use crate::sites::{Engine, SITES_DIR, SiteSet, site_data};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fmt;
use std::path::Path;
use std::sync::Arc;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum DefaultPolicy {
    /// Only `allowed_domains` (and approved YouTube content) may be visited.
    #[default]
    Deny,
    /// Everything except `blocked_domains` may be visited.
    Allow,
}

#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct YoutubePolicy {
    /// Channel IDs (`UC` + 22 chars) or handles (`@name`).
    /// Empty = YouTube is treated like any other domain (see `allowed_domains`).
    #[serde(default)]
    pub allowed_channels: Vec<String>,
    /// Channels the child owns and runs. They are watchable like allowed channels,
    /// and additionally unlock Google sign-in, YouTube Studio, YouTube account
    /// settings, and comments on these channels' own pages and videos.
    #[serde(default)]
    pub managed_channels: Vec<String>,
    #[serde(default)]
    pub allow_search: bool,
    #[serde(default)]
    pub allow_shorts: bool,
    #[serde(default)]
    pub allow_comments: bool,
    /// Show the "related videos" sidebar and end screens. Clicking one still goes
    /// through the channel check; hiding them just avoids a wall of blocked pages.
    #[serde(default)]
    pub allow_recommendations: bool,
    /// YouTube Data API v3 key. Without it, channels are resolved through oEmbed,
    /// which only reports handles, so `@handle` entries are required in that mode.
    /// Usually kept out of this file, in `youtube-api-key` next to it.
    #[serde(default)]
    pub api_key: Option<String>,
    /// Names shown for channel-ID entries (start page, admin status), e.g.
    /// `{"UC…": "@khanacademy"}`. Display only: never used to allow anything.
    #[serde(default)]
    pub channel_labels: BTreeMap<String, String>,
}

impl YoutubePolicy {
    /// What to show for an allowed/managed entry: its label, or the entry itself.
    pub fn label<'a>(&'a self, entry: &'a str) -> &'a str {
        self.channel_labels.get(entry).map(String::as_str).unwrap_or(entry)
    }
}

/// Sites open only during set hours, e.g. `"entertainment": {"hours": "14:00-22:00", …}`.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Category {
    /// `HH:MM-HH:MM`, local time; the end is not included. An end earlier than
    /// the start runs past midnight (`20:00-02:00`).
    pub hours: String,
    #[serde(default)]
    pub sites: Vec<String>,
    /// `hours` in minutes since midnight, filled in by validation.
    #[serde(skip)]
    pub window: (u16, u16),
}

impl Category {
    /// Whether the category is open at `minute` (minutes since local midnight).
    pub fn open_at(&self, minute: u16) -> bool {
        let (start, end) = self.window;
        if start < end { (start..end).contains(&minute) } else { minute >= start || minute < end }
    }

    /// `"14:00"`: when it next opens.
    pub fn opens(&self) -> String {
        hhmm(self.window.0)
    }

    /// `"14:00–22:00"`, for people.
    pub fn hours_label(&self) -> String {
        format!("{}–{}", hhmm(self.window.0), hhmm(self.window.1))
    }
}

fn hhmm(m: u16) -> String {
    format!("{:02}:{:02}", m / 60, m % 60)
}

/// `"07:00-22:00"` → minutes since midnight (`24:00` is allowed as an end).
pub fn parse_hours(raw: &str) -> Result<(u16, u16), PolicyError> {
    let time = |t: &str| -> Option<u16> {
        let (h, m) = t.trim().split_once(':')?;
        let (h, m): (u16, u16) = (h.parse().ok()?, m.parse().ok()?);
        (m < 60 && (h < 24 || (h == 24 && m == 0))).then_some(h * 60 + m)
    };
    match raw.split_once('-').and_then(|(a, b)| Some((time(a)?, time(b)?))) {
        Some((a, b)) if a != b && a < 1440 => Ok((a, b % 1440)),
        _ => err(format!("hours \"{raw}\" must look like \"07:00-22:00\"")),
    }
}

/// Minutes since local midnight, now.
pub fn now_minute() -> u16 {
    use chrono::Timelike;
    let t = chrono::Local::now();
    (t.hour() * 60 + t.minute()) as u16
}

/// File next to the policy that holds the YouTube Data API key, so the policy
/// itself can be shared or committed without the secret.
pub const API_KEY_FILE: &str = "youtube-api-key";

/// Format check for a YouTube Data API key (Google keys are `AIza…`, 39 chars).
pub fn valid_api_key(key: &str) -> bool {
    (10..=100).contains(&key.len()) && key.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Policy {
    #[serde(default)]
    pub default_policy: DefaultPolicy,
    #[serde(default)]
    pub allowed_domains: Vec<String>,
    #[serde(default)]
    pub blocked_domains: Vec<String>,
    /// Sites open only during their category's hours (e.g. educational 07:00-22:00).
    /// These hours win over `allowed_domains` and `default_policy`.
    #[serde(default)]
    pub categories: BTreeMap<String, Category>,
    #[serde(default)]
    pub youtube: YoutubePolicy,
    #[serde(default)]
    pub downloads: bool,
    #[serde(default)]
    pub devtools: bool,
    /// Accepted for compatibility with the documented format; must be `false`
    /// because this browser never loads extensions.
    #[serde(default)]
    pub extensions: bool,
    /// Minutes of active browsing per local day. `None` = unlimited.
    #[serde(default)]
    pub daily_limit_minutes: Option<u32>,
    /// Extra (or, when negative, fewer) minutes on top of the daily limit for one
    /// local date, `YYYY-MM-DD`. Lets a parent grant time for today only.
    #[serde(default)]
    pub extra_minutes: BTreeMap<String, i32>,
    /// Settings for sites whose site file keeps them here (flags and lists, by
    /// site name). YouTube's are in `youtube`.
    #[serde(default)]
    pub sites: BTreeMap<String, serde_json::Map<String, serde_json::Value>>,
    /// The site files and this policy's settings for them (see `crate::sites`).
    #[serde(skip)]
    pub engine: Engine,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PolicyError(pub String);

impl fmt::Display for PolicyError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for PolicyError {}

fn err<T>(msg: impl Into<String>) -> Result<T, PolicyError> {
    Err(PolicyError(msg.into()))
}

impl Policy {
    /// Deny-everything policy used when the real policy is missing or invalid.
    pub fn lockdown() -> Self {
        let mut p = Policy {
            default_policy: DefaultPolicy::Deny,
            allowed_domains: Vec::new(),
            blocked_domains: Vec::new(),
            categories: BTreeMap::new(),
            youtube: YoutubePolicy::default(),
            downloads: false,
            devtools: false,
            extensions: false,
            daily_limit_minutes: None,
            extra_minutes: BTreeMap::new(),
            sites: BTreeMap::new(),
            engine: Engine::default(),
        };
        // Built-in site files with default settings; with none, every host is
        // decided by the (empty) website lists, so everything is still denied.
        if let Ok(set) = SiteSet::builtin() {
            let _ = p.attach_sites(set);
        }
        p
    }

    /// The category a host belongs to (the most specific listed domain wins).
    pub fn category_of(&self, host: &str) -> Option<(&str, &Category)> {
        self.categories
            .iter()
            .flat_map(|(n, c)| c.sites.iter().filter(|d| crate::decide::domain_matches(host, d)).map(move |d| (d.len(), n, c)))
            .max_by_key(|(len, _, _)| *len)
            .map(|(_, n, c)| (n.as_str(), c))
    }

    /// Names of the categories open at `minute`; when this changes, open pages
    /// must be checked again.
    pub fn open_categories(&self, minute: u16) -> Vec<&str> {
        self.categories.iter().filter(|(_, c)| c.open_at(minute)).map(|(n, _)| n.as_str()).collect()
    }

    /// Minutes allowed on `date` (`YYYY-MM-DD`): the daily limit plus that day's
    /// extra minutes, never below zero. `None` = unlimited.
    pub fn limit_on(&self, date: &str) -> Option<u32> {
        let base = i64::from(self.daily_limit_minutes?);
        let extra = i64::from(self.extra_minutes.get(date).copied().unwrap_or(0));
        Some((base + extra).max(0) as u32)
    }

    /// The policy file plus the site files in `sites/` next to it.
    pub fn load(path: &Path) -> Result<Self, PolicyError> {
        let text = std::fs::read_to_string(path)
            .map_err(|e| PolicyError(format!("cannot read {}: {e}", path.display())))?;
        Self::from_json_at(&text, path)
    }

    /// `text` as if it were the file at `path` (site files from `sites/` next to it).
    pub fn from_json_at(text: &str, path: &Path) -> Result<Self, PolicyError> {
        let dir = path.parent().map(|d| d.join(SITES_DIR));
        Self::parse(text, Arc::new(SiteSet::load(dir.as_deref())?))
    }

    /// With the built-in site files only.
    pub fn from_json(text: &str) -> Result<Self, PolicyError> {
        Self::parse(text, SiteSet::builtin()?)
    }

    pub fn parse(text: &str, sites: Arc<SiteSet>) -> Result<Self, PolicyError> {
        let mut p: Policy = serde_json::from_str(text)
            .map_err(|e| PolicyError(format!("invalid policy JSON: {e}")))?;
        p.normalize_and_validate()?;
        p.attach_sites(sites)?;
        Ok(p)
    }

    fn attach_sites(&mut self, set: Arc<SiteSet>) -> Result<(), PolicyError> {
        for name in self.sites.keys() {
            if !set.sites.iter().any(|s| &s.name == name && s.settings.is_none()) {
                return err(format!("sites: there is no site file for \"{name}\""));
            }
        }
        let data = set.sites.iter().map(|s| site_data(s, self)).collect::<Result<_, _>>()?;
        self.engine = Engine { set, data };
        Ok(())
    }

    fn normalize_and_validate(&mut self) -> Result<(), PolicyError> {
        if self.extensions {
            return err("\"extensions\": true is not supported; this browser never loads extensions");
        }
        if let Some(m) = self.daily_limit_minutes
            && m > 24 * 60
        {
            return err(format!("daily_limit_minutes must be 0..=1440, got {m}"));
        }
        for (date, &m) in &self.extra_minutes {
            if !is_date(date) {
                return err(format!("extra_minutes: \"{date}\" must be a date like \"2026-12-01\""));
            }
            if !(-1440..=1440).contains(&m) {
                return err(format!("extra_minutes[{date}] must be -1440..=1440, got {m}"));
            }
        }
        self.allowed_domains = normalize_domains(&self.allowed_domains, "allowed_domains")?;
        self.blocked_domains = normalize_domains(&self.blocked_domains, "blocked_domains")?;
        let mut seen: BTreeMap<String, String> =
            self.allowed_domains.iter().map(|d| (d.clone(), "allowed_domains".to_string())).collect();
        for (name, cat) in &mut self.categories {
            let ok = (1..=30).contains(&name.len())
                && name.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_');
            if !ok {
                return err(format!("categories: \"{name}\" must be a short lowercase name like \"educational\""));
            }
            cat.window = parse_hours(&cat.hours).map_err(|e| PolicyError(format!("categories.{name}: {e}")))?;
            cat.sites = normalize_domains(&cat.sites, &format!("categories.{name}.sites"))?;
            for d in &cat.sites {
                if let Some(other) = seen.insert(d.clone(), format!("categories.{name}")) {
                    return err(format!("{d} is in both {other} and categories.{name}; keep it in one place"));
                }
            }
        }

        let yt = &mut self.youtube;
        yt.allowed_channels = normalize_channels(&yt.allowed_channels, "allowed_channels")?;
        yt.managed_channels = normalize_channels(&yt.managed_channels, "managed_channels")?;
        if let Some(key) = &yt.api_key
            && !valid_api_key(key)
        {
            return err("youtube.api_key has an unexpected format");
        }
        for (id, label) in &yt.channel_labels {
            if !normalize_channel(id).is_ok_and(|c| c.starts_with("UC")) {
                return err(format!("youtube.channel_labels: \"{id}\" must be a channel ID (UC…)"));
            }
            if label.trim().is_empty() || label.chars().count() > 100 || label.chars().any(char::is_control) {
                return err(format!("youtube.channel_labels[{id}] must be 1-100 printable characters"));
            }
        }
        Ok(())
    }
}

fn is_date(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() == 10
        && b.iter().enumerate().all(|(i, &c)| if i == 4 || i == 7 { c == b'-' } else { c.is_ascii_digit() })
}

fn normalize_domains(list: &[String], field: &str) -> Result<Vec<String>, PolicyError> {
    list.iter()
        .map(|raw| normalize_domain(raw).map_err(|e| PolicyError(format!("{field}: {e}"))))
        .collect()
}

/// Bare domain, lowercased: `"*.Example.org."` → `"example.org"`.
pub fn normalize_domain(raw: &str) -> Result<String, PolicyError> {
    let d = raw.trim().to_ascii_lowercase();
    let d = d.trim_start_matches("*.").trim_start_matches('.').trim_end_matches('.');
    let valid = !d.is_empty()
        && d.len() <= 253
        && d.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'.')
        && !d.contains("..")
        && (d.contains('.') || d == "localhost");
    if valid {
        Ok(d.to_string())
    } else {
        err(format!("\"{raw}\" is not a bare domain like \"example.org\""))
    }
}

fn normalize_channels(list: &[String], field: &str) -> Result<Vec<String>, PolicyError> {
    list.iter()
        .map(|c| normalize_channel(c).map_err(|e| PolicyError(format!("youtube.{field}: {e}"))))
        .collect()
}

/// `UCxxxxxxxxxxxxxxxxxxxxxx` (kept as-is) or `@handle` (lowercased).
pub fn normalize_channel(raw: &str) -> Result<String, PolicyError> {
    let c = raw.trim();
    let id_char = |b: u8| b.is_ascii_alphanumeric() || b == b'_' || b == b'-';
    if c.len() == 24 && c.starts_with("UC") && c.bytes().all(id_char) {
        return Ok(c.to_string());
    }
    if let Some(h) = c.strip_prefix('@')
        && (3..=30).contains(&h.len())
        && h.bytes().all(|b| id_char(b) || b == b'.')
    {
        return Ok(format!("@{}", h.to_ascii_lowercase()));
    }
    err(format!(
        "\"{raw}\" must be a channel ID (UC…, 24 chars) or a handle (@name)"
    ))
}
