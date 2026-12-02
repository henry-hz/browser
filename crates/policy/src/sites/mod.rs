//! Site files: how particular websites work, in YAML (see config/sites/youtube.yaml).
//!
//! A site file names the hosts it covers, the page types (routes) found there,
//! and ordered rules that allow, deny, or look something up for each address.
//! The parent's choices for the site (flags and lists) stay in policy.json.
//! Built-in files are compiled in; a file with the same `site:` name in the
//! policy's `sites/` folder replaces one, and new names add sites.

pub mod check;
pub mod expr;
mod file;
pub mod pattern;

use crate::config::{Policy, PolicyError, YoutubePolicy, normalize_domain};
use expr::{Expr, Scope};
pub use file::{CaseDef, TestsDef};
use file::{RuleDef, SiteFile};
use pattern::{Captures, Pattern};
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::{Arc, OnceLock};
use url::Url;

/// Folder next to policy.json with site files that replace or add to the built-in ones.
pub const SITES_DIR: &str = "sites";
/// Scripts the browser has built in; a site file picks them by name.
pub const SCRIPTS: [&str; 2] = ["nav_lock", "hd_video"];
const BUILTIN: [(&str, &str); 1] =
    [("youtube.yaml", include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../config/sites/youtube.yaml")))];

/// Lookups the browser knows how to do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Provider {
    /// The channel that uploaded a video.
    YoutubeVideo,
    /// The channel behind an `@handle`.
    YoutubeChannel,
}

#[derive(Debug)]
pub enum Action {
    Allow,
    Deny(String),
    Check(String),
    Follow(String),
    Websites,
}

#[derive(Debug)]
pub struct Rule {
    pub hosts: Vec<String>,
    pub routes: Vec<String>,
    pub when: Option<Expr>,
    pub action: Action,
}

#[derive(Debug)]
pub struct Lookup {
    pub provider: Provider,
    pub key: String,
    pub allow_if: Expr,
    pub deny: String,
}

#[derive(Debug)]
pub struct Site {
    pub name: String,
    /// "built in" or the file it was read from.
    pub origin: String,
    pub hosts: Vec<String>,
    pub settings: Option<String>,
    pub flags: Vec<String>,
    pub lists: Vec<String>,
    captures: Captures,
    routes: Vec<(String, Vec<Pattern>)>,
    pub rules: Vec<Rule>,
    pub otherwise: String,
    pub lookups: BTreeMap<String, Lookup>,
    pub skip_hosts: Vec<String>,
    pub scripts: Vec<(String, Option<Expr>)>,
    pub hide: Vec<(Option<Expr>, Vec<String>)>,
    pub tests: Option<TestsDef>,
}

/// The route an address matched (none: no route matched) and what it captured.
#[derive(Debug, Default)]
pub struct RouteMatch<'a> {
    pub route: Option<&'a str>,
    pub captures: Vec<(String, String)>,
}

impl RouteMatch<'_> {
    pub fn get(&self, name: &str) -> Option<&str> {
        self.captures.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str())
    }
}

pub fn host_in(host: &str, list: &[String]) -> bool {
    list.iter().any(|d| crate::decide::domain_matches(host, d))
}

impl Site {
    pub fn route(&self, url: &Url, host: &str) -> RouteMatch<'_> {
        for (name, patterns) in &self.routes {
            if let Some(captures) = patterns.iter().find_map(|p| p.matches(url, host, &self.captures)) {
                return RouteMatch { route: Some(name), captures };
            }
        }
        RouteMatch::default()
    }

    pub fn lookup_for(&self, provider: Provider) -> Option<&Lookup> {
        self.lookups.values().find(|l| l.provider == provider)
    }
}

/// `"Videos from {owner} …"` with each `{name}` replaced.
pub fn render(template: &str, value: impl Fn(&str) -> Option<String>) -> String {
    let mut out = String::new();
    let mut rest = template;
    while let Some(start) = rest.find('{') {
        let Some(len) = rest[start..].find('}') else { break };
        out.push_str(&rest[..start]);
        let name = &rest[start + 1..start + len];
        out.push_str(&value(name).unwrap_or_default());
        rest = &rest[start + len + 1..];
    }
    out.push_str(rest);
    out
}

