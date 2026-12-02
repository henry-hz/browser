//! Built-in pages served from `safe://` (start, blocked, time's up).

use crate::state;
use cef::*;
use policy::{DefaultPolicy, INTERNAL_SCHEME, STUDIO_HOST, YoutubePolicy};
use std::sync::{Arc, Mutex};
use url::Url;

pub const START_URL: &str = "safe://start/";
pub const TIMEUP_URL: &str = "safe://timeup/";

pub fn blocked_url(target: &str, reason: &str) -> String {
    let target: String = target.chars().take(500).collect();
    let mut u = Url::parse("safe://blocked/").expect("static URL");
    u.query_pairs_mut()
        .append_pair("url", &target)
        .append_pair("reason", reason);
    u.into()
}

/// Called once the request context exists (browser process, UI thread).
pub fn register() {
    let mut factory = PageFactory::new();
    register_scheme_handler_factory(
        Some(&CefString::from(INTERNAL_SCHEME)),
        None,
        Some(&mut factory),
    );
}

wrap_scheme_handler_factory! {
    struct PageFactory;

    impl SchemeHandlerFactory {
        fn create(
            &self,
            _browser: Option<&mut Browser>,
            _frame: Option<&mut Frame>,
            _scheme_name: Option<&CefString>,
            request: Option<&mut Request>,
        ) -> Option<ResourceHandler> {
            let url = request.map(|r| CefString::from(&r.url()).to_string()).unwrap_or_default();
            let body = render(&url).into_bytes();
            Some(HtmlHandler::new(Arc::new(body), Arc::new(Mutex::new(0))))
        }
    }
}

wrap_resource_handler! {
    struct HtmlHandler {
        body: Arc<Vec<u8>>,
        offset: Arc<Mutex<usize>>,
    }

    impl ResourceHandler {
        fn open(
            &self,
            _request: Option<&mut Request>,
            handle_request: Option<&mut i32>,
            _callback: Option<&mut Callback>,
        ) -> i32 {
            if let Some(h) = handle_request {
                *h = 1;
            }
            1
        }

        fn response_headers(
            &self,
            response: Option<&mut Response>,
            response_length: Option<&mut i64>,
            _redirect_url: Option<&mut CefString>,
        ) {
            if let Some(r) = response {
                r.set_status(200);
                r.set_status_text(Some(&CefString::from("OK")));
                r.set_mime_type(Some(&CefString::from("text/html")));
                r.set_charset(Some(&CefString::from("utf-8")));
            }
            if let Some(len) = response_length {
                *len = self.body.len() as i64;
            }
        }

        #[allow(clippy::not_unsafe_ptr_arg_deref)]
        fn read(
            &self,
            data_out: *mut u8,
            bytes_to_read: i32,
            bytes_read: Option<&mut i32>,
            _callback: Option<&mut ResourceReadCallback>,
        ) -> i32 {
            let Some(bytes_read) = bytes_read else { return 0 };
            *bytes_read = 0;
            let Ok(mut offset) = self.offset.lock() else { return 0 };
            let rest = &self.body[(*offset).min(self.body.len())..];
            let n = rest.len().min(bytes_to_read.max(0) as usize);
            if n == 0 || data_out.is_null() {
                return 0;
            }
            // SAFETY: CEF guarantees `data_out` points to at least `bytes_to_read` bytes.
            unsafe { std::ptr::copy_nonoverlapping(rest.as_ptr(), data_out, n) };
            *offset += n;
            *bytes_read = n as i32;
            1
        }
    }
}

fn esc(s: &str) -> String {
    s.chars()
        .map(|c| match c {
            '&' => "&amp;".into(),
            '<' => "&lt;".into(),
            '>' => "&gt;".into(),
            '"' => "&quot;".into(),
            '\'' => "&#39;".into(),
            c => c.to_string(),
        })
        .collect()
}

fn render(url: &str) -> String {
    let Ok(u) = Url::parse(url) else { return layout("Not found", "<h1>Not found</h1>") };
    let param = |k: &str| u.query_pairs().find(|(n, _)| n == k).map(|(_, v)| v.into_owned());
    match u.host_str().unwrap_or("") {
        "start" => start_page(),
        "blocked" => blocked_page(&param("url").unwrap_or_default(), &param("reason").unwrap_or_default()),
        "timeup" => timeup_page(),
        _ => layout("Not found", "<h1>Not found</h1>"),
    }
}

