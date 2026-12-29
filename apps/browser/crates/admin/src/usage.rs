//! `status`: today's screen time and what is allowed.

use crate::{Res, today};
use policy::{DefaultPolicy, Policy, Usage};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// `rel` inside the child's data folder: the most recently written one under
/// /home (/Users on macOS), or the current user's (useful when testing without sudo).
pub fn find_child_file(rel: &str) -> Option<PathBuf> {
    let rel = Path::new(".local/share/safe-browser").join(rel);
    let mut candidates: Vec<PathBuf> = std::fs::read_dir(if cfg!(target_os = "macos") { "/Users" } else { "/home" })
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path().join(&rel))
        .collect();
    if let Some(home) = std::env::var_os("HOME") {
        candidates.push(PathBuf::from(home).join(&rel));
    }
    candidates
        .into_iter()
        .filter_map(|p| {
            let modified = std::fs::metadata(&p).and_then(|m| m.modified()).ok()?;
            Some((modified, p))
        })
        .max_by_key(|(m, _): &(SystemTime, PathBuf)| *m)
        .map(|(_, p)| p)
}

fn minutes(secs: u64) -> String {
    let m = secs.div_ceil(60);
    if m >= 60 { format!("{}h {:02}m", m / 60, m % 60) } else { format!("{m} min") }
}

pub fn status(policy_path: &Path, usage_path: Option<&Path>) -> Res<()> {
    let policy = Policy::load(policy_path).map_err(|e| e.to_string())?;
    let today = today();
    println!("Settings   {}", policy_path.display());

    let usage_path = usage_path.map(Path::to_path_buf).or_else(|| find_child_file("usage.json"));
    let usage: Usage = match &usage_path {
        Some(p) => {
            let text = std::fs::read_to_string(p).map_err(|e| format!("cannot read {}: {e}", p.display()))?;
            serde_json::from_str(&text).map_err(|e| format!("{} is not valid: {e}", p.display()))?
        }
        None => Usage::default(),
    };
    let used = if usage.date == today { usage.seconds } else { 0 };
    match &usage_path {
        Some(p) => println!("Usage      {}", p.display()),
        None => println!("Usage      (no usage file found; the browser has not been used yet)"),
    }

    let extra = policy.extra_minutes.get(&today).copied().unwrap_or(0);
    match policy.limit_on(&today) {
        Some(limit) => {
            let left = (u64::from(limit) * 60).saturating_sub(used);
            let extra = match extra {
                0 => String::new(),
                e if e > 0 => format!(" (+{e} extra today)"),
                e => format!(" ({e} today)"),
            };
            println!("Today      {today}: {} used of {limit} min{extra}, {} left", minutes(used), minutes(left));
        }
        None => println!("Today      {today}: {} used, no daily limit", minutes(used)),
    }

    if usage.date == today && !usage.per_host.is_empty() {
        let mut sites: Vec<(&String, &u64)> = usage.per_host.iter().collect();
        sites.sort_by(|a, b| b.1.cmp(a.1));
        let top: Vec<String> = sites.iter().take(8).map(|(h, s)| format!("{h} {}", minutes(**s))).collect();
        println!("Top sites  {}", top.join(", "));
    }

    let mode = match policy.default_policy {
        DefaultPolicy::Deny => "only the sites below",
        DefaultPolicy::Allow => "everything except blocked sites",
    };
    println!("Allowed    {mode}");
    let show = |label: &str, list: &[String]| {
        if !list.is_empty() {
            println!("{label:<10} {}", list.join(", "));
        }
    };
    show("Websites", &policy.allowed_domains);
    let now = policy::now_minute();
    for (name, cat) in &policy.categories {
        let state = if cat.open_at(now) { "open now" } else { "closed now" };
        println!("{:<10} {} ({state}): {}", name, cat.hours_label(), cat.sites.join(", "));
    }
    show("Blocked", &policy.blocked_domains);
    let yt = &policy.youtube;
    let named = |list: &[String]| -> Vec<String> {
        list.iter()
            .map(|c| match yt.label(c) {
                l if l != c => format!("{l} ({c})"),
                _ => c.clone(),
            })
            .collect()
    };
    show("Channels", &named(&yt.allowed_channels));
    show("Own chan.", &named(&yt.managed_channels));
    let key = crate::channels::api_key(policy_path, yt.api_key.as_deref()).is_some();
    let by_handle = yt.allowed_channels.iter().chain(&yt.managed_channels).any(|c| c.starts_with('@'));
    let files: Vec<String> = policy.engine.set.sites.iter().map(|s| format!("{} ({})", s.name, s.origin)).collect();
    println!("Site files {}", files.join(", "));
    println!(
        "YouTube    {}",
        match (key, by_handle) {
            (true, false) => "API key set; channels are checked by ID",
            (true, true) => "API key set; some channels are still @handles (switch them: channel ids)",
            (false, _) => "no API key; channels are checked by @handle only (add one: apikey KEY)",
        }
    );
    Ok(())
}
