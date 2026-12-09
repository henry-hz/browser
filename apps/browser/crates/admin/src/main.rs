//! `safe-browser-admin`: change Safe Browser's sites and screen time from a shell,
//! typically over SSH with `sudo`. Every change is checked with the browser's own
//! validation before it is written, and the file is replaced atomically; the
//! running browser picks it up within 15 seconds.

mod channels;
mod history;
mod report;
mod usage;

use policy::{Policy, normalize_domain};
use serde_json::{Map, Value};
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

const DEFAULT_POLICY: &str = "/etc/safe-browser/policy.json";

const HELP: &str = "\
safe-browser-admin — change Safe Browser's settings (run with sudo)

USAGE: safe-browser-admin [--policy FILE] [--usage FILE] [--history DIR] COMMAND

  status                     time used and left today, top sites, what is allowed
  show                       print the settings file
  log [PERIOD] [--html]      every page opened or blocked; PERIOD is today (default),
                             yesterday, week, month, all, a number of days or YYYY-MM-DD;
                             --html prints a web page instead (save it with > file.html)
  addtime MINUTES            extra time for today only (negative takes time away)
  limit MINUTES | off        daily screen-time limit
  allow SITE...              allow websites all day (example.org or a full URL)
  allow SITE... --category NAME
                             allow them only during that category's hours
  hours NAME HH:MM-HH:MM     set a category's hours (creates it if new),
                             e.g. hours entertainment 14:00-22:00
  block SITE...              block websites (only matters with \"default_policy\": \"allow\")
  remove SITE...             take websites off every list
  channel add CHANNEL...     allow YouTube channels (@handle, UC… ID or channel URL)
  channel manage CHANNEL...  the child's own channels (sign-in, Studio, comments)
  channel remove CHANNEL...  take channels off both lists
  channel ids                switch @handle entries to channel IDs (needs an API key)
  apikey KEY | off           set the YouTube Data API key (tested before saving)
  edit                       open the file in $EDITOR; it is checked before saving

  --policy FILE   settings file (default /etc/safe-browser/policy.json)
  --usage FILE    the child's usage.json (default: newest in /home/*/.local/share/safe-browser)
  --history DIR   the child's history folder (default: same place, history/)
";

pub(crate) const SAVED: &str = "Saved. The browser applies it within 15 seconds.";

pub(crate) type Res<T> = Result<T, String>;

fn main() -> ExitCode {
    match run(std::env::args().skip(1).collect()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::FAILURE
        }
    }
}

fn run(args: Vec<String>) -> Res<()> {
    let mut policy_path = PathBuf::from(DEFAULT_POLICY);
    let mut usage_path = None;
    let mut history_dir = None;
    let mut category = None;
    let mut rest = Vec::new();
    let mut it = args.into_iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--policy" => policy_path = it.next().ok_or("--policy needs a file")?.into(),
            "--usage" => usage_path = Some(PathBuf::from(it.next().ok_or("--usage needs a file")?)),
            "--history" => history_dir = Some(PathBuf::from(it.next().ok_or("--history needs a folder")?)),
            "--category" => category = Some(it.next().ok_or("--category needs a name")?),
            "-h" | "--help" | "help" => {
                print!("{HELP}");
                return Ok(());
            }
            _ => rest.push(a),
        }
    }
    let Some((cmd, items)) = rest.split_first() else {
        print!("{HELP}");
        return Err("no command given".into());
    };
    let items: Vec<&str> = items.iter().map(String::as_str).collect();
    let file = &policy_path;
    match (cmd.as_str(), items.as_slice()) {
        ("status", []) => usage::status(file, usage_path.as_deref()),
        ("show", []) => {
            print!("{}", read(file)?);
            Ok(())
        }
        ("log", args) => history::log(history_dir.as_deref(), args),
        ("addtime", [m]) => add_time(file, m),
        ("limit", [m]) => limit(file, m),
        ("allow", sites @ [_, ..]) => change(file, |doc, out| allow(doc, sites, category.as_deref(), out)),
        ("hours", [name, hours]) => change(file, |doc, out| set_hours(doc, name, hours, out)),
        ("block", sites @ [_, ..]) => change(file, |doc, out| block(doc, sites, out)),
        ("remove", sites @ [_, ..]) => change(file, |doc, out| remove_sites(doc, sites, out)),
        ("channel", ["ids"]) => change(file, |doc, out| channels::to_ids(file, doc, out)),
        ("channel", [action, chans @ ..]) if !chans.is_empty() => {
            change(file, |doc, out| channels::channel(file, doc, action, chans, out))
        }
        ("apikey", [key]) => channels::set_api_key(file, key),
        ("edit", []) => edit(file),
        _ => Err(format!("unknown command or wrong arguments: {}\n\n{HELP}", rest.join(" "))),
    }
}

