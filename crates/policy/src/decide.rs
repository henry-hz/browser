//! The navigation decision: given a URL, allow it, deny it, or ask the caller to
//! resolve a YouTube video's channel first.

use crate::config::{DefaultPolicy, Policy};
use crate::youtube_url::{ChannelRef, YtRoute, is_youtube_host, route};
use url::Url;

/// Internal pages served by the browser itself (`safe://<page>`).
pub const INTERNAL_SCHEME: &str = "safe";
pub const INTERNAL_PAGES: [&str; 3] = ["start", "blocked", "timeup"];

/// Opened up only when the policy has `managed_channels`: signing in to Google
/// and running the channel in YouTube Studio.
pub const GOOGLE_SIGNIN_HOST: &str = "accounts.google.com";
pub const STUDIO_HOST: &str = "studio.youtube.com";
const YOUTUBE_ACCOUNT_HOST: &str = "accounts.youtube.com";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FrameKind {
    Main,
    Sub,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    Allow,
    Deny(String),
    /// Allowed only if this video belongs to an approved channel; resolve it with
    /// the `youtube` crate, then call [`Policy::video_verdict`].
    CheckVideo(String),
    /// A channel page reached by `@handle` while the lists name channels by ID:
    /// resolve the handle to its ID, then call [`Policy::channel_verdict`]. (A handle
    /// can be renamed or taken over; the ID cannot.)
    CheckChannel(String),
}

/// What is known about a video's channel after resolving it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ChannelInfo {
    /// `UC…` channel ID, when the resolver could determine it.
    pub id: Option<String>,
    /// `@handle`, lowercased, when the resolver could determine it.
    pub handle: Option<String>,
    pub title: Option<String>,
}

fn deny(reason: impl Into<String>) -> Verdict {
    Verdict::Deny(reason.into())
}

fn domain_matches(host: &str, domain: &str) -> bool {
    host == domain
        || (host.len() > domain.len()
            && host.ends_with(domain)
            && host.as_bytes()[host.len() - domain.len() - 1] == b'.')
}

impl Policy {
    fn domain_listed(list: &[String], host: &str) -> bool {
        list.iter().any(|d| domain_matches(host, d))
    }

    fn host_allowed(&self, host: &str) -> bool {
        if Self::domain_listed(&self.blocked_domains, host) {
            return false;
        }
        match self.default_policy {
            DefaultPolicy::Allow => true,
            DefaultPolicy::Deny => Self::domain_listed(&self.allowed_domains, host),
        }
    }

    pub fn youtube_restricted(&self) -> bool {
        !self.youtube.allowed_channels.is_empty() || self.manages_channels()
    }

    /// Whether the child runs a channel of their own (see `managed_channels`).
    pub fn manages_channels(&self) -> bool {
        !self.youtube.managed_channels.is_empty()
    }

    /// Some allowed/managed entries are channel IDs rather than handles.
    fn lists_channel_ids(&self) -> bool {
        let yt = &self.youtube;
        yt.allowed_channels.iter().chain(&yt.managed_channels).any(|c| c.starts_with("UC"))
    }

    fn channel_listed(list: &[String], info: &ChannelInfo) -> bool {
        list.iter().any(|entry| {
            info.id.as_deref() == Some(entry.as_str())
                || info.handle.as_deref().map(str::to_ascii_lowercase).as_deref()
                    == Some(entry.as_str())
        })
    }

    /// Watchable: approved or managed.
    pub fn channel_allowed(&self, info: &ChannelInfo) -> bool {
        Self::channel_listed(&self.youtube.allowed_channels, info) || self.channel_managed(info)
    }

    /// One of the child's own channels: comments are shown on its pages and videos.
    pub fn channel_managed(&self, info: &ChannelInfo) -> bool {
        Self::channel_listed(&self.youtube.managed_channels, info)
    }

    /// Decide whether `url` may be loaded into a frame of the given kind.
    pub fn evaluate(&self, url: &str, frame: FrameKind) -> Verdict {
        self.evaluate_depth(url, frame, 0)
    }

