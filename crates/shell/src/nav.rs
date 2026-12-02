//! Navigation enforcement: turns policy verdicts into CEF actions.
//!
//! * `before_browse` — every main/sub-frame navigation and redirect (authoritative).
//! * `load_start` — on YouTube, injects a lock that turns in-page (single-page-app)
//!   navigation into real page loads, so they all go through `before_browse`.
//! * `address_changed` — backstop: if an in-page navigation slips past the lock,
//!   it is re-issued as a real navigation (or blocked) before the new video plays.
//! * `load_end` — cosmetic YouTube tweaks (hide comments/Shorts/search).
//!
//! YouTube Studio (only reachable with `managed_channels`) is left alone: no lock,
//! no hiding, and its own YouTube frames (previews of possibly private uploads,
//! which the channel check cannot resolve) are allowed.

use crate::pages::{TIMEUP_URL, blocked_url};
use crate::{history, state, tasks};
use cef::*;
use policy::youtube_url::{ChannelRef, YtRoute, is_youtube_host, route};
use policy::{ChannelInfo, FrameKind, STUDIO_HOST, Verdict};
use url::Url;

fn frame_kind(frame: &Frame) -> FrameKind {
    if frame.is_main() != 0 { FrameKind::Main } else { FrameKind::Sub }
}

fn frame_id(frame: &Frame) -> String {
    CefString::from(&frame.identifier()).to_string()
}

fn frame_url(frame: &Frame) -> Option<Url> {
    Url::parse(&CefString::from(&frame.url()).to_string()).ok()
}

fn host(url: &Url) -> String {
    url.host_str().unwrap_or("").trim_end_matches('.').to_ascii_lowercase()
}

/// A YouTube frame inside a tab whose page is YouTube Studio.
fn studio_subframe(browser: &Browser, url: &str) -> bool {
    let studio = state::get().policy().manages_channels()
        && browser.main_frame().and_then(|f| frame_url(&f)).is_some_and(|u| host(&u) == STUDIO_HOST);
    studio && Url::parse(url).is_ok_and(|u| u.scheme() == "https" && is_youtube_host(&host(&u)))
}

/// Returns `true` to cancel the navigation.
pub fn before_browse(browser: &Browser, frame: &Frame, url: &str) -> bool {
    let s = state::get();
    let kind = frame_kind(frame);
    let browser_id = browser.identifier();

    if s.time_up() && !url.starts_with("safe:") {
        if kind == FrameKind::Main {
            history::blocked(browser_id, url, "Screen time was up.");
            tasks::load(browser_id, None, TIMEUP_URL.to_string());
        }
        return true;
    }

    if kind == FrameKind::Sub && studio_subframe(browser, url) {
        return false;
    }
    let verdict = match cached_verdict(s.policy().evaluate(url, kind)) {
        Ok(v) => v,
        Err(lookup) => {
            // Unknown channel: cancel now, resolve off-thread, then retry or block.
            let frame = (kind == FrameKind::Sub).then(|| frame_id(frame));
            spawn_check(browser_id, frame, url.to_string(), lookup);
            return true;
        }
    };
    match verdict {
        Verdict::Allow => false,
        Verdict::Deny(reason) => {
            // Blocked sub-frames (ads, embeds) are just left empty.
            if kind == FrameKind::Main {
                history::blocked(browser_id, url, &reason);
                tasks::load(browser_id, None, blocked_url(url, &reason));
            }
            true
        }
        Verdict::CheckVideo(_) | Verdict::CheckChannel(_) => true,
    }
}

/// A channel lookup that must happen before a verdict is final.
enum Lookup {
    Video(String),
    Channel(String),
}

/// Turn "check the channel" verdicts into a final one from the cache, or say
/// which lookup is needed.
fn cached_verdict(verdict: Verdict) -> Result<Verdict, Lookup> {
    let s = state::get();
    match verdict {
        Verdict::CheckVideo(id) => match s.resolver.cached(&id) {
            Some(info) => Ok(s.policy().video_verdict(&info)),
            None => Err(Lookup::Video(id)),
        },
        Verdict::CheckChannel(handle) => match s.resolver.cached_channel(&handle) {
            Some(info) => Ok(s.policy().channel_verdict(&info)),
            None => Err(Lookup::Channel(handle)),
        },
        v => Ok(v),
    }
}