// ---- file handling ------------------------------------------------------------

pub(crate) fn read(path: &Path) -> Res<String> {
    std::fs::read_to_string(path).map_err(|e| format!("cannot read {}: {e}", path.display()))
}

/// Load the file as JSON (keeping key order), apply `edit`, validate, save, then
/// report what changed.
pub(crate) fn change(path: &Path, edit: impl FnOnce(&mut Map<String, Value>, &mut Out) -> Res<()>) -> Res<()> {
    let mut doc: Value =
        serde_json::from_str(&read(path)?).map_err(|e| format!("{} is not valid JSON: {e}", path.display()))?;
    let obj = doc.as_object_mut().ok_or("the settings file must contain a JSON object")?;
    let mut out = Vec::new();
    edit(obj, &mut out)?;
    let text = serde_json::to_string_pretty(&doc).map_err(|e| e.to_string())? + "\n";
    save(path, &text)?;
    for line in out {
        println!("{line}");
    }
    println!("{SAVED}");
    Ok(())
}

/// What a change did, printed only once it is saved.
pub(crate) type Out = Vec<String>;

/// Validate with the browser's own rules, then replace the file in one step so the
/// browser never sees a half-written file.
fn save(path: &Path, text: &str) -> Res<()> {
    Policy::from_json_at(text, path).map_err(|e| format!("change rejected, nothing was saved: {e}"))?;
    write_atomic(path, text)
}

/// Write `text` to a temporary file next to `path` (mode 0644), then rename it
/// over `path`: readers see the old file or the new one, never half of it.
pub(crate) fn write_atomic(path: &Path, text: &str) -> Res<()> {
    let name = path.file_name().ok_or("the settings path has no file name")?.to_string_lossy();
    let tmp = path.with_file_name(format!(".{name}.tmp"));
    let written = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o644)
        .open(&tmp)
        .and_then(|mut f| {
            f.write_all(text.as_bytes())?;
            f.sync_all()
        })
        .and_then(|()| std::fs::rename(&tmp, path));
    if let Err(e) = written {
        let _ = std::fs::remove_file(&tmp);
        let hint = if e.kind() == std::io::ErrorKind::PermissionDenied { " (run with sudo)" } else { "" };
        return Err(format!("cannot write {}: {e}{hint}", path.display()));
    }
    Ok(())
}

/// The array at `obj[keys[0]][keys[1]]…`, created if missing.
pub(crate) fn list<'a>(obj: &'a mut Map<String, Value>, keys: &[&str]) -> Res<&'a mut Vec<Value>> {
    let (last, parents) = keys.split_last().ok_or("empty key path")?;
    let mut cur = obj;
    for k in parents {
        cur = cur
            .entry(*k)
            .or_insert_with(|| Value::Object(Map::new()))
            .as_object_mut()
            .ok_or_else(|| format!("\"{k}\" must be an object"))?;
    }
    cur.entry(*last)
        .or_insert_with(|| Value::Array(Vec::new()))
        .as_array_mut()
        .ok_or_else(|| format!("\"{}\" must be a list", keys.join(".")))
}

/// Add `item` unless an entry normalizes to the same value. Returns `true` if added.
pub(crate) fn add(list: &mut Vec<Value>, item: &str, norm: fn(&str) -> Option<String>) -> bool {
    let present = list.iter().any(|v| v.as_str().and_then(norm).as_deref() == Some(item));
    if !present {
        list.push(Value::String(item.to_string()));
    }
    !present
}

/// Remove entries that normalize to `item`. Returns `true` if any were removed.
pub(crate) fn drop_item(list: &mut Vec<Value>, item: &str, norm: fn(&str) -> Option<String>) -> bool {
    let before = list.len();
    list.retain(|v| v.as_str().and_then(norm).as_deref() != Some(item));
    list.len() != before
}

// ---- websites -----------------------------------------------------------------

fn norm_domain(s: &str) -> Option<String> {
    normalize_domain(s).ok()
}

