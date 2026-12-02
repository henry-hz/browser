//! Route patterns: `/watch?v={video}`, `/shorts/{video}/**`, `youtu.be/{video}`.
//!
//! An address is split into its non-empty path parts. A pattern part is a word
//! (exact), `prefix*`, `*` (any one part) or `{name}` (captured, checked against
//! the site's capture definition). `**` at the end matches any remaining parts.
//! `?key={name}` or `?key=value` requires a query parameter. A pattern that does
//! not start with `/` begins with a host (it then applies only there).

use regex::Regex;
use std::collections::BTreeMap;
use url::Url;

/// What a captured part must look like.
#[derive(Debug)]
pub struct Capture {
    pub re: Regex,
    pub lowercase: bool,
}

pub type Captures = BTreeMap<String, Capture>;

#[derive(Debug)]
enum Part {
    Word(String),
    Prefix(String),
    Any,
    Cap(String),
}

#[derive(Debug)]
pub struct Pattern {
    host: Option<String>,
    parts: Vec<Part>,
    rest: bool,
    query: Vec<(String, Part)>,
}

fn part(s: &str, captures: &Captures) -> Result<Part, String> {
    if let Some(name) = s.strip_prefix('{').and_then(|s| s.strip_suffix('}')) {
        if !captures.contains_key(name) {
            return Err(format!("{{{name}}} is not in `captures`"));
        }
        return Ok(Part::Cap(name.to_string()));
    }
    if s.contains(['{', '}']) {
        return Err(format!("\"{s}\": a capture must be a whole part, like {{name}}"));
    }
    Ok(match s {
        "*" => Part::Any,
        _ => match s.strip_suffix('*') {
            Some(p) if !p.contains('*') => Part::Prefix(p.to_string()),
            _ if s.contains('*') => return Err(format!("\"{s}\": * only as a whole part or at the end")),
            _ => Part::Word(s.to_string()),
        },
    })
}

impl Pattern {
    pub fn parse(raw: &str, captures: &Captures) -> Result<Pattern, String> {
        let (host, rest) = match raw.find('/') {
            Some(0) => (None, raw),
            Some(i) => (Some(raw[..i].to_ascii_lowercase()), &raw[i..]),
            None => return Err(format!("\"{raw}\" must start with / or with a host, like youtu.be/…")),
        };
        let (path, query) = rest.split_once('?').unwrap_or((rest, ""));
        let mut words: Vec<&str> = path.split('/').filter(|p| !p.is_empty()).collect();
        let rest = words.last() == Some(&"**");
        if rest {
            words.pop();
        }
        if words.contains(&"**") {
            return Err(format!("\"{raw}\": ** only at the end"));
        }
        let parts = words.iter().map(|w| part(w, captures)).collect::<Result<_, _>>()?;
        let query = query
            .split('&')
            .filter(|q| !q.is_empty())
            .map(|q| {
                let (k, v) = q.split_once('=').ok_or_else(|| format!("\"{raw}\": write ?key=value"))?;
                Ok((k.to_string(), part(v, captures)?))
            })
            .collect::<Result<_, String>>()?;
        Ok(Pattern { host, parts, rest, query })
    }

    /// The captured values if `url` (on `host`) matches.
    pub fn matches(&self, url: &Url, host: &str, captures: &Captures) -> Option<Vec<(String, String)>> {
        if let Some(h) = &self.host
            && !crate::decide::domain_matches(host, h)
        {
            return None;
        }
        let segs: Vec<&str> = url.path_segments().map(|s| s.filter(|p| !p.is_empty()).collect()).unwrap_or_default();
        if segs.len() < self.parts.len() || (!self.rest && segs.len() != self.parts.len()) {
            return None;
        }
        let mut out = Vec::new();
        for (p, s) in self.parts.iter().zip(&segs) {
            take(p, s, captures, &mut out)?;
        }
        for (key, p) in &self.query {
            let value = url.query_pairs().find(|(k, _)| k == key)?.1;
            take(p, &value, captures, &mut out)?;
        }
        Some(out)
    }
}

fn take(p: &Part, value: &str, captures: &Captures, out: &mut Vec<(String, String)>) -> Option<()> {
    match p {
        Part::Word(w) => (w == value).then_some(()),
        Part::Prefix(w) => value.starts_with(w.as_str()).then_some(()),
        Part::Any => Some(()),
        Part::Cap(name) => {
            let c = captures.get(name)?;
            if !c.re.is_match(value) {
                return None;
            }
            let v = if c.lowercase { value.to_lowercase() } else { value.to_string() };
            out.push((name.clone(), v));
            Some(())
        }
    }
}

/// A capture definition's regular expression, anchored to the whole part.
pub fn capture(pattern: &str, lowercase: bool) -> Result<Capture, String> {
    let re = Regex::new(&format!("^(?:{pattern})$")).map_err(|e| format!("bad pattern \"{pattern}\": {e}"))?;
    Ok(Capture { re, lowercase })
}
