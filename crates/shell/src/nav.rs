//! Navigation enforcement: turns policy verdicts into CEF actions.
//!
//! * `before_browse` — every main/sub-frame navigation and redirect (authoritative).
//! * `load_start` — runs the built-in scripts a site file asks for, e.g. YouTube's
//!   `nav_lock`, which turns in-page (single-page-app) navigation into real page
//!   loads, so they all go through `before_browse`.
//! * `address_changed` — backstop: if an in-page navigation slips past the lock,
//!   it is re-issued as a real navigation (or blocked) before the new video plays.
//! * `load_end` — cosmetic changes from the site file (hide comments/Shorts/search).
//!
//! YouTube Studio (only reachable with `managed_channels`) is left alone: no lock,
//! no hiding, and its own YouTube frames (previews of possibly private uploads,
//! which the channel check cannot resolve) are allowed.

use crate::pages::{TIMEUP_URL, blocked_url};
use crate::{history, state, tasks};
use cef::*;
use policy::youtube_url::is_youtube_host;
use policy::{ChannelInfo, FrameKind, Policy, STUDIO_HOST, Verdict};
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

/// A page or video of one of the child's own channels. Uses the captures the
/// site file names `video`, `channel` and `handle`.
fn managed_page(policy: &Policy, url: &Url) -> bool {
    let s = state::get();
    let Some(m) = policy.route_of(url) else { return false };
    let info = if let Some(video) = m.get("video") {
        s.resolver.cached(video)
    } else if let Some(id) = m.get("channel") {
        Some(ChannelInfo { id: Some(id.to_string()), ..Default::default() })
    } else if let Some(h) = m.get("handle") {
        s.resolver.cached_channel(h).or(Some(ChannelInfo { handle: Some(h.to_string()), ..Default::default() }))
    } else {
        None
    };
    info.is_some_and(|i| policy.channel_managed(&i))
}

/// The built-in scripts site files can ask for.
fn script(name: &str) -> Option<&'static str> {
    match name {
        "nav_lock" => Some(NAV_LOCK_JS),
        "hd_video" => Some(HD_VIDEO_JS),
        _ => None,
    }
}

pub fn load_start(frame: &Frame) {
    let Some(url) = frame_url(frame).filter(|_| frame.is_main() != 0) else { return };
    let Some(tweaks) = state::get().policy().page_tweaks(url.as_str(), false) else { return };
    for code in tweaks.scripts.iter().filter_map(|n| script(n)) {
        run_js(frame, code);
    }
}

pub fn load_end(frame: &Frame) {
    if let Some(url) = frame_url(frame).filter(|_| frame.is_main() != 0) {
        let policy = state::get().policy();
        if let Some(tweaks) = policy.page_tweaks(url.as_str(), managed_page(&policy, &url)) {
            run_js(frame, &hide_js(&tweaks.hide));
        }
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

/// Plays each video in HD instead of YouTube's "Auto", which picks by player size
/// and starts low (240p in a normal window). The highest level the screen can
/// show, at most 1080p: without H.264 in this browser, HD comes as AV1 or VP9,
/// decoded by the processor, and 1440p/4K would stutter. Once per video, so a
/// quality chosen in the player's menu afterwards stays.
const HD_VIDEO_JS: &str = r#"(function () {
  if (window.__safeHd) return; window.__safeHd = true;
  var px = Math.min(screen.width, screen.height) * (window.devicePixelRatio || 1);
  var order = [['hd1080', 1080], ['hd720', 720], ['large', 480]];
  var done = '';
  setInterval(function () {
    var p = document.getElementById('movie_player');
    if (!p || !p.getAvailableQualityLevels || !p.getVideoData || !p.setPlaybackQualityRange) return;
    var id = (p.getVideoData() || {}).video_id, levels = p.getAvailableQualityLevels();
    if (!id || id === done || !levels.length) return;
    done = id;
    for (var i = 0; i < order.length; i++) {
      if (order[i][1] <= px + 1 && levels.indexOf(order[i][0]) >= 0) {
        p.setPlaybackQualityRange(order[i][0], order[i][0]);
        return;
      }
    }
  }, 1000);
})();"#;

/// CSS hiding is cosmetic (sites change their markup); navigation checks are
/// the real enforcement.
fn hide_js(selectors: &[String]) -> String {
    if selectors.is_empty() {
        return String::new();
    }
    let rule = format!("{} {{ display: none !important; }}", selectors.join(", "));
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