    fn evaluate_depth(&self, url: &str, frame: FrameKind, depth: u8) -> Verdict {
        let Ok(parsed) = Url::parse(url) else {
            return deny("That address is not valid.");
        };
        match parsed.scheme() {
            "http" | "https" => {}
            INTERNAL_SCHEME => {
                let page = parsed.host_str().unwrap_or("");
                return if INTERNAL_PAGES.contains(&page) {
                    Verdict::Allow
                } else {
                    deny("Unknown internal page.")
                };
            }
            "about" if matches!(parsed.path(), "blank" | "srcdoc") => return Verdict::Allow,
            // Frames created by an already-allowed page (rich editors, players).
            "data" | "blob" if frame == FrameKind::Sub => return Verdict::Allow,
            other => return deny(format!("\"{other}:\" addresses are not allowed.")),
        }

        let host = parsed
            .host_str()
            .unwrap_or("")
            .trim_end_matches('.')
            .to_ascii_lowercase();
        if host.is_empty() {
            return deny("That address has no host.");
        }

        if is_youtube_host(&host) {
            return self.evaluate_youtube(&parsed, &host, frame, depth);
        }
        if host == GOOGLE_SIGNIN_HOST
            && self.manages_channels()
            && !Self::domain_listed(&self.blocked_domains, &host)
        {
            return Verdict::Allow;
        }
        if self.host_allowed(&host) {
            Verdict::Allow
        } else {
            deny(format!("{host} is not on the list of allowed websites."))
        }
    }

    fn evaluate_youtube(&self, url: &Url, host: &str, frame: FrameKind, depth: u8) -> Verdict {
        let yt = &self.youtube;
        let restricted = self.youtube_restricted();
        if Self::domain_listed(&self.blocked_domains, host) {
            return deny("YouTube is blocked.");
        }
        if matches!(host, STUDIO_HOST | YOUTUBE_ACCOUNT_HOST) {
            return if self.manages_channels() {
                Verdict::Allow
            } else {
                deny("YouTube Studio and YouTube accounts are turned off.")
            };
        }
        if !restricted && !self.host_allowed(host) {
            return deny("YouTube is not on the list of allowed websites.");
        }

        let r = route(url);
        match &r {
            YtRoute::Short(_) if !yt.allow_shorts => return deny("YouTube Shorts are turned off."),
            YtRoute::Search if !yt.allow_search => return deny("YouTube search is turned off."),
            YtRoute::Redirect(target) => {
                return match target {
                    Some(t) if depth == 0 => self.evaluate_depth(t, frame, 1),
                    _ => deny("That link could not be checked."),
                };
            }
            _ => {}
        }
        if !restricted {
            return Verdict::Allow;
        }

        match r {
            YtRoute::Watch(id) | YtRoute::Embed(id) | YtRoute::Short(id) => Verdict::CheckVideo(id),
            YtRoute::Channel(ChannelRef::Id(id)) => {
                let info = ChannelInfo { id: Some(id), ..Default::default() };
                self.channel_verdict(&info)
            }
            YtRoute::Channel(ChannelRef::Handle(h)) => {
                let info = ChannelInfo { handle: Some(h.clone()), ..Default::default() };
                match self.channel_verdict(&info) {
                    Verdict::Deny(_) if self.lists_channel_ids() => Verdict::CheckChannel(h),
                    v => v,
                }
            }
            YtRoute::Channel(ChannelRef::Legacy(name)) => {
                deny(format!("Old-style channel link \"{name}\" cannot be checked; use the channel's @handle."))
            }
            // Results still only lead to videos that pass the channel check.
            YtRoute::Search => Verdict::Allow,
            YtRoute::Home | YtRoute::Feed => {
                deny("The YouTube home page and feeds are turned off. Use the start page to pick a channel.")
            }
            YtRoute::Playlist => deny("Playlists can mix channels, so they are turned off."),
            YtRoute::Account if self.manages_channels() => Verdict::Allow,
            YtRoute::Account => deny("Signing in to YouTube is turned off."),
            YtRoute::Redirect(_) => unreachable!("handled above"),
            YtRoute::Other => deny("This part of YouTube is not available."),
        }
    }

    /// Verdict for a channel page once its channel is known.
    pub fn channel_verdict(&self, info: &ChannelInfo) -> Verdict {
        if self.channel_allowed(info) {
            Verdict::Allow
        } else {
            deny("This YouTube channel is not on the approved list.")
        }
    }

    /// Verdict for a video once its channel is known.
    pub fn video_verdict(&self, info: &ChannelInfo) -> Verdict {
        if self.channel_allowed(info) {
            Verdict::Allow
        } else {
            let who = info.title.as_deref().or(info.handle.as_deref()).unwrap_or("this channel");
            deny(format!("Videos from {who} are not on the approved list."))
        }
    }
}
