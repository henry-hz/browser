//! Classifies YouTube URLs into the routes the policy cares about.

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

fn video(id: Option<&str>, make: fn(String) -> YtRoute) -> YtRoute {
    match id {
        Some(id) if is_video_id(id) => make(id.to_string()),
        _ => YtRoute::Other,
    }
}

pub fn route(url: &Url) -> YtRoute {
    let host = url.host_str().unwrap_or("").to_ascii_lowercase();
    let segs: Vec<&str> = url
        .path_segments()
        .map(|s| s.filter(|p| !p.is_empty()).collect())
        .unwrap_or_default();
    let query = |key: &str| {
        url.query_pairs()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.into_owned())
    };

    if host == "youtu.be" || host.ends_with(".youtu.be") {
        return video(segs.first().copied(), YtRoute::Watch);
    }

    match segs.as_slice() {
        [] => YtRoute::Home,
        ["watch"] => video(query("v").as_deref(), YtRoute::Watch),
        ["live" | "v", id] => video(Some(id), YtRoute::Watch),
        ["shorts", id, ..] => video(Some(id), YtRoute::Short),
        ["embed", "videoseries", ..] => YtRoute::Playlist,
        ["embed", id, ..] => video(Some(id), YtRoute::Embed),
        ["results" | "search", ..] => YtRoute::Search,
        ["feed" | "hashtag" | "gaming" | "trending" | "explore" | "podcasts", ..] => YtRoute::Feed,
        ["playlist", ..] => YtRoute::Playlist,
        ["redirect", ..] => YtRoute::Redirect(query("q")),
        ["signin" | "signin_passive" | "logout", ..] => YtRoute::Account,
        [first, ..] if first.starts_with("account") => YtRoute::Account,
        ["channel", id, ..] => YtRoute::Channel(ChannelRef::Id((*id).to_string())),
        ["c" | "user", name, ..] => YtRoute::Channel(ChannelRef::Legacy((*name).to_string())),
        [first, ..] if first.starts_with('@') => {
            YtRoute::Channel(ChannelRef::Handle(first.to_ascii_lowercase()))
        }
        _ => YtRoute::Other,
    }
}
