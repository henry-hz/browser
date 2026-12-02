//! Parental-control policy engine. No browser dependencies, so every rule is
//! unit-testable and the same crate can back other front ends (e.g. an admin panel).

mod config;
mod decide;
pub mod history;
pub mod sites;
mod usage;
pub mod youtube_url;

pub use config::{
    API_KEY_FILE, Category, DefaultPolicy, Policy, PolicyError, YoutubePolicy, normalize_channel, normalize_domain, now_minute, parse_hours, valid_api_key,
};
pub use decide::{
    ChannelInfo, FrameKind, GOOGLE_SIGNIN_HOST, INTERNAL_PAGES, INTERNAL_SCHEME, STUDIO_HOST, Tweaks, Verdict,
};
pub use usage::Usage;
