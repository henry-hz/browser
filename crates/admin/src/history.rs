//! `log`: the browsing history the browser writes (see `policy::history`), shown
//! in the terminal or written as an HTML page.

use crate::Res;
use crate::usage::find_child_file;
use chrono::{Datelike, Duration, Local, NaiveDate};
use policy::history::{HISTORY_DIR, Visit, day_file, file_day, split_url, visits};
use std::collections::HashMap;
use std::io::IsTerminal;
use std::path::{Path, PathBuf};

pub struct Day {
    /// "Wednesday 2 December 2026"
    pub title: String,
    pub visits: Vec<Visit>,
}

/// Counts for a set of visits.
pub struct Summary {
    pub pages: usize,
    pub blocked: usize,
    pub sites: usize,
    /// Most visited websites, most first.
    pub top: Vec<(String, usize)>,
}

pub fn summary<'a>(visits: impl IntoIterator<Item = &'a Visit>) -> Summary {
    let (mut pages, mut blocked) = (0, 0);
    let mut per_site: HashMap<String, usize> = HashMap::new();
    for v in visits {
        if v.blocked.is_some() {
            blocked += 1;
        } else {
            pages += 1;
            *per_site.entry(split_url(&v.url).0).or_default() += 1;
        }
    }
    let sites = per_site.len();
    let mut top: Vec<(String, usize)> = per_site.into_iter().collect();
    top.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    Summary { pages, blocked, sites, top }
}

/// `log [today|yesterday|week|month|all|N|YYYY-MM-DD] [--html]`
pub fn log(dir: Option<&Path>, args: &[&str]) -> Res<()> {
    let html = args.contains(&"--html");
    let range: Vec<&str> = args.iter().copied().filter(|a| *a != "--html").collect();
    let (label, first, last) = match range.as_slice() {
        [] => range_of("today")?,
        [r] => range_of(r)?,
        _ => return Err("log takes one period: today, yesterday, week, month, all, a number of days or a date".into()),
    };
    let dir = match dir {
        Some(d) => d.to_path_buf(),
        None => find_child_file(HISTORY_DIR)
            .ok_or("no history found yet (the browser writes it in ~/.local/share/safe-browser/history)")?,
    };
    let days = load(&dir, first.as_deref(), &last)?;
    if html {
        print!("{}", crate::report::page(&label, &days));
    } else {
        print_terminal(&dir, &label, &days);
    }
    Ok(())
}

/// A period as (label, first date or none for "all", last date).
fn range_of(r: &str) -> Res<(String, Option<String>, String)> {
    let today = Local::now().date_naive();
    let fmt = |d: NaiveDate| d.format("%Y-%m-%d").to_string();
    let back = |n: i64| fmt(today - Duration::days(n));
    Ok(match r {
        "today" => ("Today".into(), Some(fmt(today)), fmt(today)),
        "yesterday" => ("Yesterday".into(), Some(back(1)), back(1)),
        "week" => ("The last 7 days".into(), Some(back(6)), fmt(today)),
        "month" => ("The last 30 days".into(), Some(back(29)), fmt(today)),
        "all" => ("Everything kept".into(), None, fmt(today)),
        n if n.parse::<i64>().is_ok_and(|n| (1..=3650).contains(&n)) => {
            let n: i64 = n.parse().unwrap_or(1);
            (format!("The last {n} days"), Some(back(n - 1)), fmt(today))
        }
        d => {
            let date = NaiveDate::parse_from_str(d, "%Y-%m-%d").map_err(|_| {
                format!("\"{d}\" is not a period (today, yesterday, week, month, all, a number of days, or YYYY-MM-DD)")
            })?;
            (long_date(date), Some(fmt(date)), fmt(date))
        }
    })
}

fn long_date(d: NaiveDate) -> String {
    format!("{} {} {}", d.format("%A"), d.day(), d.format("%B %Y"))
}

/// Day files between `first` and `last`, oldest first.
fn load(dir: &Path, first: Option<&str>, last: &str) -> Res<Vec<Day>> {
    let entries = std::fs::read_dir(dir).map_err(|e| format!("cannot read {}: {e}", dir.display()))?;
    let mut dates: Vec<String> = entries
        .flatten()
        .filter_map(|e| file_day(&e.file_name().to_string_lossy()).map(str::to_string))
        .filter(|d| first.is_none_or(|f| d.as_str() >= f) && d.as_str() <= last)
        .collect();
    dates.sort();
    let mut days = Vec::new();
    for date in dates {
        let path: PathBuf = dir.join(day_file(&date));
        let text = std::fs::read_to_string(&path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
        let title = NaiveDate::parse_from_str(&date, "%Y-%m-%d").map(long_date).unwrap_or(date);
        days.push(Day { title, visits: visits(&text) });
    }
    Ok(days)
}

// ---- terminal -------------------------------------------------------------------

struct Paint(bool);

impl Paint {
    fn on(&self, code: &str, s: &str) -> String {
        if self.0 { format!("\x1b[{code}m{s}\x1b[0m") } else { s.to_string() }
    }
}

const URL_WIDTH: usize = 96;

fn short(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        return s.to_string();
    }
    let mut out: String = s.chars().take(max - 1).collect();
    out.push('…');
    out
}

fn print_terminal(dir: &Path, label: &str, days: &[Day]) {
    let p = Paint(std::io::stdout().is_terminal() && std::env::var_os("NO_COLOR").is_none());
    println!("{} {}", p.on("2", "History "), dir.display());
    if days.iter().all(|d| d.visits.is_empty()) {
        println!("\nNothing was browsed: {}.", label.to_lowercase());
        return;
    }
    for day in days.iter().filter(|d| !d.visits.is_empty()) {
        let s = summary(&day.visits);
        let rule = "━".repeat(60usize.saturating_sub(day.title.chars().count()));
        println!("\n{} {}", p.on("1;36", &format!("━━━ {}", day.title)), p.on("36", &rule));
        let mut facts = vec![format!("{} pages", s.pages)];
        if s.blocked > 0 {
            facts.push(p.on("31", &format!("{} blocked", s.blocked)));
        }
        facts.extend(s.top.iter().take(5).map(|(site, n)| format!("{site} {n}")));
        println!("    {}\n", facts.join(&p.on("2", " · ")));
        for v in &day.visits {
            let (host, rest) = split_url(&v.url);
            let address = short(&format!("{host}{rest}"), URL_WIDTH);
            let time = p.on("2", v.time.get(..5).unwrap_or(&v.time));
            match (&v.blocked, &v.title) {
                (Some(reason), _) => {
                    println!("  {time}  {}  {}", p.on("1;31", "✗"), p.on("31", &address));
                    println!("{:12}{}", "", p.on("33", reason));
                }
                (None, Some(title)) => {
                    println!("  {time}  {}  {}", p.on("32", "✓"), p.on("1", &short(title, URL_WIDTH)));
                    println!("{:12}{}", "", p.on("2", &address));
                }
                (None, None) => println!("  {time}  {}  {address}", p.on("32", "✓")),
            }
        }
    }
    let all = summary(days.iter().flat_map(|d| &d.visits));
    if days.len() > 1 {
        println!(
            "\n{}: {} pages on {} websites, {} blocked.",
            label,
            all.pages,
            all.sites,
            all.blocked
        );
    }
}
