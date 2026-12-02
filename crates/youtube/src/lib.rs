//! Resolves a YouTube video ID to the channel that uploaded it.
//!
//! With an API key: YouTube Data API v3 (`videos` → channel ID, then `channels` →
//! handle, so both ID and `@handle` allowlist entries work).
//! Without a key: the public oEmbed endpoint, which only exposes the handle.
//!
//! Channel pages reached by `@handle` are resolved to their ID with the Data API
//! (`channels?forHandle=`), so allowlists can name channels by ID, which, unlike
//! a handle, can't be renamed or taken over.
//!
//! Lookups are blocking; call them off the UI thread. Successful results are cached;
//! failures are not, so the caller decides (the browser fails closed).

use policy::{ChannelInfo, youtube_url::is_video_id};
use serde_json::Value;
use std::collections::HashMap;
use std::sync::{Mutex, RwLock};
use std::time::{Duration, Instant};
use url::Url;

const CACHE_TTL: Duration = Duration::from_secs(24 * 60 * 60);
const HTTP_TIMEOUT: Duration = Duration::from_secs(8);
const API: &str = "https://www.googleapis.com/youtube/v3";

#[derive(Debug)]
pub struct ResolveError(pub String);

impl std::fmt::Display for ResolveError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for ResolveError {}

fn fail<T>(msg: impl Into<String>) -> Result<T, ResolveError> {
    Err(ResolveError(msg.into()))
}

type Cache = Mutex<HashMap<String, (ChannelInfo, Instant)>>;

pub struct Resolver {
    /// Replaceable while running (the parent can add or change the key remotely).
    api_key: RwLock<Option<String>>,
    agent: ureq::Agent,
    videos: Cache,
    /// `@handle` or `UC…` → channel, for channel pages and the admin tool.
    channels: Cache,
    /// channel ID → handle, so the second Data API call happens once per channel.
    handles: Mutex<HashMap<String, Option<String>>>,
}

fn cache_get(cache: &Cache, key: &str) -> Option<ChannelInfo> {
    let cache = cache.lock().ok()?;
    cache.get(key).filter(|(_, at)| at.elapsed() < CACHE_TTL).map(|(info, _)| info.clone())
}

fn cache_put(cache: &Cache, key: &str, info: &ChannelInfo) {
    if let Ok(mut c) = cache.lock() {
        c.insert(key.to_string(), (info.clone(), Instant::now()));
    }
}

impl Resolver {
    pub fn new(api_key: Option<String>) -> Self {
        let config = ureq::Agent::config_builder()
            .timeout_global(Some(HTTP_TIMEOUT))
            .build();
        Resolver {
            api_key: RwLock::new(api_key),
            agent: config.into(),
            videos: Mutex::new(HashMap::new()),
            channels: Mutex::new(HashMap::new()),
            handles: Mutex::new(HashMap::new()),
        }
    }

    fn key(&self) -> Option<String> {
        self.api_key.read().ok()?.clone()
    }

    pub fn has_api_key(&self) -> bool {
        self.key().is_some()
    }

    /// Use a new key (or none). Cached lookups are dropped, because results made
    /// without a key lack channel IDs. Returns `true` if the key changed.
    pub fn set_api_key(&self, key: Option<String>) -> bool {
        let Ok(mut current) = self.api_key.write() else { return false };
        if *current == key {
            return false;
        }
        *current = key;
        for cache in [&self.videos, &self.channels] {
            if let Ok(mut c) = cache.lock() {
                c.clear();
            }
        }
        if let Ok(mut h) = self.handles.lock() {
            h.clear();
        }
        true
    }

    /// Cached result only — never touches the network. Safe on the UI thread.
    pub fn cached(&self, video_id: &str) -> Option<ChannelInfo> {
        cache_get(&self.videos, video_id)
    }

    /// Cached channel lookup (`@handle` or `UC…`) only. Safe on the UI thread.
    pub fn cached_channel(&self, handle_or_id: &str) -> Option<ChannelInfo> {
        cache_get(&self.channels, handle_or_id)
    }

    /// The channel behind an `@handle` or `UC…` ID: ID, handle and title.
    /// Needs an API key (oEmbed has no channel lookup).
    pub fn resolve_channel(&self, handle_or_id: &str) -> Result<ChannelInfo, ResolveError> {
        if let Some(hit) = self.cached_channel(handle_or_id) {
            return Ok(hit);
        }
        let Some(key) = self.key() else {
            return fail("checking a channel by its @handle needs a YouTube API key");
        };
        let by = if handle_or_id.starts_with('@') { "forHandle" } else { "id" };
        let url = Url::parse_with_params(
            &format!("{API}/channels"),
            [("part", "snippet"), (by, handle_or_id), ("key", key.as_str())],
        )
        .map_err(|e| ResolveError(e.to_string()))?;
        let info = parse_channels_response(&self.get_json(&url)?)?;
        cache_put(&self.channels, handle_or_id, &info);
        Ok(info)
    }

