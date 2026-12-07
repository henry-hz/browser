//! `log --html`: the browsing history as one self-contained web page (no external
//! files), newest first, with a search box and an "only blocked" filter.

use crate::history::{Day, summary};
use policy::history::split_url;
use std::fmt::Write;

fn esc(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            c => out.push(c),
        }
    }
    out
}

fn plural(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

pub fn page(label: &str, days: &[Day]) -> String {
    let days: Vec<&Day> = days.iter().rev().filter(|d| !d.visits.is_empty()).collect();
    let all = summary(days.iter().flat_map(|d| &d.visits));
    let made = chrono::Local::now().format("%-d %B %Y, %H:%M");
    let mut h = String::new();
    let _ = write!(
        h,
        "<!doctype html>\n<html lang=\"en\"><head><meta charset=\"utf-8\">\
         <meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\
         <title>Browsing history</title><style>{CSS}</style></head><body><main>\
         <header><p class=\"eyebrow\">Safe Browser</p><h1>Browsing history</h1>\
         <p class=\"sub\">{} · made {made}</p></header>",
        esc(label)
    );

    let _ = write!(
        h,
        "<section class=\"stats\">\
         <div><b>{}</b><span>pages opened</span></div>\
         <div class=\"{}\"><b>{}</b><span>blocked</span></div>\
         <div><b>{}</b><span>websites</span></div>\
         <div><b>{}</b><span>days</span></div></section>",
        all.pages,
        if all.blocked > 0 { "warn" } else { "" },
        all.blocked,
        all.sites,
        days.len()
    );

    if days.is_empty() {
        h.push_str("<p class=\"empty\">Nothing was browsed in this period.</p>");
    } else {
        top_sites(&mut h, &all.top);
        h.push_str(
            "<div class=\"tools\"><input id=\"q\" type=\"search\" placeholder=\"Search titles and addresses\" \
             aria-label=\"Search\"><div class=\"seg\" role=\"group\" aria-label=\"Show\">\
             <button data-f=\"all\" aria-pressed=\"true\">All</button>\
             <button data-f=\"ok\" aria-pressed=\"false\">Opened</button>\
             <button data-f=\"blocked\" aria-pressed=\"false\">Blocked</button></div></div>",
        );
        for day in &days {
            day_section(&mut h, day);
        }
        h.push_str("<p class=\"empty\" id=\"none\" hidden>No pages match.</p>");
    }
    h.push_str(
        "<footer>Every page opened in Safe Browser, and every page it stopped. \
         Ads and other content inside pages are not listed. Days older than 90 are deleted.</footer>\
         </main>",
    );
    if !days.is_empty() {
        let _ = write!(h, "<script>{JS}</script>");
    }
    h.push_str("</body></html>\n");
    h
}

fn top_sites(h: &mut String, top: &[(String, usize)]) {
    let Some(max) = top.first().map(|t| t.1.max(1)) else { return };
    h.push_str("<section class=\"top\"><h2>Most visited</h2><ol>");
    for (site, n) in top.iter().take(8) {
        let _ = write!(
            h,
            "<li><span class=\"site\">{}</span><span class=\"bar\"><i style=\"width:{}%\"></i></span>\
             <span class=\"n\">{n}</span></li>",
            esc(site),
            (n * 100 / max).max(2)
        );
    }
    h.push_str("</ol></section>");
}

fn day_section(h: &mut String, day: &Day) {
    let s = summary(&day.visits);
    let mut facts = plural(s.pages, "page", "pages");
    if s.blocked > 0 {
        let _ = write!(facts, " · {} blocked", s.blocked);
    }
    let _ = write!(
        h,
        "<section class=\"day\"><h2><span>{}</span><small>{}</small></h2><ol>",
        esc(&day.title),
        esc(&facts)
    );
    for v in day.visits.iter().rev() {
        let (host, rest) = split_url(&v.url);
        let link = v.url.starts_with("https://") || v.url.starts_with("http://");
        let address = format!("<span class=\"host\">{}</span>{}", esc(&host), esc(&rest));
        let main = match (&v.title, &v.blocked) {
            (Some(t), None) => esc(t),
            _ => address.clone(),
        };
        let main = if link {
            format!("<a href=\"{}\" target=\"_blank\" rel=\"noreferrer noopener\">{main}</a>", esc(&v.url))
        } else {
            main
        };
        let (class, mark) = if v.blocked.is_some() { ("blocked", "✕") } else { ("ok", "✓") };
        let search = format!("{} {} {}", v.title.as_deref().unwrap_or(""), v.url, v.blocked.as_deref().unwrap_or(""))
            .to_lowercase();
        let _ = write!(
            h,
            "<li class=\"{class}\" data-s=\"{}\"><time>{}</time><span class=\"mark\" aria-label=\"{class}\">{mark}</span>\
             <div class=\"body\"><div class=\"main\">{main}</div>",
            esc(&search),
            esc(v.time.get(..5).unwrap_or(&v.time))
        );
        if v.title.is_some() && v.blocked.is_none() {
            let _ = write!(h, "<div class=\"addr\">{address}</div>");
        }
        if let Some(reason) = &v.blocked {
            let _ = write!(h, "<div class=\"reason\">{}</div>", esc(reason));
        }
        h.push_str("</div></li>");
    }
    h.push_str("</ol></section>");
}

const JS: &str = r#"(function () {
  var q = document.getElementById('q'), f = 'all';
  var buttons = document.querySelectorAll('.seg button');
  function apply() {
    var text = q.value.trim().toLowerCase(), any = false;
    document.querySelectorAll('.day').forEach(function (day) {
      var shown = 0;
      day.querySelectorAll('li').forEach(function (li) {
        var ok = (f === 'all' || li.classList.contains(f)) && li.dataset.s.indexOf(text) !== -1;
        li.hidden = !ok; if (ok) shown++;
      });
      day.hidden = shown === 0; if (shown) any = true;
    });
    document.getElementById('none').hidden = any;
  }
  buttons.forEach(function (b) {
    b.addEventListener('click', function () {
      f = b.dataset.f;
      buttons.forEach(function (o) { o.setAttribute('aria-pressed', String(o === b)); });
      apply();
    });
  });
  q.addEventListener('input', apply);
})();"#;

