//! Policy file format and validation.
//!
//! The policy is the trust boundary between the parent (who writes it) and the
//! browser. Anything that does not validate is rejected as a whole; the shell then
//! falls back to [`Policy::lockdown`] (deny everything) rather than guessing.

use serde::Deserialize;
use std::collections::BTreeMap;
use std::fmt;
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum DefaultPolicy {
    /// Only `allowed_domains` (and approved YouTube content) may be visited.
    #[default]
    Deny,
    /// Everything except `blocked_domains` may be visited.
    Allow,
}

#[derive(Debug, Clone, Default, Deserialize)]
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
        Policy {
            default_policy: DefaultPolicy::Deny,
            allowed_domains: Vec::new(),
            blocked_domains: Vec::new(),
            youtube: YoutubePolicy::default(),
            downloads: false,
            devtools: false,
            extensions: false,
            daily_limit_minutes: None,
            extra_minutes: BTreeMap::new(),
        }
    }

    /// Minutes allowed on `date` (`YYYY-MM-DD`): the daily limit plus that day's
    /// extra minutes, never below zero. `None` = unlimited.
    pub fn limit_on(&self, date: &str) -> Option<u32> {
        let base = i64::from(self.daily_limit_minutes?);
        let extra = i64::from(self.extra_minutes.get(date).copied().unwrap_or(0));
        Some((base + extra).max(0) as u32)
    }

    pub fn load(path: &Path) -> Result<Self, PolicyError> {
        let text = std::fs::read_to_string(path)
            .map_err(|e| PolicyError(format!("cannot read {}: {e}", path.display())))?;
        Self::from_json(&text)
    }

    pub fn from_json(text: &str) -> Result<Self, PolicyError> {
        let mut p: Policy = serde_json::from_str(text)
            .map_err(|e| PolicyError(format!("invalid policy JSON: {e}")))?;
        p.normalize_and_validate()?;
        Ok(p)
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
