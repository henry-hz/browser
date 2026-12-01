//! Policy file format and validation.
//!
//! The policy is the trust boundary between the parent (who writes it) and the
//! browser. Anything that does not validate is rejected as a whole; the shell then
//! falls back to [`Policy::lockdown`] (deny everything) rather than guessing.

use serde::Deserialize;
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
    #[serde(default)]
    pub api_key: Option<String>,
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
        }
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
        self.allowed_domains = normalize_domains(&self.allowed_domains, "allowed_domains")?;
        self.blocked_domains = normalize_domains(&self.blocked_domains, "blocked_domains")?;

        let yt = &mut self.youtube;
        yt.allowed_channels = normalize_channels(&yt.allowed_channels, "allowed_channels")?;
        yt.managed_channels = normalize_channels(&yt.managed_channels, "managed_channels")?;
        if let Some(key) = &yt.api_key {
            let ok = (10..=100).contains(&key.len())
                && key.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-');
            if !ok {
                return err("youtube.api_key has an unexpected format");
            }
        }
        Ok(())
    }
}

fn normalize_domains(list: &[String], field: &str) -> Result<Vec<String>, PolicyError> {
    list.iter()
        .map(|raw| {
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
                err(format!("{field}: \"{raw}\" is not a bare domain like \"example.org\""))
            }
        })
        .collect()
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
