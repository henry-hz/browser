//! Conditions in site files: `not restricted and not host_allowed`,
//! `handle in [allowed_channels, managed_channels]`, `has managed_channels`,
//! `some [allowed_channels] starts_with UC`. Parsed and name-checked when the
//! file is loaded, so a typo is an error there, not a silent `false` later.

use std::collections::BTreeMap;

/// Facts that come from the browser rather than the site's settings.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Builtin {
    /// The policy's website lists would allow this host.
    HostAllowed,
    /// The host is on the policy's blocked list.
    HostBlocked,
    /// The page belongs to one of the child's own channels (page changes only).
    OwnChannelPage,
}

const BUILTINS: [(&str, Builtin); 3] = [
    ("host_allowed", Builtin::HostAllowed),
    ("host_blocked", Builtin::HostBlocked),
    ("own_channel_page", Builtin::OwnChannelPage),
];

#[derive(Debug, Clone)]
pub enum Expr {
    Not(Box<Expr>),
    And(Vec<Expr>),
    Or(Vec<Expr>),
    Flag(String),
    Has(String),
    In(String, Vec<String>),
    SomeStartsWith(Vec<String>, String),
    Builtin(Builtin),
}

/// What a condition can ask about.
pub trait Env {
    fn flag(&self, name: &str) -> bool;
    fn list(&self, name: &str) -> &[String];
    /// Values a name stands for: a captured part, or a looked-up owner's ID and handle.
    fn values(&self, name: &str) -> Vec<String>;
    fn builtin(&self, b: Builtin) -> bool;
}

impl Expr {
    pub fn eval(&self, env: &dyn Env) -> bool {
        match self {
            Expr::Not(e) => !e.eval(env),
            Expr::And(v) => v.iter().all(|e| e.eval(env)),
            Expr::Or(v) => v.iter().any(|e| e.eval(env)),
            Expr::Flag(f) => env.flag(f),
            Expr::Has(l) => !env.list(l).is_empty(),
            Expr::In(name, lists) => {
                let values = env.values(name);
                lists.iter().any(|l| env.list(l).iter().any(|entry| values.contains(entry)))
            }
            Expr::SomeStartsWith(lists, prefix) => {
                lists.iter().any(|l| env.list(l).iter().any(|e| e.starts_with(prefix.as_str())))
            }
            Expr::Builtin(b) => env.builtin(*b),
        }
    }
}

/// The names a condition may use.
pub struct Scope<'a> {
    pub flags: &'a [String],
    pub lists: &'a [String],
    /// Names that can be on the left of `in` (captures, `owner`).
    pub values: &'a [String],
    /// Named conditions defined so far.
    pub conditions: &'a BTreeMap<String, Expr>,
}

pub fn parse(text: &str, scope: &Scope) -> Result<Expr, String> {
    let tokens = tokenize(text)?;
    let mut p = Parser { tokens, pos: 0, scope };
    let e = p.or().map_err(|e| format!("{e} in `{text}`"))?;
    match p.next() {
        None => Ok(e),
        Some(t) => Err(format!("unexpected \"{t}\" in `{text}`")),
    }
}

fn tokenize(text: &str) -> Result<Vec<String>, String> {
    let mut out = Vec::new();
    let mut word = String::new();
    for c in text.chars() {
        if c.is_ascii_alphanumeric() || matches!(c, '_' | '@' | '.' | '-') {
            word.push(c);
            continue;
        }
        if !word.is_empty() {
            out.push(std::mem::take(&mut word));
        }
        match c {
            '[' | ']' | '(' | ')' | ',' => out.push(c.to_string()),
            c if c.is_whitespace() => {}
            c => return Err(format!("unexpected character '{c}' in `{text}`")),
        }
    }
    if !word.is_empty() {
        out.push(word);
    }
    Ok(out)
}

struct Parser<'a> {
    tokens: Vec<String>,
    pos: usize,
    scope: &'a Scope<'a>,
}

impl Parser<'_> {
    fn peek(&self) -> Option<&str> {
        self.tokens.get(self.pos).map(String::as_str)
    }

    fn next(&mut self) -> Option<String> {
        let t = self.tokens.get(self.pos).cloned();
        self.pos += 1;
        t
    }

    fn expect(&mut self, what: &str) -> Result<(), String> {
        match self.next() {
            Some(t) if t == what => Ok(()),
            Some(t) => Err(format!("expected \"{what}\", found \"{t}\"")),
            None => Err(format!("expected \"{what}\" at the end")),
        }
    }

    fn or(&mut self) -> Result<Expr, String> {
        let mut v = vec![self.and()?];
        while self.peek() == Some("or") {
            self.pos += 1;
            v.push(self.and()?);
        }
        Ok(if v.len() == 1 { v.remove(0) } else { Expr::Or(v) })
    }

    fn and(&mut self) -> Result<Expr, String> {
        let mut v = vec![self.unary()?];
        while self.peek() == Some("and") {
            self.pos += 1;
            v.push(self.unary()?);
        }
        Ok(if v.len() == 1 { v.remove(0) } else { Expr::And(v) })
    }

    fn unary(&mut self) -> Result<Expr, String> {
        match self.peek() {
            Some("not") => {
                self.pos += 1;
                Ok(Expr::Not(Box::new(self.unary()?)))
            }
            Some("(") => {
                self.pos += 1;
                let e = self.or()?;
                self.expect(")")?;
                Ok(e)
            }
            _ => self.atom(),
        }
    }

    fn list(&self, name: String) -> Result<String, String> {
        if self.scope.lists.contains(&name) { Ok(name) } else { Err(format!("\"{name}\" is not in `lists`")) }
    }

    /// `name` or `[a, b]`.
    fn lists(&mut self) -> Result<Vec<String>, String> {
        if self.peek() != Some("[") {
            let name = self.next().ok_or("expected a list name")?;
            return Ok(vec![self.list(name)?]);
        }
        self.pos += 1;
        let mut out = Vec::new();
        loop {
            let name = self.next().ok_or("expected a list name")?;
            out.push(self.list(name)?);
            match self.next().as_deref() {
                Some(",") => continue,
                Some("]") => return Ok(out),
                _ => return Err("expected \",\" or \"]\" in a list of lists".into()),
            }
        }
    }

    fn atom(&mut self) -> Result<Expr, String> {
        let word = self.next().ok_or("expected a condition")?;
        if word == "has" {
            let name = self.next().ok_or("expected a list name after \"has\"")?;
            return Ok(Expr::Has(self.list(name)?));
        }
        if word == "some" {
            let lists = self.lists()?;
            self.expect("starts_with")?;
            let prefix = self.next().ok_or("expected text after \"starts_with\"")?;
            return Ok(Expr::SomeStartsWith(lists, prefix));
        }
        if self.peek() == Some("in") {
            self.pos += 1;
            if !self.scope.values.contains(&word) {
                return Err(format!("\"{word}\" is not a capture of these routes"));
            }
            return Ok(Expr::In(word, self.lists()?));
        }
        if let Some(e) = self.scope.conditions.get(&word) {
            return Ok(e.clone());
        }
        if self.scope.flags.contains(&word) {
            return Ok(Expr::Flag(word));
        }
        if let Some((_, b)) = BUILTINS.iter().find(|(n, _)| *n == word) {
            return Ok(Expr::Builtin(*b));
        }
        Err(format!("unknown name \"{word}\" (not a flag, condition or built-in)"))
    }
}