/// `https://www.Brilliant.org/courses` → `brilliant.org`.
fn site(raw: &str) -> Res<String> {
    let host = if raw.contains("://") {
        url::Url::parse(raw)
            .ok()
            .and_then(|u| u.host_str().map(str::to_string))
            .ok_or_else(|| format!("\"{raw}\" is not a valid URL"))?
    } else {
        raw.split('/').next().unwrap_or(raw).to_string()
    };
    let d = normalize_domain(&host).map_err(|e| e.to_string())?;
    Ok(d.strip_prefix("www.").map(str::to_string).unwrap_or(d))
}

/// The categories object, if the file has one.
fn categories(doc: &mut Map<String, Value>) -> Option<&mut Map<String, Value>> {
    doc.get_mut("categories").and_then(Value::as_object_mut)
}

/// Take `d` out of every category; returns the names it was in.
fn drop_from_categories(doc: &mut Map<String, Value>, d: &str) -> Vec<String> {
    let mut from = Vec::new();
    for (name, cat) in categories(doc).into_iter().flatten() {
        if let Some(sites) = cat.get_mut("sites").and_then(Value::as_array_mut)
            && drop_item(sites, d, norm_domain)
        {
            from.push(name.clone());
        }
    }
    from
}

/// A site lives in one place: all day (`allowed_domains`) or in one category.
fn allow(doc: &mut Map<String, Value>, sites: &[&str], category: Option<&str>, out: &mut Out) -> Res<()> {
    if let Some(name) = category
        && !categories(doc).is_some_and(|c| c.contains_key(name))
    {
        return Err(format!("there is no category \"{name}\"; create it first: hours {name} 14:00-22:00"));
    }
    for raw in sites {
        let d = site(raw)?;
        if drop_item(list(doc, &["blocked_domains"])?, &d, norm_domain) {
            out.push(format!("- {d} is no longer blocked"));
        }
        let was_all_day = drop_item(list(doc, &["allowed_domains"])?, &d, norm_domain);
        let was_in = drop_from_categories(doc, &d);
        let (key, place) = match category {
            Some(name) => (vec!["categories", name, "sites"], format!("during {name} hours")),
            None => (vec!["allowed_domains"], "all day".to_string()),
        };
        add(list(doc, &key)?, &d, norm_domain);
        let before = match (was_all_day, was_in.first()) {
            (true, _) => Some("all day".to_string()),
            (_, Some(n)) => Some(format!("during {n} hours")),
            _ => None,
        };
        out.push(match before {
            Some(b) if b == place => format!("  already allowed {place}: {d}"),
            Some(b) => format!("~ {d}: now {place} (was {b})"),
            None => format!("+ allowed {place}: {d}"),
        });
    }
    Ok(())
}

fn set_hours(doc: &mut Map<String, Value>, name: &str, hours: &str, out: &mut Out) -> Res<()> {
    let (a, b) = policy::parse_hours(hours).map_err(|e| e.to_string())?;
    let hours = format!("{:02}:{:02}-{:02}:{:02}", a / 60, a % 60, b / 60, b % 60).replace("-00:00", "-24:00");
    let cats = doc
        .entry("categories")
        .or_insert_with(|| Value::Object(Map::new()))
        .as_object_mut()
        .ok_or("\"categories\" must be an object")?;
    let new = !cats.contains_key(name);
    let cat = cats
        .entry(name)
        .or_insert_with(|| serde_json::json!({ "hours": "", "sites": [] }))
        .as_object_mut()
        .ok_or_else(|| format!("categories.{name} must be an object"))?;
    cat.insert("hours".into(), hours.clone().into());
    out.push(format!("{} {name}: {hours}", if new { "+ new category" } else { "~ hours of" }));
    Ok(())
}

fn block(doc: &mut Map<String, Value>, sites: &[&str], out: &mut Out) -> Res<()> {
    for raw in sites {
        let d = site(raw)?;
        if drop_item(list(doc, &["allowed_domains"])?, &d, norm_domain) | !drop_from_categories(doc, &d).is_empty() {
            out.push(format!("- {d} is no longer allowed"));
        }
        let added = add(list(doc, &["blocked_domains"])?, &d, norm_domain);
        out.push(format!("{} {d}", if added { "+ blocked" } else { "  already blocked:" }));
    }
    Ok(())
}