const CSS: &str = include_str!("pages.css");

/// Friendly names for common sites; anything else gets its main label capitalized.
fn site_name(domain: &str) -> String {
    let known = match domain {
        "khanacademy.org" => "Khan Academy",
        "mail.google.com" | "gmail.com" => "Gmail",
        "brilliant.org" => "Brilliant",
        "grokipedia.com" => "Grokipedia",
        "wikipedia.org" => "Wikipedia",
        _ => "",
    };
    if !known.is_empty() {
        return known.to_string();
    }
    // The name before the suffix: kolel.org → kolel, bhol.co.il → bhol.
    let labels: Vec<&str> = domain.split('.').collect();
    let generic = ["co", "com", "org", "net", "ac", "gov", "edu", "www"];
    let main = labels[..labels.len().saturating_sub(1)].iter().rev().find(|l| !generic.contains(l)).copied().unwrap_or(domain);
    let mut c = main.chars();
    c.next().map(|f| f.to_uppercase().chain(c).collect()).unwrap_or_default()
}

/// Stable hue (cyan…magenta range) per card, so each one glows differently.
fn hue(key: &str) -> u32 {
    170 + key.bytes().fold(7u32, |h, b| h.wrapping_mul(31).wrapping_add(b as u32)) % 150
}

const PLAY_ICON: &str = r##"<svg viewBox="0 0 24 24"><rect x="1" y="4" width="22" height="16" rx="5" fill="#ff2d55"/><path d="M10 8.5v7l6-3.5z" fill="#fff"/></svg>"##;
const STUDIO_ICON: &str = r##"<svg viewBox="0 0 24 24" fill="none" stroke="#6cffb0" stroke-width="2"><circle cx="12" cy="12" r="9"/><path d="M10 8.5v7l6-3.5z" fill="#6cffb0"/></svg>"##;

struct Card {
    href: String,
    name: String,
    detail: String,
    icon: String,
    tag: Option<String>,
    /// Outside its category's hours: shown dimmed, not a link.
    closed: bool,
}

fn site_card(domain: &str) -> Card {
    let name = site_name(domain);
    let initial: String = name.chars().take(1).collect();
    Card {
        href: format!("https://{domain}/"),
        icon: format!(
            "<img src=\"https://{}/favicon.ico\" alt=\"\" onerror=\"this.remove()\"><i>{}</i>",
            esc(domain),
            esc(&initial)
        ),
        detail: domain.to_string(),
        name,
        tag: None,
        closed: false,
    }
}

/// `channel` is the list entry (`@handle` or `UC…`); `label` is what to show.
/// The entries of a channel list to show as cards. A channel can be listed twice,
/// by @handle and by ID (labelled with that handle), so that links of both kinds
/// work without an API key; it gets one card, the handle's.
fn shown_channels<'a>(yt: &'a YoutubePolicy, list: &'a [String]) -> impl Iterator<Item = &'a String> {
    list.iter().filter(move |c| {
        let label = yt.label(c);
        !(c.starts_with("UC") && list.iter().any(|o| o.starts_with('@') && o.eq_ignore_ascii_case(label)))
    })
}

fn channel_card(channel: &str, label: &str, detail: &str, tag: Option<&'static str>) -> Card {
    let path = if channel.starts_with('@') { channel.to_string() } else { format!("channel/{channel}") };
    Card {
        href: format!("https://www.youtube.com/{path}/videos"),
        name: label.to_string(),
        detail: detail.to_string(),
        icon: PLAY_ICON.to_string(),
        tag: tag.map(String::from),
        closed: false,
    }
}

fn grid(cards: &[Card]) -> String {
    let mut html = String::from("<div class=grid>");
    for (i, c) in cards.iter().enumerate() {
        let tag = c.tag.as_deref().map(|t| format!("<span class=tag>{}</span>", esc(t))).unwrap_or_default();
        let (open, close) = if c.closed {
            ("<div class=\"card closed\"".to_string(), "</div>")
        } else {
            (format!("<a class=card href=\"{}\"", esc(&c.href)), "</a>")
        };
        html += &format!(
            "{open} style=\"--h:{};animation-delay:{}ms\">{tag}<span class=icon>{}</span>\
             <span class=meta><b>{}</b><small>{}</small></span><span class=go>➜</span>{close}",
            hue(&c.name),
            i * 60,
            c.icon,
            esc(&c.name),
            esc(&c.detail)
        );
    }
    html + "</div>"
}

