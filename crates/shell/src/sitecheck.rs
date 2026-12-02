//! `make site-check` (debug builds only): checks the site files in config/sites.
//!
//! First every test case against the file's rules, then the live cases in this
//! browser, one after another in its tab: is the page allowed or blocked, and do
//! the page parts in `finds` still exist? When they don't, the site has changed
//! its pages and the file needs updating. Prints a report, then exits with
//! status 1 if anything failed.
//!
//! Only in debug builds: it replaces the policy with each site's test policy.

use crate::state::{self, Active};
use crate::tasks;
use policy::sites::{CaseDef, SiteSet, check};
use std::io::Write;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const ENV: &str = "SAFE_BROWSER_SITE_CHECK";
const PROBE: &str = "SAFE_SITE_CHECK ";
const PAGE_TIMEOUT: Duration = Duration::from_secs(40);
const PROBE_TIMEOUT: Duration = Duration::from_secs(25);

pub fn active() -> bool {
    std::env::var_os(ENV).is_some()
}

enum Event {
    Loaded(String),
    Probe(Vec<bool>),
}

static EVENTS: Mutex<Vec<Event>> = Mutex::new(Vec::new());
static STARTED: AtomicBool = AtomicBool::new(false);

fn push(e: Event) {
    EVENTS.lock().unwrap_or_else(|p| p.into_inner()).push(e);
}

fn take() -> Vec<Event> {
    std::mem::take(&mut *EVENTS.lock().unwrap_or_else(|p| p.into_inner()))
}

/// The first tab exists: start checking.
pub fn browser_created(browser_id: i32) {
    if !active() || STARTED.swap(true, Ordering::SeqCst) {
        return;
    }
    std::thread::spawn(move || {
        let ok = run(browser_id);
        let _ = std::io::stdout().flush();
        std::process::exit(if ok { 0 } else { 1 });
    });
}

/// A main frame finished loading.
pub fn load_end(url: &str) {
    if active() {
        push(Event::Loaded(url.to_string()));
    }
}

/// A console message; `true` if it was the probe's answer.
pub fn console(message: &str) -> bool {
    let Some(json) = message.strip_prefix(PROBE).filter(|_| active()) else { return false };
    push(Event::Probe(serde_json::from_str(json).unwrap_or_default()));
    true
}

fn run(browser_id: i32) -> bool {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../config/sites");
    println!("Checking the site files in {}", dir.display());
    let set = match SiteSet::load(Some(&dir)) {
        Ok(s) => Arc::new(s),
        Err(e) => {
            println!("  ✗ {e}");
            return false;
        }
    };
    let (mut passed, mut failed) = (0, 0);
    let mut count = |ok: bool| if ok { passed += 1 } else { failed += 1 };
    for site in set.sites.iter().filter(|s| s.tests.is_some()) {
        println!("\n{} ({})", site.name, site.origin);
        let outcomes = match check::offline(&set, &site.name) {
            Ok(o) => o,
            Err(e) => {
                println!("  ✗ {e}");
                count(false);
                continue;
            }
        };
        println!("  Rules:");
        for o in &outcomes {
            let got = check::verdict_word(&o.got);
            if o.ok {
                println!("    ✓ {got:<5}  {}", o.case.url);
            } else {
                println!("    ✗ {}  expected {}, got {got} ({:?})", o.case.url, o.case.expect, o.got);
            }
            count(o.ok);
        }
        let policy = match check::test_policy(&set, &site.name) {
            Ok(p) => p,
            Err(e) => {
                println!("  ✗ {e}");
                count(false);
                continue;
            }
        };
        *state::get().active.write().unwrap_or_else(|p| p.into_inner()) =
            Active { policy: Arc::new(policy), error: None, stamp: None };
        println!("  In the browser:");
        for case in outcomes.iter().map(|o| &o.case).filter(|c| c.live.is_some() || !c.finds.is_empty()) {
            count(live_case(browser_id, case));
        }
    }
    println!("\n{passed} passed, {failed} failed.");
    failed == 0
}

/// Open `case.url` and compare what happens with what the case expects.
fn live_case(browser_id: i32, case: &CaseDef) -> bool {
    let expected = case.live.as_deref().unwrap_or(&case.expect);
    take();
    tasks::load(browser_id, None, case.url.clone());
    let start = Instant::now();
    let (outcome, reason) = loop {
        std::thread::sleep(Duration::from_millis(200));
        let done = take().into_iter().find_map(|e| match e {
            Event::Loaded(u) if u.starts_with("safe://blocked") => {
                let reason = url::Url::parse(&u)
                    .ok()
                    .and_then(|u| u.query_pairs().find(|(k, _)| k == "reason").map(|(_, v)| v.into_owned()));
                Some(("deny", reason))
            }
            Event::Loaded(u) if u.starts_with("http") => Some(("allow", None)),
            _ => None,
        });
        if let Some(d) = done {
            break d;
        }
        if start.elapsed() > PAGE_TIMEOUT {
            println!("    ✗ {}  the page did not finish loading", case.url);
            return false;
        }
    };
    let why = reason.map(|r| format!(" ({r})")).unwrap_or_default();
    if outcome != expected {
        println!("    ✗ {}  expected {expected}, got {outcome}{why}", case.url);
        return false;
    }
    if outcome == "deny" || case.finds.is_empty() {
        println!("    ✓ {outcome:<5}  {}{why}", case.url);
        return true;
    }
    tasks::run_js(browser_id, probe_js(&case.finds));
    let start = Instant::now();
    let found = loop {
        std::thread::sleep(Duration::from_millis(200));
        if let Some(found) = take().into_iter().find_map(|e| match e {
            Event::Probe(f) => Some(f),
            _ => None,
        }) {
            break found;
        }
        if start.elapsed() > PROBE_TIMEOUT {
            println!("    ✗ {}  the page did not answer the check", case.url);
            return false;
        }
    };
    let missing: Vec<&str> =
        case.finds.iter().zip(found.iter().chain(std::iter::repeat(&false))).filter(|(_, f)| !**f).map(|(s, _)| s.as_str()).collect();
    if missing.is_empty() {
        println!("    ✓ {outcome:<5}  {}  (found {})", case.url, case.finds.join(", "));
        true
    } else {
        println!("    ✗ {}  not found on the page: {} — the site may have changed", case.url, missing.join(", "));
        false
    }
}

/// Waits up to 15 s (scrolling, for parts that load late) until every selector
/// matches, then reports which ones did.
fn probe_js(selectors: &[String]) -> String {
    let list = serde_json::to_string(selectors).unwrap_or_else(|_| "[]".into());
    format!(
        "(function () {{ var sels = {list}, t0 = Date.now();
          function has(s) {{ try {{ return !!document.querySelector(s); }} catch (e) {{ return false; }} }}
          (function tick() {{
            var r = sels.map(has);
            if (r.every(Boolean) || Date.now() - t0 > 15000) {{ console.log({probe} + JSON.stringify(r)); return; }}
            window.scrollBy(0, 400); setTimeout(tick, 500);
          }})(); }})();",
        probe = serde_json::Value::String(PROBE.into())
    )
}