fn remove_sites(doc: &mut Map<String, Value>, sites: &[&str], out: &mut Out) -> Res<()> {
    for raw in sites {
        let d = site(raw)?;
        let a = drop_item(list(doc, &["allowed_domains"])?, &d, norm_domain);
        let b = drop_item(list(doc, &["blocked_domains"])?, &d, norm_domain);
        let c = !drop_from_categories(doc, &d).is_empty();
        out.push(format!("{} {d}", if a || b || c { "- removed" } else { "  was not listed:" }));
    }
    Ok(())
}

// ---- screen time --------------------------------------------------------------

pub fn today() -> String {
    chrono::Local::now().format("%Y-%m-%d").to_string()
}

fn limit(path: &Path, raw: &str) -> Res<()> {
    change(path, |doc, out| {
        if matches!(raw, "off" | "none" | "unlimited") {
            doc.remove("daily_limit_minutes");
            out.push("Daily limit turned off (unlimited time).".into());
        } else {
            let m: u32 = raw.parse().map_err(|_| format!("\"{raw}\" is not a number of minutes"))?;
            doc.insert("daily_limit_minutes".into(), m.into());
            out.push(format!("Daily limit: {m} min."));
        }
        Ok(())
    })
}

fn add_time(path: &Path, raw: &str) -> Res<()> {
    let delta: i32 = raw
        .trim_start_matches('+')
        .parse()
        .map_err(|_| format!("\"{raw}\" is not a number of minutes"))?;
    let today = today();
    change(path, |doc, out| {
        let base = doc
            .get("daily_limit_minutes")
            .and_then(Value::as_i64)
            .ok_or("there is no daily limit, so there is no time to add (see: limit MINUTES)")?;
        let extra = doc
            .entry("extra_minutes")
            .or_insert_with(|| Value::Object(Map::new()))
            .as_object_mut()
            .ok_or("\"extra_minutes\" must be an object")?;
        // Past days no longer matter; keep the file short.
        extra.retain(|date, _| date.as_str() >= today.as_str());
        let total = extra.get(&today).and_then(Value::as_i64).unwrap_or(0) + i64::from(delta);
        if total == 0 {
            extra.remove(&today);
        } else {
            extra.insert(today.clone(), total.into());
        }
        if extra.is_empty() {
            doc.remove("extra_minutes");
        }
        out.push(format!(
            "Today ({today}): {base} min daily {} {} min extra = {} min allowed.",
            if total < 0 { "-" } else { "+" },
            total.abs(),
            (base + total).max(0)
        ));
        Ok(())
    })
}

// ---- edit ---------------------------------------------------------------------

fn edit(path: &Path) -> Res<()> {
    let original = read(path)?;
    let editor = ["VISUAL", "EDITOR"]
        .iter()
        .find_map(|k| std::env::var(k).ok().filter(|v| !v.trim().is_empty()))
        .unwrap_or_else(|| "nano".into());
    let tmp = std::env::temp_dir().join(format!("safe-browser-policy-{}.json", std::process::id()));
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&tmp)
        .and_then(|mut f| f.write_all(original.as_bytes()))
        .map_err(|e| format!("cannot create {}: {e}", tmp.display()))?;
    let result = edit_loop(path, &tmp, &editor, &original);
    let _ = std::fs::remove_file(&tmp);
    result
}

fn edit_loop(path: &Path, tmp: &Path, editor: &str, original: &str) -> Res<()> {
    loop {
        let mut parts = editor.split_whitespace();
        let program = parts.next().ok_or("empty $EDITOR")?;
        let status = std::process::Command::new(program)
            .args(parts)
            .arg(tmp)
            .status()
            .map_err(|e| format!("cannot start editor \"{editor}\": {e}"))?;
        if !status.success() {
            return Err(format!("editor exited with {status}; nothing was saved"));
        }
        let text = read(tmp)?;
        if text == original {
            println!("No changes.");
            return Ok(());
        }
        match Policy::from_json_at(&text, path) {
            Ok(_) => {
                save(path, &text)?;
                println!("{SAVED}");
                return Ok(());
            }
            Err(e) => {
                eprintln!("The settings are not valid: {e}");
                eprint!("Edit again? [Y/n] ");
                let mut answer = String::new();
                std::io::stdin().read_line(&mut answer).map_err(|e| e.to_string())?;
                if answer.trim().eq_ignore_ascii_case("n") {
                    return Err("nothing was saved".into());
                }
            }
        }
    }
}