fn placeholders(template: &str) -> Vec<&str> {
    template.split('{').skip(1).filter_map(|p| p.split_once('}').map(|(n, _)| n)).collect()
}

/// The parent's settings for one site, read from the policy.
#[derive(Debug, Clone, Default)]
pub struct SiteData {
    pub flags: BTreeMap<String, bool>,
    pub lists: BTreeMap<String, Vec<String>>,
}

/// Compiled site files plus, per site, the policy's settings for it.
#[derive(Debug, Clone, Default)]
pub struct Engine {
    pub set: Arc<SiteSet>,
    pub data: Vec<SiteData>,
}

#[derive(Debug, Default)]
pub struct SiteSet {
    pub sites: Vec<Site>,
}

impl SiteSet {
    /// The site files built into the browser. An error only if the build was
    /// made from a broken file (the tests and `make dist` check for that); the
    /// policy then fails to load and the browser locks down.
    pub fn builtin() -> Result<Arc<SiteSet>, PolicyError> {
        static SET: OnceLock<Result<Arc<SiteSet>, PolicyError>> = OnceLock::new();
        SET.get_or_init(|| SiteSet::load(None).map(Arc::new)).clone()
    }

    /// Built-in site files, replaced or added to by `*.yaml` in `dir`.
    pub fn load(dir: Option<&Path>) -> Result<SiteSet, PolicyError> {
        let mut sites: Vec<Site> = Vec::new();
        for (name, text) in BUILTIN {
            sites.push(compile(text, "built in").map_err(|e| PolicyError(format!("built-in {name}: {e}")))?);
        }
        let mut files: Vec<_> = dir
            .and_then(|d| std::fs::read_dir(d).ok())
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|x| x == "yaml" || x == "yml"))
            .collect();
        files.sort();
        for path in files {
            let shown = path.display().to_string();
            let text = std::fs::read_to_string(&path).map_err(|e| PolicyError(format!("cannot read {shown}: {e}")))?;
            let site = compile(&text, &shown).map_err(|e| PolicyError(format!("{shown}: {e}")))?;
            match sites.iter_mut().find(|s| s.name == site.name) {
                Some(s) if s.origin == "built in" => *s = site,
                Some(s) => return Err(PolicyError(format!("{shown}: site \"{}\" is also in {}", site.name, s.origin))),
                None => sites.push(site),
            }
        }
        Ok(SiteSet { sites })
    }

    pub fn site_for(&self, host: &str) -> Option<(usize, &Site)> {
        self.sites.iter().enumerate().find(|(_, s)| host_in(host, &s.hosts))
    }

    pub fn site(&self, name: &str) -> Option<&Site> {
        self.sites.iter().find(|s| s.name == name)
    }
}

fn is_name(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
}

fn domains(list: &[String], what: &str) -> Result<Vec<String>, String> {
    list.iter().map(|d| normalize_domain(d).map_err(|e| format!("{what}: {e}"))).collect()
}