const CSS: &str = r#"
:root {
  --bg: #f6f7fb; --surface: #ffffff; --text: #171a24; --muted: #687089; --line: #e4e7f0;
  --accent: #4f5bd5; --accent-soft: #e9ebfb; --ok: #1f9d68; --bad: #d4384a; --bad-soft: #fdecee;
  color-scheme: light;
}
@media (prefers-color-scheme: dark) {
  :root {
    --bg: #0f1117; --surface: #171a23; --text: #e8eaf2; --muted: #8e95ab; --line: #262a37;
    --accent: #8b95ff; --accent-soft: #23274a; --ok: #3fcf8e; --bad: #ff6b7a; --bad-soft: #3a1c22;
    color-scheme: dark;
  }
}
* { box-sizing: border-box; }
body { margin: 0; background: var(--bg); color: var(--text);
  font: 15px/1.5 system-ui, -apple-system, "Segoe UI", Roboto, sans-serif; }
main { max-width: 860px; margin: 0 auto; padding: 40px 16px 64px; }
header h1 { margin: 2px 0 4px; font-size: 30px; letter-spacing: -0.02em; }
.eyebrow { margin: 0; color: var(--accent); font-weight: 600; font-size: 13px;
  text-transform: uppercase; letter-spacing: 0.08em; }
.sub { margin: 0; color: var(--muted); }
.stats { display: grid; grid-template-columns: repeat(4, 1fr); gap: 12px; margin: 28px 0; }
.stats div { background: var(--surface); border: 1px solid var(--line); border-radius: 14px; padding: 14px 16px; }
.stats b { display: block; font-size: 26px; font-variant-numeric: tabular-nums; }
.stats span { color: var(--muted); font-size: 13px; }
.stats .warn b { color: var(--bad); }
h2 { font-size: 15px; margin: 0 0 12px; }
.top { background: var(--surface); border: 1px solid var(--line); border-radius: 14px; padding: 18px 20px; }
.top ol { list-style: none; margin: 0; padding: 0; display: grid; gap: 8px; }
.top li { display: grid; grid-template-columns: minmax(0, 200px) 1fr 40px; gap: 12px; align-items: center; }
.site { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
.bar { height: 8px; background: var(--accent-soft); border-radius: 4px; overflow: hidden; }
.bar i { display: block; height: 100%; background: var(--accent); border-radius: 4px; }
.n { text-align: right; color: var(--muted); font-variant-numeric: tabular-nums; }
.tools { position: sticky; top: 0; z-index: 2; display: flex; gap: 10px; flex-wrap: wrap;
  padding: 16px 0 12px; margin-top: 16px; background: var(--bg); }
#q { flex: 1 1 220px; min-width: 0; font: inherit; color: inherit; background: var(--surface);
  border: 1px solid var(--line); border-radius: 10px; padding: 9px 12px; }
#q:focus, .seg button:focus-visible { outline: 2px solid var(--accent); outline-offset: 1px; }
.seg { display: flex; background: var(--surface); border: 1px solid var(--line); border-radius: 10px; padding: 3px; }
.seg button { font: inherit; font-size: 14px; color: var(--muted); background: none; border: 0;
  border-radius: 7px; padding: 6px 12px; cursor: pointer; }
.seg button[aria-pressed="true"] { background: var(--accent-soft); color: var(--accent); font-weight: 600; }
.day { margin-top: 18px; }
.day h2 { display: flex; justify-content: space-between; align-items: baseline; gap: 12px; padding: 0 4px; }
.day h2 small { color: var(--muted); font-weight: 400; font-size: 13px; }
.day ol { list-style: none; margin: 0; padding: 0; background: var(--surface);
  border: 1px solid var(--line); border-radius: 14px; overflow: hidden; }
.day li { display: grid; grid-template-columns: 48px 22px minmax(0, 1fr); gap: 8px;
  padding: 10px 16px; border-top: 1px solid var(--line); }
.day li:first-child { border-top: 0; }
.day li[hidden], .day[hidden] { display: none; }
time { color: var(--muted); font-variant-numeric: tabular-nums; font-size: 14px; padding-top: 1px; }
.mark { font-weight: 700; color: var(--ok); text-align: center; }
.blocked { background: var(--bad-soft); }
.blocked .mark, .blocked .main, .blocked .main a { color: var(--bad); }
.main { font-weight: 500; overflow-wrap: anywhere; }
.main a { color: inherit; text-decoration: none; }
.main a:hover { text-decoration: underline; }
.addr { color: var(--muted); font-size: 13px; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
.host { font-weight: 600; }
.addr .host { font-weight: 500; color: var(--text); opacity: 0.8; }
.reason { font-size: 13px; color: var(--text); opacity: 0.8; }
.empty { color: var(--muted); text-align: center; padding: 32px 0; }
footer { margin-top: 32px; color: var(--muted); font-size: 13px; text-align: center; }
@media (max-width: 600px) {
  .stats { grid-template-columns: repeat(2, 1fr); }
  .top li { grid-template-columns: minmax(0, 120px) 1fr 32px; }
  header h1 { font-size: 24px; }
}
"#;