/// One card per site name (gmail.com and mail.google.com are both "Gmail").
fn site_cards(domains: &[String]) -> Vec<Card> {
    let mut cards: Vec<Card> = Vec::new();
    for d in domains {
        let card = site_card(d);
        if !cards.iter().any(|c| c.name == card.name) {
            cards.push(card);
        }
    }
    cards
}

fn section(n: usize, title: &str) -> String {
    format!("<h2><span>{n:02}</span>{title}</h2>")
}

/// Ring gauge of today's remaining screen time.
fn energy_ring() -> String {
    let s = state::get();
    let (label, pct, color) = match (s.remaining_secs(), s.policy().limit_on(&state::today())) {
        (Some(secs), Some(limit)) if limit > 0 => {
            let min = secs.div_ceil(60);
            let pct = (secs as f64 / (limit as f64 * 60.0) * 100.0).clamp(0.0, 100.0);
            let color = match min {
                0..10 => "var(--red)",
                10..30 => "var(--amber)",
                _ => "var(--lime)",
            };
            (min.to_string(), pct, color)
        }
        _ => ("∞".to_string(), 100.0, "var(--lime)"),
    };
    format!(
        "<div class=energy style=\"--p:{pct:.1};--c:{color}\" title=\"Screen-time energy left today\">\
         <svg viewBox=\"0 0 120 120\"><circle class=track cx=60 cy=60 r=52 pathLength=100></circle>\
         <circle class=bar cx=60 cy=60 r=52 pathLength=100></circle></svg>\
         <div class=energy-text><b>{label}</b><small>MIN LEFT</small></div></div>"
    )
}

fn start_page() -> String {
    let s = state::get();
    let p = s.policy();
    let mut body = format!(
        "<section class=hero><div><p class=kicker id=greet>Systems online</p>\
         <h1>Choose your destination</h1>\
         <p class=sub>Every place here is cleared for launch.</p></div>{}</section>",
        energy_ring()
    );
    if let Some(e) = &s.policy_error() {
        body += &format!(
            "<div class=error><b>The browser settings could not be loaded</b>, so everything is \
             blocked until a parent fixes them.<br><code>{}</code></div>",
            esc(e)
        );
    }
    let mut n = 0;
    let mut next = |title: &str| {
        n += 1;
        section(n, title)
    };
    if p.manages_channels() {
        let mut cards: Vec<Card> =
            shown_channels(&p.youtube, &p.youtube.managed_channels).map(|c| channel_card(c, p.youtube.label(c), "Your channel", Some("OWNER"))).collect();
        cards.push(Card {
            href: format!("https://{STUDIO_HOST}/"),
            name: "YouTube Studio".into(),
            detail: "Upload, edit, reply to comments".into(),
            icon: STUDIO_ICON.into(),
            tag: None,
            closed: false,
        });
        body += &next("My channel");
        body += &grid(&cards);
    }
    if p.default_policy == DefaultPolicy::Allow {
        body += &next("Websites");
        body += "<p class=sub>Most websites are open. Type an address above.</p>";
    } else if !p.allowed_domains.is_empty() {
        body += &next("Websites");
        body += &grid(&site_cards(&p.allowed_domains));
    }
    let now = policy::now_minute();
    for (name, cat) in &p.categories {
        if cat.sites.is_empty() {
            continue;
        }
        let mut cards = site_cards(&cat.sites);
        if !cat.open_at(now) {
            for c in &mut cards {
                c.closed = true;
                c.tag = Some(format!("OPENS {}", cat.opens()));
            }
        }
        let mut title = name.replace(['-', '_'], " ");
        title[..1].make_ascii_uppercase();
        body += &next(&format!("{} · {}", esc(&title), cat.hours_label()));
        body += &grid(&cards);
    }
    if !p.youtube.allowed_channels.is_empty() {
        let cards: Vec<Card> =
            shown_channels(&p.youtube, &p.youtube.allowed_channels).map(|c| channel_card(c, p.youtube.label(c), "YouTube channel", None)).collect();
        body += &next("YouTube channels");
        body += &grid(&cards);
    }
    layout("Start", &body)
}

