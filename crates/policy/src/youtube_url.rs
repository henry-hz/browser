//! YouTube helpers: host and video-ID checks, and a typed view of the routes in
//! config/sites/youtube.yaml.

use url::Url;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChannelRef {
    /// `/channel/UC…`
    Id(String),
    /// `/@handle` (lowercased, with the `@`)
    Handle(String),
    /// `/c/name` or `/user/name` — legacy URLs that cannot be checked offline.
    Legacy(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum YtRoute {
    Home,
    /// A single video page (`/watch?v=`, `youtu.be/`, `/live/`).
    Watch(String),
    Short(String),
    /// Embedded player (`/embed/ID`, also on youtube-nocookie.com).
    Embed(String),
    Channel(ChannelRef),
    Search,
    /// Home-like feeds: subscriptions, trending, hashtags, explore…
    Feed,
    Playlist,
    /// Sign-in/out hand-off and account settings (`/signin`, `/logout`, `/account…`).
    Account,
    /// `youtube.com/redirect?q=…` — an outbound link; the target is what matters.
    Redirect(Option<String>),
    Other,
}

pub fn is_youtube_host(host: &str) -> bool {
    const ROOTS: [&str; 3] = ["youtube.com", "youtu.be", "youtube-nocookie.com"];
    ROOTS.iter().any(|r| host == *r || host.ends_with(&format!(".{r}")))
}

/// YouTube video IDs are exactly 11 URL-safe base64 characters.
pub fn is_video_id(id: &str) -> bool {
    id.len() == 11 && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

/// The page type of a YouTube address, by the routes of the built-in
/// config/sites/youtube.yaml (the browser itself decides with the active site
/// files; this view is for callers and tests that want a typed answer).
pub fn route(url: &Url) -> YtRoute {
    let Ok(set) = crate::sites::SiteSet::builtin() else { return YtRoute::Other };
    let Some(site) = set.site("youtube") else { return YtRoute::Other };
    let host = url.host_str().unwrap_or("").trim_end_matches('.').to_ascii_lowercase();
    let m = site.route(url, &host);
    let cap = |name: &str| m.get(name).unwrap_or_default().to_string();
    match m.route.unwrap_or("") {
        "home" => YtRoute::Home,
        "watch" => YtRoute::Watch(cap("video")),
        "shorts" => YtRoute::Short(cap("video")),
        "embed" => YtRoute::Embed(cap("video")),
        "channel" => YtRoute::Channel(ChannelRef::Id(cap("channel"))),
        "handle" => YtRoute::Channel(ChannelRef::Handle(cap("handle"))),
        "legacy" => YtRoute::Channel(ChannelRef::Legacy(cap("name"))),
        "search" => YtRoute::Search,
        "feeds" => YtRoute::Feed,
        "playlist" => YtRoute::Playlist,
        "account" => YtRoute::Account,
        "redirect" => YtRoute::Redirect(url.query_pairs().find(|(k, _)| k == "q").map(|(_, v)| v.into_owned())),
        _ => YtRoute::Other,
    }
}
