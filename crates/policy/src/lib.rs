//! Parental-control policy engine. No browser dependencies, so every rule is
//! unit-testable and the same crate can back other front ends (e.g. an admin panel).

mod config;
mod decide;
mod usage;
pub mod youtube_url;

pub use config::{DefaultPolicy, Policy, PolicyError, YoutubePolicy, normalize_channel, normalize_domain};
pub use decide::{
    ChannelInfo, FrameKind, GOOGLE_SIGNIN_HOST, INTERNAL_PAGES, INTERNAL_SCHEME, STUDIO_HOST, Verdict,
};
pub use usage::Usage;