/// Main-frame URL changed, including in-page changes that `before_browse` misses.
/// Anything not already approved is re-issued as a real navigation, which tears
/// down the page (and its player) and runs the full check in `before_browse`.
pub fn address_changed(browser: &Browser, url: &str) {
    let s = state::get();
    let id = browser.identifier();
    match cached_verdict(s.policy().evaluate(url, FrameKind::Main)) {
        Err(_) => tasks::load(id, None, url.to_string()),
        Ok(Verdict::Deny(reason)) => {
            history::blocked(id, url, &reason);
            tasks::load(id, None, blocked_url(url, &reason));
        }
        // The page actually shown, including in-page changes: the history entry.
        Ok(_) => history::visit(id, url),
    }
}

/// Resolve a video's or channel page's channel on a worker thread; then load the
/// original URL (now cached, so it passes straight through) or the blocked page.
/// Lookup failures block: the browser fails closed.
fn spawn_check(browser_id: i32, frame: Option<String>, url: String, lookup: Lookup) {
    std::thread::spawn(move || {
        let s = state::get();
        let (result, what) = match &lookup {
            Lookup::Video(id) => (
                s.resolver.resolve(id).map(|i| s.policy().video_verdict(&i)),
                "Could not check which channel this video is from",
            ),
            Lookup::Channel(h) => (
                s.resolver.resolve_channel(h).map(|i| s.policy().channel_verdict(&i)),
                "Could not check this YouTube channel",
            ),
        };
        let reason = match result {
            Ok(Verdict::Allow) => None,
            Ok(Verdict::Deny(reason)) => Some(reason),
            Ok(_) => return,
            Err(e) => Some(format!("{what} ({e}).")),
        };
        if let (Some(reason), None) = (&reason, &frame) {
            history::blocked(browser_id, &url, reason);
        }
        let next = match reason {
            None => url,
            Some(reason) => blocked_url(&url, &reason),
        };
        // A blocked embed stays empty rather than showing a page in a tiny frame.
        if frame.is_some() && next.starts_with("safe:") {
            return;
        }
        tasks::load(browser_id, frame, next);
    });
}

/// Main frame of YouTube's public site (not Studio or the sign-in hand-off).
fn youtube_site_page(frame: &Frame) -> Option<Url> {
    if frame.is_main() == 0 {
        return None;
    }
    let url = frame_url(frame)?;
    let h = host(&url);
    (is_youtube_host(&h) && h != STUDIO_HOST && !h.starts_with("accounts.")).then_some(url)
}

/// A page or video of one of the child's own channels.
fn managed_page(url: &Url) -> bool {
    let s = state::get();
    let info = match route(url) {
        YtRoute::Watch(id) | YtRoute::Embed(id) => s.resolver.cached(&id),
        YtRoute::Channel(ChannelRef::Id(id)) => Some(ChannelInfo { id: Some(id), ..Default::default() }),
        YtRoute::Channel(ChannelRef::Handle(h)) => s
            .resolver
            .cached_channel(&h)
            .or(Some(ChannelInfo { handle: Some(h), ..Default::default() })),
        _ => None,
    };
    info.is_some_and(|i| s.policy().channel_managed(&i))
}

pub fn load_start(frame: &Frame) {
    if state::get().policy().youtube_restricted() && youtube_site_page(frame).is_some() {
        run_js(frame, NAV_LOCK_JS);
    }
}

pub fn load_end(frame: &Frame) {
    if let Some(url) = youtube_site_page(frame) {
        run_js(frame, &youtube_css_js(managed_page(&url)));
    }
    #[cfg(debug_assertions)]
    dev_script(frame);
}

fn run_js(frame: &Frame, code: &str) {
    frame.execute_java_script(Some(&CefString::from(code)), None, 0);
}

