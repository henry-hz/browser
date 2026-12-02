//! YouTube channels and the Data API key.
//!
//! With a key, channels are stored by channel ID, labelled with their handle for
//! display: a handle can be renamed or taken over by someone else, an ID cannot.
//! Without a key they are stored as given (`@handle`), which the browser can still
//! check through oEmbed.

use crate::{Out, Res, SAVED, add, drop_item, list, write_atomic};
use policy::{API_KEY_FILE, normalize_channel, valid_api_key};
use serde_json::{Map, Value};
use std::path::{Path, PathBuf};
use youtube::Resolver;

const ALLOWED: [&str; 2] = ["youtube", "allowed_channels"];
const MANAGED: [&str; 2] = ["youtube", "managed_channels"];

fn norm(s: &str) -> Option<String> {
    normalize_channel(s).ok()
}

pub fn key_file(policy: &Path) -> PathBuf {
    policy.with_file_name(API_KEY_FILE)
}

/// Same order as the browser: `youtube.api_key` in the policy, the key file next
/// to it, then `$YOUTUBE_API_KEY`.
pub fn api_key(policy: &Path, in_policy: Option<&str>) -> Option<String> {
    let valid = |k: String| Some(k.trim().to_string()).filter(|k| valid_api_key(k));
    in_policy
        .map(str::to_string)
        .and_then(valid)
        .or_else(|| std::fs::read_to_string(key_file(policy)).ok().and_then(valid))
        .or_else(|| std::env::var("YOUTUBE_API_KEY").ok().and_then(valid))
}

fn resolver(policy: &Path, doc: &Map<String, Value>) -> Option<Resolver> {
    let in_policy = doc.get("youtube").and_then(|y| y.get("api_key")).and_then(Value::as_str);
    api_key(policy, in_policy).map(|k| Resolver::new(Some(k)))
}

/// `@Name`, a `UC…` ID, or a channel URL like `https://www.youtube.com/@Name/videos`.
fn channel_ref(raw: &str) -> Res<String> {
    let mut candidate = raw.trim().to_string();
    if raw.contains("://") || raw.contains("youtube.com/") {
        let full = if raw.contains("://") { raw.to_string() } else { format!("https://{raw}") };
        let u = url::Url::parse(&full).map_err(|_| format!("\"{raw}\" is not a valid URL"))?;
        let segs: Vec<&str> = u.path_segments().map(|s| s.collect()).unwrap_or_default();
        candidate = match segs.as_slice() {
            [h, ..] if h.starts_with('@') => h.to_string(),
            ["channel", id, ..] => id.to_string(),
            _ => return Err(format!("\"{raw}\" is not a channel URL (expected /@name or /channel/UC…)")),
        };
    }
    normalize_channel(&candidate).map_err(|e| e.to_string())
}

/// What to store for channel `c`: with a key, its ID and a label (its handle);
/// without one, `c` itself.
fn lookup(r: Option<&Resolver>, c: &str) -> Res<(String, Option<String>)> {
    let Some(r) = r else { return Ok((c.to_string(), None)) };
    let info = r.resolve_channel(c).map_err(|e| format!("could not look up {c} on YouTube: {e}"))?;
    let id = info.id.ok_or_else(|| format!("YouTube returned no channel ID for {c}"))?;
    let label = info.handle.or(info.title).or_else(|| c.starts_with('@').then(|| c.to_string()));
    Ok((id, label))
}

fn labels(doc: &mut Map<String, Value>) -> Res<&mut Map<String, Value>> {
    doc.entry("youtube")
        .or_insert_with(|| Value::Object(Map::new()))
        .as_object_mut()
        .ok_or("\"youtube\" must be an object")?
        .entry("channel_labels")
        .or_insert_with(|| Value::Object(Map::new()))
        .as_object_mut()
        .ok_or_else(|| "\"youtube.channel_labels\" must be an object".to_string())
}

fn set_label(doc: &mut Map<String, Value>, id: &str, label: Option<String>) -> Res<()> {
    if let Some(label) = label.filter(|_| id.starts_with("UC")) {
        labels(doc)?.insert(id.to_string(), Value::String(label));
    }
    Ok(())
}

/// Drop the labels object when it is empty, to keep the file tidy.
fn tidy(doc: &mut Map<String, Value>) {
    if let Some(yt) = doc.get_mut("youtube").and_then(Value::as_object_mut)
        && yt.get("channel_labels").and_then(Value::as_object).is_some_and(Map::is_empty)
    {
        yt.remove("channel_labels");
    }
}

fn shown(entry: &str, label: &Option<String>) -> String {
    match label {
        Some(l) if l != entry => format!("{l} ({entry})"),
        _ => entry.to_string(),
    }
}

