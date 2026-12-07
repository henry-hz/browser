//! Ticker on the UI thread: counts screen time while the window is focused,
//! picks up edits to the policy and API key files (the parent changes them
//! remotely over SSH), and re-checks open pages when a category opens or closes.

use crate::pages::{START_URL, TIMEUP_URL};
use crate::{nav, state, ui};
use cef::*;
use policy::{FrameKind, Verdict};
use std::cell::RefCell;

const TICK_SECS: u64 = 15;
const BLOCKED_PREFIX: &str = "safe://blocked/";

thread_local! {
    /// The categories open at the last tick.
    static OPEN: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

/// Whether a category opened or closed since the last tick.
fn hours_changed() -> bool {
    let policy = state::get().policy();
    let open: Vec<String> = policy.open_categories(policy::now_minute()).into_iter().map(String::from).collect();
    OPEN.with(|o| o.replace(open.clone()) != open)
}

pub fn start() {
    schedule(0);
}

fn schedule(delay_ms: i64) {
    let mut task = Tick::new();
    post_delayed_task(ThreadId::UI, Some(&mut task), delay_ms);
}

wrap_task! {
    struct Tick;

    impl Task {
        fn execute(&self) {
            tick();
            schedule((TICK_SECS * 1000) as i64);
        }
    }
}

fn tick() {
    let s = state::get();
    if let Some(host) = ui::active_host() {
        s.record_usage(TICK_SECS, host.as_deref());
    }
    let policy_changed = s.reload_policy();
    let key_changed = s.resolver.set_api_key(s.api_key());
    if key_changed {
        eprintln!("YouTube API key {}", if s.resolver.has_api_key() { "updated" } else { "removed" });
    }
    let hours = hours_changed();
    if hours || policy_changed || key_changed {
        apply_new_policy();
    }
    let remaining = s.remaining_secs();
    ui::set_remaining(remaining);
    if remaining == Some(0) {
        ui::show_time_up();
    }
}

/// Re-check every open tab against the new rules: pages that are now off-limits
/// are blocked, blocked pages that are now allowed open, and the built-in pages
/// refresh (site list, time left).
fn apply_new_policy() {
    let s = state::get();
    for (browser, url) in ui::tab_pages() {
        let Some(frame) = browser.main_frame() else { continue };
        let load = |u: &str| frame.load_url(Some(&CefString::from(u)));
        if url.starts_with(TIMEUP_URL) {
            if !s.time_up() {
                load(START_URL);
            }
        } else if url.starts_with(START_URL) {
            browser.reload();
        } else if let Some(target) = blocked_target(&url) {
            if !matches!(s.policy().evaluate(&target, FrameKind::Main), Verdict::Deny(_)) {
                load(&target);
            }
        } else if url.starts_with("http") {
            nav::address_changed(&browser, &url);
        }
    }
}

/// The page a "Zone locked" page stands in for (web pages only).
fn blocked_target(url: &str) -> Option<String> {
    if !url.starts_with(BLOCKED_PREFIX) {
        return None;
    }
    let u = url::Url::parse(url).ok()?;
    let target = u.query_pairs().find(|(k, _)| k == "url")?.1.into_owned();
    target.starts_with("http").then_some(target)
}