const LOCK_BADGE: &str = r##"<svg class=badge viewBox="0 0 120 120" fill="none" stroke="#ff4fd8" stroke-width="4"><path d="M60 6l47 27v54l-47 27-47-27V33z" fill="rgba(255,79,216,.08)"/><rect x="40" y="56" width="40" height="30" rx="6" fill="rgba(255,79,216,.25)"/><path d="M47 56v-8a13 13 0 0 1 26 0v8"/></svg>"##;
const BATTERY_BADGE: &str = r##"<svg class=badge viewBox="0 0 120 120" fill="none" stroke="#ff4d6d" stroke-width="4"><rect x="14" y="38" width="84" height="44" rx="10" fill="rgba(255,77,109,.08)"/><rect x="100" y="52" width="8" height="16" rx="3" fill="#ff4d6d"/><rect x="22" y="46" width="10" height="28" rx="3" fill="#ff4d6d"><animate attributeName="opacity" values="1;.2;1" dur="1.4s" repeatCount="indefinite"/></rect></svg>"##;

fn blocked_page(target: &str, reason: &str) -> String {
    let reason = if reason.is_empty() { "This page is not allowed." } else { reason };
    let body = format!(
        "<section class=alert>{LOCK_BADGE}<p class=kicker>Zone locked</p>\
         <h1>This page is off‑limits</h1><p class=reason>{}</p><code class=target>{}</code>\
         <div class=actions><a class=btn href=\"javascript:history.back()\">◀ Go back</a>\
         <a class=\"btn alt\" href=\"{START_URL}\">⌂ Home base</a></div>\
         <p class=muted>Think it should be allowed? Ask a parent to add it.</p></section>",
        esc(reason),
        esc(target)
    );
    layout("Blocked", &body)
}

fn timeup_page() -> String {
    let s = state::get();
    let mut body = format!(
        "<section class=alert style=\"--c:var(--red)\">{BATTERY_BADGE}<p class=kicker>Energy depleted</p>\
         <h1>Time's up for today</h1>\
         <p class=reason>Your batteries recharge at midnight. See you tomorrow, pilot!</p>"
    );
    if let Ok(u) = s.usage.lock() {
        let mut hosts: Vec<_> = u.per_host.iter().collect();
        hosts.sort_by(|a, b| b.1.cmp(a.1));
        let top = hosts.first().map(|h| *h.1).unwrap_or(1).max(1);
        if !hosts.is_empty() {
            body += "<h2>Today's flight log</h2><ul class=log>";
            for (h, secs) in hosts.into_iter().take(8) {
                body += &format!(
                    "<li><span>{}</span><span class=meter><span style=\"--w:{}%\"></span></span><b>{} min</b></li>",
                    esc(h),
                    secs * 100 / top,
                    secs.div_ceil(60)
                );
            }
            body += "</ul>";
        }
    }
    body += "</section>";
    layout("Time's up", &body)
}

/// Live clock and a greeting that matches the time of day.
const HUD_JS: &str = r#"(function () {
  var c = document.getElementById('clock'), g = document.getElementById('greet');
  function tick() {
    var d = new Date(), h = d.getHours();
    c.textContent = d.toLocaleDateString([], {weekday: 'short'}) + ' · ' +
      String(h).padStart(2, '0') + ':' + String(d.getMinutes()).padStart(2, '0');
    if (g) g.textContent = (h < 5 ? 'Night shift' : h < 12 ? 'Good morning' : h < 18 ? 'Good afternoon' : 'Good evening') + ', pilot';
  }
  tick(); setInterval(tick, 10000);
})();"#;

fn layout(title: &str, body: &str) -> String {
    format!(
        "<!doctype html><html><head><meta charset=\"utf-8\"><title>{}</title>\
         <link rel=\"stylesheet\" href=\"https://fonts.googleapis.com/css2?family=Orbitron:wght@700;900&family=Exo+2:wght@400;600;700&display=swap\">\
         <style>{CSS}</style></head><body><div class=sky></div><div class=floor></div><div class=scan></div>\
         <header class=hud><span class=logo>◈ Safe·Browser</span><span class=clock id=clock></span></header>\
         <main>{}</main><script>{HUD_JS}</script></body></html>",
        esc(title),
        body
    )
}