/// Turns YouTube's in-page navigation into real page loads. "Same page" means
/// same path and same `v=`, so seeking (`&t=`) or tracking params don't reload.
const NAV_LOCK_JS: &str = r#"(function () {
  if (window.__safeNavLock) return; window.__safeNavLock = true;
  function key(u) { return u.pathname + '|' + (u.searchParams.get('v') || ''); }
  function other(href) {
    var u = new URL(href, location.href);
    return key(u) !== key(new URL(location.href)) ? u : null;
  }
  // Link clicks: take over before YouTube's router sees them.
  document.addEventListener('click', function (e) {
    if (e.button !== 0 || e.ctrlKey || e.metaKey || e.shiftKey) return;
    var a = e.target && e.target.closest && e.target.closest('a[href]');
    var u = a && other(a.href);
    if (!u) return;
    e.preventDefault(); e.stopImmediatePropagation(); location.assign(u.href);
  }, true);
  // Navigation YouTube starts by itself: autoplay, keyboard shortcuts, player buttons.
  document.addEventListener('yt-navigate-start', function (e) {
    var d = e.detail || {}, m = d.endpoint && d.endpoint.commandMetadata;
    var url = d.url || (m && m.webCommandMetadata && m.webCommandMetadata.url);
    var u = url && other(url);
    if (u) { e.stopImmediatePropagation(); location.assign(u.href); }
  }, true);
  // Any history change to a different page becomes a real page load.
  ['pushState', 'replaceState'].forEach(function (name) {
    var orig = history[name];
    history[name] = function (state, title, url) {
      var u = url != null && other(url);
      if (u) { location.assign(u.href); return; }
      return orig.apply(this, arguments);
    };
  });
})();"#;

/// CSS hiding is cosmetic (YouTube's markup changes); navigation checks are the
/// real enforcement.
fn youtube_css_js(own_channel: bool) -> String {
    let policy = state::get().policy();
    let yt = &policy.youtube;
    let mut css: Vec<&str> = Vec::new();
    if !yt.allow_comments && !own_channel {
        css.push("ytd-comments, #comments, ytm-comment-section-renderer, ytd-comments-entry-point-header-renderer");
    }
    if !yt.allow_shorts {
        css.push("ytd-reel-shelf-renderer, ytd-rich-shelf-renderer[is-shorts], a[href^=\"/shorts\"], ytd-guide-entry-renderer:has(a[title=\"Shorts\"]), ytd-mini-guide-entry-renderer[aria-label=\"Shorts\"], yt-tab-shape[tab-title=\"Shorts\"]");
    }
    if !yt.allow_search {
        css.push("ytd-searchbox, yt-searchbox, #search-icon-legacy, ytd-masthead #center");
    }
    if !yt.allow_recommendations {
        css.push("#related, ytd-watch-next-secondary-results-renderer, .ytp-endscreen-content, .ytp-ce-element, .ytp-autonav-toggle-button-container");
    }
    if css.is_empty() {
        return String::new();
    }
    let rule = format!("{} {{ display: none !important; }}", css.join(", "));
    format!(
        "(function(){{ if (window.__safeCss) return; window.__safeCss = true; \
         var s = document.createElement('style'); s.textContent = {}; \
         (document.head || document.documentElement).appendChild(s); }})();",
        serde_json::Value::String(rule)
    )
}

/// Debug builds only: run `SAFE_BROWSER_DEV_JS` once in the first non-internal
/// page, for scripted end-to-end tests.
#[cfg(debug_assertions)]
fn dev_script(frame: &Frame) {
    use std::sync::atomic::{AtomicBool, Ordering};
    static DONE: AtomicBool = AtomicBool::new(false);
    let url = CefString::from(&frame.url()).to_string();
    if frame.is_main() == 0 || url.starts_with("safe:") {
        return;
    }
    if let Ok(js) = std::env::var("SAFE_BROWSER_DEV_JS")
        && !DONE.swap(true, Ordering::SeqCst)
    {
        run_js(frame, &js);
    }
}