fn compile(text: &str, origin: &str) -> Result<Site, String> {
    let f: SiteFile = serde_norway::from_str(text).map_err(|e| e.to_string())?;
    if !is_name(&f.site) {
        return Err(format!("site \"{}\": use lowercase letters, digits and _", f.site));
    }
    let hosts = domains(&f.hosts, "hosts")?;
    if hosts.is_empty() {
        return Err("hosts: name at least one host".into());
    }
    for n in f.flags.iter().chain(&f.lists) {
        if !is_name(n) {
            return Err(format!("\"{n}\": flag and list names use lowercase letters, digits and _"));
        }
    }
    match f.settings.as_deref() {
        None => {}
        Some("youtube") => {
            let fields = serde_json::to_value(YoutubePolicy::default()).map_err(|e| e.to_string())?;
            for n in &f.flags {
                if !fields[n].is_boolean() {
                    return Err(format!("flags: policy.json \"youtube\" has no on/off setting \"{n}\""));
                }
            }
            for n in &f.lists {
                if !fields[n].is_array() {
                    return Err(format!("lists: policy.json \"youtube\" has no list \"{n}\""));
                }
            }
        }
        Some(other) => return Err(format!("settings: \"{other}\" is not supported (only \"youtube\")")),
    }

    let mut captures = Captures::new();
    for (name, def) in &f.captures {
        let (p, lower) = match def {
            file::CaptureDef::Pattern(p) => (p.as_str(), false),
            file::CaptureDef::Full { pattern, lowercase } => (pattern.as_str(), *lowercase),
        };
        captures.insert(name.clone(), pattern::capture(p, lower).map_err(|e| format!("captures.{name}: {e}"))?);
    }
    let capture_names: Vec<String> = captures.keys().cloned().collect();

    let mut conditions = BTreeMap::new();
    for (k, v) in &f.conditions {
        let (Some(k), Some(v)) = (k.as_str(), v.as_str()) else {
            return Err("conditions: write name: condition".into());
        };
        let scope = Scope { flags: &f.flags, lists: &f.lists, values: &capture_names, conditions: &conditions };
        let e = expr::parse(v, &scope).map_err(|e| format!("conditions.{k}: {e}"))?;
        conditions.insert(k.to_string(), e);
    }
    let scope = Scope { flags: &f.flags, lists: &f.lists, values: &capture_names, conditions: &conditions };
    let cond = |text: &Option<String>, where_: &str| -> Result<Option<Expr>, String> {
        text.as_deref().map(|t| expr::parse(t, &scope).map_err(|e| format!("{where_}: {e}"))).transpose()
    };

    let mut routes = Vec::new();
    for (k, v) in &f.routes {
        let name = k.as_str().filter(|n| is_name(n)).ok_or("routes: names use lowercase letters, digits and _")?;
        let list: Vec<String> = match v {
            serde_norway::Value::String(s) => vec![s.clone()],
            v => serde_norway::from_value(v.clone()).map_err(|_| format!("routes.{name}: a list of patterns"))?,
        };
        let patterns = list.iter().map(|p| Pattern::parse(p, &captures)).collect::<Result<_, _>>();
        routes.push((name.to_string(), patterns.map_err(|e| format!("routes.{name}: {e}"))?));
    }

    let mut lookups = BTreeMap::new();
    for (name, l) in &f.lookups {
        let provider = match l.provider.as_str() {
            "youtube_video" => Provider::YoutubeVideo,
            "youtube_channel" => Provider::YoutubeChannel,
            p => return Err(format!("lookups.{name}: unknown provider \"{p}\" (youtube_video, youtube_channel)")),
        };
        if !captures.contains_key(&l.key) {
            return Err(format!("lookups.{name}: key \"{}\" is not in `captures`", l.key));
        }
        let owner = ["owner".to_string()];
        let s = Scope { flags: &f.flags, lists: &f.lists, values: &owner, conditions: &conditions };
        let allow_if = expr::parse(&l.allow_if, &s).map_err(|e| format!("lookups.{name}.allow_if: {e}"))?;
        if let Some(p) = placeholders(&l.deny).into_iter().find(|p| *p != "owner") {
            return Err(format!("lookups.{name}.deny: {{{p}}} is unknown (only {{owner}})"));
        }
        lookups.insert(name.clone(), Lookup { provider, key: l.key.clone(), allow_if, deny: l.deny.clone() });
    }

    let rules = f
        .rules
        .iter()
        .enumerate()
        .map(|(i, r)| rule(r, &routes, &lookups, &capture_names, &cond).map_err(|e| format!("rule {}: {e}", i + 1)))
        .collect::<Result<_, _>>()?;

    let mut scripts = Vec::new();
    for s in &f.page.scripts {
        if !SCRIPTS.contains(&s.name.as_str()) {
            return Err(format!("page.scripts: unknown script \"{}\" (built in: {})", s.name, SCRIPTS.join(", ")));
        }
        scripts.push((s.name.clone(), cond(&s.when, "page.scripts")?));
    }
    let mut hide = Vec::new();
    for h in &f.page.hide {
        if let Some(bad) = h.css.iter().find(|c| c.trim().is_empty() || c.contains(['{', '}', '<']) || c.contains(char::is_control)) {
            return Err(format!("page.hide: \"{bad}\" is not a CSS selector"));
        }
        hide.push((cond(&h.when, "page.hide")?, h.css.clone()));
    }
    for (i, c) in f.tests.iter().flat_map(|t| &t.cases).enumerate() {
        let live_needed = c.expect == "check" && !c.finds.is_empty() && c.live.is_none();
        if !matches!(c.expect.as_str(), "allow" | "deny" | "check")
            || c.live.as_deref().is_some_and(|l| l != "allow" && l != "deny")
            || live_needed
        {
            return Err(format!("tests case {}: expect is allow, deny or check; live is allow or deny", i + 1));
        }
    }

    Ok(Site {
        name: f.site.clone(),
        origin: origin.to_string(),
        hosts,
        settings: f.settings.clone(),
        flags: f.flags.clone(),
        lists: f.lists.clone(),
        captures,
        routes,
        rules,
        otherwise: f.otherwise.clone(),
        lookups,
        skip_hosts: domains(&f.page.skip_hosts, "page.skip_hosts")?,
        scripts,
        hide,
        tests: f.tests.clone(),
    })
}