pub fn channel(policy: &Path, doc: &mut Map<String, Value>, action: &str, chans: &[&str], out: &mut Out) -> Res<()> {
    let r = resolver(policy, doc);
    for raw in chans {
        let c = channel_ref(raw)?;
        match action {
            "add" => {
                let (entry, label) = lookup(r.as_ref(), &c)?;
                drop_item(list(doc, &ALLOWED)?, &c, norm); // same channel listed by handle
                let added = add(list(doc, &ALLOWED)?, &entry, norm);
                out.push(format!(
                    "{} {}",
                    if added { "+ allowed channel" } else { "  already allowed:" },
                    shown(&entry, &label)
                ));
                set_label(doc, &entry, label)?;
            }
            "manage" => {
                let (entry, label) = lookup(r.as_ref(), &c)?;
                for item in [&c, &entry] {
                    drop_item(list(doc, &ALLOWED)?, item, norm);
                }
                drop_item(list(doc, &MANAGED)?, &c, norm);
                let added = add(list(doc, &MANAGED)?, &entry, norm);
                out.push(format!(
                    "{} {}",
                    if added { "+ own channel (full control)" } else { "  already managed:" },
                    shown(&entry, &label)
                ));
                set_label(doc, &entry, label)?;
            }
            "remove" => {
                let removed = remove(doc, r.as_ref(), &c)?;
                out.push(format!("{} {c}", if removed { "- removed channel" } else { "  was not listed:" }));
            }
            other => return Err(format!("unknown channel action \"{other}\" (use add, manage, remove or ids)")),
        }
    }
    tidy(doc);
    Ok(())
}

/// Remove `c` from both lists, whether it is listed by handle or by ID.
fn remove(doc: &mut Map<String, Value>, r: Option<&Resolver>, c: &str) -> Res<bool> {
    let mut targets = vec![c.to_string()];
    let known = labels(doc)?;
    if c.starts_with('@') {
        // IDs labelled with this handle, then (if possible) YouTube's answer.
        targets.extend(
            known.iter().filter(|(_, l)| l.as_str().is_some_and(|l| l.eq_ignore_ascii_case(c))).map(|(id, _)| id.clone()),
        );
        if let Some(id) = r.and_then(|r| r.resolve_channel(c).ok()).and_then(|i| i.id) {
            targets.push(id);
        }
    } else if let Some(handle) = known.get(c).and_then(Value::as_str).filter(|l| l.starts_with('@')) {
        targets.push(handle.to_ascii_lowercase());
    }
    let mut removed = false;
    for t in &targets {
        removed |= drop_item(list(doc, &ALLOWED)?, t, norm);
        removed |= drop_item(list(doc, &MANAGED)?, t, norm);
        if t.starts_with("UC") {
            labels(doc)?.remove(t);
        }
    }
    Ok(removed)
}

/// `channel ids`: replace every `@handle` entry with its channel ID.
pub fn to_ids(policy: &Path, doc: &mut Map<String, Value>, out: &mut Out) -> Res<()> {
    let r = resolver(policy, doc)
        .ok_or("switching to channel IDs needs a YouTube API key; add one first: apikey KEY")?;
    for keys in [ALLOWED, MANAGED] {
        let handles: Vec<String> =
            list(doc, &keys)?.iter().filter_map(Value::as_str).filter(|e| e.starts_with('@')).map(str::to_string).collect();
        for h in handles {
            let (id, label) = lookup(Some(&r), &h)?;
            let entries = list(doc, &keys)?;
            drop_item(entries, &h, norm);
            add(entries, &id, norm);
            out.push(format!("  {h} → {id}"));
            set_label(doc, &id, label.or(Some(h)))?;
        }
    }
    if out.is_empty() {
        out.push("All channels already use channel IDs.".into());
    }
    tidy(doc);
    Ok(())
}

/// `apikey KEY`: test the key against YouTube, then save it next to the policy.
/// `apikey off`: delete the key file.
pub fn set_api_key(policy: &Path, raw: &str) -> Res<()> {
    let path = key_file(policy);
    if raw == "off" {
        return match std::fs::remove_file(&path) {
            Ok(()) => {
                println!("Removed {}.", path.display());
                println!("Channels listed by ID can't be checked without a key: their videos are blocked.");
                Ok(())
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Err(format!("there is no {}", path.display())),
            Err(e) => Err(format!("cannot remove {}: {e} (run with sudo)", path.display())),
        };
    }
    let key = raw.trim();
    if !valid_api_key(key) {
        return Err("that does not look like an API key (Google keys look like AIza…, 39 characters)".into());
    }
    Resolver::new(Some(key.to_string()))
        .resolve_channel("@youtube")
        .map_err(|e| format!("the key did not work, nothing was saved: {e}"))?;
    write_atomic(&path, &format!("{key}\n"))?;
    println!("The key works. Saved in {}.", path.display());
    println!("{SAVED}");
    if crate::read(policy).is_ok_and(|t| t.contains("\"api_key\"")) {
        println!("Note: {} has its own youtube.api_key, which is used first.", policy.display());
    }
    println!("Next, store channels by ID: channel ids");
    Ok(())
}