    pub fn resolve(&self, video_id: &str) -> Result<ChannelInfo, ResolveError> {
        if !is_video_id(video_id) {
            return fail("not a YouTube video ID");
        }
        if let Some(hit) = self.cached(video_id) {
            return Ok(hit);
        }
        let info = match self.key() {
            Some(key) => self.resolve_with_api(video_id, &key)?,
            None => self.resolve_with_oembed(video_id)?,
        };
        cache_put(&self.videos, video_id, &info);
        Ok(info)
    }

    fn get_json(&self, url: &Url) -> Result<Value, ResolveError> {
        self.agent
            .get(url.as_str())
            .call()
            // The error text never includes the URL, which carries the key.
            .map_err(|e| ResolveError(format!("request failed: {}", describe(&e))))?
            .body_mut()
            .read_json::<Value>()
            .map_err(|e| ResolveError(format!("bad response: {e}")))
    }

    fn resolve_with_api(&self, video_id: &str, key: &str) -> Result<ChannelInfo, ResolveError> {
        let url = Url::parse_with_params(
            &format!("{API}/videos"),
            [("part", "snippet"), ("id", video_id), ("key", key)],
        )
        .map_err(|e| ResolveError(e.to_string()))?;
        let mut info = parse_videos_response(&self.get_json(&url)?)?;

        let id = info.id.clone().unwrap_or_default();
        let known = self.handles.lock().ok().and_then(|h| h.get(&id).cloned());
        info.handle = match known {
            Some(handle) => handle,
            None => {
                let url = Url::parse_with_params(
                    &format!("{API}/channels"),
                    [("part", "snippet"), ("id", id.as_str()), ("key", key)],
                )
                .map_err(|e| ResolveError(e.to_string()))?;
                // A missing handle is not fatal: the channel ID may still match.
                let handle = self.get_json(&url).ok().and_then(|v| parse_channels_handle(&v));
                if let Ok(mut h) = self.handles.lock() {
                    h.insert(id, handle.clone());
                }
                handle
            }
        };
        Ok(info)
    }

    fn resolve_with_oembed(&self, video_id: &str) -> Result<ChannelInfo, ResolveError> {
        let watch = format!("https://www.youtube.com/watch?v={video_id}");
        let url = Url::parse_with_params(
            "https://www.youtube.com/oembed",
            [("url", watch.as_str()), ("format", "json")],
        )
        .map_err(|e| ResolveError(e.to_string()))?;
        parse_oembed(&self.get_json(&url)?)
    }
}

/// `videos?part=snippet` → channel ID and title.
pub fn parse_videos_response(v: &Value) -> Result<ChannelInfo, ResolveError> {
    let snippet = &v["items"][0]["snippet"];
    let Some(id) = snippet["channelId"].as_str() else {
        return fail("video not found or not public");
    };
    Ok(ChannelInfo {
        id: Some(id.to_string()),
        handle: None,
        title: snippet["channelTitle"].as_str().map(str::to_string),
    })
}

/// Short reason for a failed request, e.g. a rejected key (HTTP 400/403).
fn describe(e: &ureq::Error) -> String {
    match e {
        ureq::Error::StatusCode(400 | 403) => "YouTube refused the request (is the API key valid and the \
            YouTube Data API v3 enabled for it?)"
            .into(),
        ureq::Error::StatusCode(code) => format!("YouTube answered HTTP {code}"),
        other => other.to_string(),
    }
}

/// `channels?part=snippet` (by `forHandle` or `id`) → ID, handle and title.
pub fn parse_channels_response(v: &Value) -> Result<ChannelInfo, ResolveError> {
    let item = &v["items"][0];
    let Some(id) = item["id"].as_str().filter(|id| id.starts_with("UC")) else {
        return fail("channel not found");
    };
    Ok(ChannelInfo {
        id: Some(id.to_string()),
        handle: parse_channels_handle(v),
        title: item["snippet"]["title"].as_str().map(str::to_string),
    })
}

/// `channels?part=snippet` → `@handle` (from `customUrl`).
pub fn parse_channels_handle(v: &Value) -> Option<String> {
    let custom = v["items"][0]["snippet"]["customUrl"].as_str()?;
    let handle = custom.strip_prefix('@').unwrap_or(custom);
    (!handle.is_empty()).then(|| format!("@{}", handle.to_ascii_lowercase()))
}

/// oEmbed → handle (or channel ID for channels without a handle).
pub fn parse_oembed(v: &Value) -> Result<ChannelInfo, ResolveError> {
    let Some(author_url) = v["author_url"].as_str() else {
        return fail("oEmbed response has no author_url");
    };
    let Ok(url) = Url::parse(author_url) else {
        return fail("oEmbed author_url is not a URL");
    };
    let host_ok = url.host_str().is_some_and(policy::youtube_url::is_youtube_host);
    let segs: Vec<&str> = url.path_segments().map(|s| s.collect()).unwrap_or_default();
    let mut info = ChannelInfo {
        title: v["author_name"].as_str().map(str::to_string),
        ..Default::default()
    };
    match segs.as_slice() {
        [h, ..] if host_ok && h.starts_with('@') && h.len() > 1 => {
            info.handle = Some(h.to_ascii_lowercase());
        }
        ["channel", id, ..] if host_ok && id.starts_with("UC") => {
            info.id = Some((*id).to_string());
        }
        _ => return fail(format!("cannot identify channel from {author_url}")),
    }
    Ok(info)
}
