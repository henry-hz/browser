//! Built-in pages served from `safe://` (start, blocked, time's up).

use crate::state;
use cef::*;
use policy::{DefaultPolicy, INTERNAL_SCHEME};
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

fn time_left_html() -> String {
    match state::get().remaining_secs() {
        None => String::new(),
        Some(s) => format!("<p class=muted>Time left today: <b>{} min</b></p>", s.div_ceil(60)),
    }
}

fn start_page() -> String {
    let s = state::get();
    let mut body = String::from("<h1>Where to today?</h1>");
    body += &time_left_html();
    if let Some(e) = &s.policy_error {
        body += &format!(
            "<div class=error><b>The browser settings could not be loaded</b>, so everything is \
             blocked until a parent fixes them.<br><code>{}</code></div>",
            esc(e)
        );
    }
    let p = &s.policy;
    if p.default_policy == DefaultPolicy::Allow {
        body += "<h2>Websites</h2><p>Most websites are open. Type an address above.</p>";
    } else if !p.allowed_domains.is_empty() {
        body += "<h2>Websites</h2><div class=grid>";
        for d in &p.allowed_domains {
            body += &format!("<a class=card href=\"https://{0}/\">{0}</a>", esc(d));
        }
        body += "</div>";
    }
    if p.youtube_restricted() {
        body += "<h2>YouTube channels</h2><div class=grid>";
        for c in &p.youtube.allowed_channels {
            let path = if c.starts_with('@') { c.clone() } else { format!("channel/{c}") };
            body += &format!(
                "<a class=card href=\"https://www.youtube.com/{}/videos\">{}</a>",
                esc(&path),
                esc(c)
            );
        }
        body += "</div>";
    }
    layout("Start", &body)
}

fn blocked_page(target: &str, reason: &str) -> String {
    let reason = if reason.is_empty() { "This page is not allowed." } else { reason };
    let body = format!(
        "<h1>This page is blocked</h1><p class=reason>{}</p><p class=muted><code>{}</code></p>\
         <p><a class=btn href=\"javascript:history.back()\">Go back</a> \
         <a class=btn href=\"{START_URL}\">Start page</a></p>\
         <p class=muted>If you think this page should be allowed, ask a parent.</p>",
        esc(reason),
        esc(target)
    );
    layout("Blocked", &body)
}

fn timeup_page() -> String {
    let s = state::get();
    let mut body = String::from("<h1>Time's up for today</h1><p>Come back tomorrow!</p>");
    if let Ok(u) = s.usage.lock() {
        let mut hosts: Vec<_> = u.per_host.iter().collect();
        hosts.sort_by(|a, b| b.1.cmp(a.1));
        if !hosts.is_empty() {
            body += "<h2>Today</h2><ul>";
            for (h, secs) in hosts.into_iter().take(8) {
                body += &format!("<li>{} — {} min</li>", esc(h), secs.div_ceil(60));
            }
            body += "</ul>";
        }
    }
    layout("Time's up", &body)
}

fn layout(title: &str, body: &str) -> String {
    format!(
        r#"<!doctype html><html><head><meta charset="utf-8"><title>{}</title>
<style>
:root {{ --bg:#f7f7f5; --fg:#1d1d1f; --muted:#6b6b70; --card:#fff; --line:#e3e3e0; --accent:#2f6fde; --err:#b3261e; }}
@media (prefers-color-scheme: dark) {{ :root {{ --bg:#18181a; --fg:#ececec; --muted:#9a9aa0; --card:#232326; --line:#333338; --accent:#7aa7ff; --err:#ff8a80; }} }}
body {{ margin:0; padding:48px 24px; background:var(--bg); color:var(--fg); font:16px/1.5 system-ui,sans-serif; }}
main {{ max-width:760px; margin:0 auto; }}
h1 {{ font-size:28px; margin:0 0 8px; }} h2 {{ font-size:18px; margin:32px 0 12px; }}
.muted {{ color:var(--muted); }} .reason {{ font-size:18px; }}
code {{ word-break:break-all; font-size:13px; }}
.grid {{ display:grid; grid-template-columns:repeat(auto-fill,minmax(200px,1fr)); gap:12px; }}
.card {{ display:block; padding:16px; background:var(--card); border:1px solid var(--line); border-radius:10px; color:var(--fg); text-decoration:none; font-weight:600; }}
.card:hover {{ border-color:var(--accent); }}
.btn {{ display:inline-block; padding:8px 16px; border-radius:8px; background:var(--accent); color:#fff; text-decoration:none; margin-right:8px; }}
.error {{ border:1px solid var(--err); color:var(--err); padding:12px 16px; border-radius:8px; margin:16px 0; }}
</style></head><body><main>{}</main></body></html>"#,
        esc(title),
        body
    )
}