/// Parses an optional `when:` (text, where it is for messages).
type CondFn<'a> = dyn Fn(&Option<String>, &str) -> Result<Option<Expr>, String> + 'a;

fn rule(
    r: &RuleDef,
    routes: &[(String, Vec<Pattern>)],
    lookups: &BTreeMap<String, Lookup>,
    captures: &[String],
    cond: &CondFn,
) -> Result<Rule, String> {
    let names = r.route.to_vec();
    if let Some(n) = names.iter().find(|n| !routes.iter().any(|(r, _)| r == *n)) {
        return Err(format!("route \"{n}\" is not in `routes`"));
    }
    let action = match (r.allow, &r.deny, &r.check, &r.follow, r.websites) {
        (Some(true), None, None, None, None) => Action::Allow,
        (None, Some(reason), None, None, None) => {
            if let Some(p) = placeholders(reason).into_iter().find(|p| !captures.iter().any(|c| c == p)) {
                return Err(format!("deny: {{{p}}} is not in `captures`"));
            }
            Action::Deny(reason.clone())
        }
        (None, None, Some(l), None, None) if lookups.contains_key(l) => Action::Check(l.clone()),
        (None, None, Some(l), None, None) => return Err(format!("check: \"{l}\" is not in `lookups`")),
        (None, None, None, Some(p), None) if !p.is_empty() => Action::Follow(p.clone()),
        (None, None, None, None, Some(true)) => Action::Websites,
        _ => return Err("give exactly one of allow: true, deny, check, follow, websites: true".into()),
    };
    Ok(Rule { hosts: domains(&r.hosts, "hosts")?, routes: names, when: cond(&r.when, "when")?, action })
}

/// The parent's settings for `site` in `policy`, checked against what the site declares.
pub fn site_data(site: &Site, policy: &Policy) -> Result<SiteData, PolicyError> {
    let e = |m: String| PolicyError(format!("sites.{}: {m}", site.name));
    let source: serde_json::Map<String, Value> = match site.settings.as_deref() {
        Some(_) => match serde_json::to_value(&policy.youtube) {
            Ok(Value::Object(m)) => m,
            _ => serde_json::Map::new(),
        },
        None => policy.sites.get(&site.name).cloned().unwrap_or_default(),
    };
    let generic = site.settings.is_none();
    let mut data = SiteData::default();
    for (k, v) in &source {
        if site.flags.contains(k) {
            data.flags.insert(k.clone(), v.as_bool().ok_or_else(|| e(format!("\"{k}\" must be true or false")))?);
        } else if site.lists.contains(k) {
            let items = v.as_array().ok_or_else(|| e(format!("\"{k}\" must be a list")))?;
            let mut list = Vec::new();
            for item in items {
                let s = item.as_str().ok_or_else(|| e(format!("\"{k}\" must hold text")))?;
                // Generic lists are compared in lowercase; youtube's are already normalized.
                list.push(if generic { s.trim().to_lowercase() } else { s.to_string() });
            }
            data.lists.insert(k.clone(), list);
        } else if generic {
            return Err(e(format!("\"{k}\" is not a flag or list of this site")));
        }
    }
    Ok(data)
}
