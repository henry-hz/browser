//! The site file format, as written in YAML. `super::compile` turns it into a
//! checked [`super::Site`].

use serde::Deserialize;
use std::collections::BTreeMap;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SiteFile {
    pub site: String,
    pub hosts: Vec<String>,
    /// Top-level policy.json key with this site's settings (only "youtube");
    /// otherwise they are in policy.json "sites" → this site's name.
    #[serde(default)]
    pub settings: Option<String>,
    #[serde(default)]
    pub flags: Vec<String>,
    #[serde(default)]
    pub lists: Vec<String>,
    /// Ordered: a condition may use the ones above it.
    #[serde(default)]
    pub conditions: serde_norway::Mapping,
    #[serde(default)]
    pub captures: BTreeMap<String, CaptureDef>,
    /// Ordered: the first route that matches wins.
    #[serde(default)]
    pub routes: serde_norway::Mapping,
    #[serde(default)]
    pub rules: Vec<RuleDef>,
    pub otherwise: String,
    #[serde(default)]
    pub lookups: BTreeMap<String, LookupDef>,
    #[serde(default)]
    pub page: PageDef,
    #[serde(default)]
    pub tests: Option<TestsDef>,
}

#[derive(Debug, Deserialize)]
#[serde(untagged)]
pub enum CaptureDef {
    Pattern(String),
    Full {
        pattern: String,
        #[serde(default)]
        lowercase: bool,
    },
}

#[derive(Debug, Default, Deserialize)]
#[serde(untagged)]
pub enum OneOrMany {
    #[default]
    None,
    One(String),
    Many(Vec<String>),
}

impl OneOrMany {
    pub fn to_vec(&self) -> Vec<String> {
        match self {
            OneOrMany::None => Vec::new(),
            OneOrMany::One(s) => vec![s.clone()],
            OneOrMany::Many(v) => v.clone(),
        }
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RuleDef {
    #[serde(default)]
    pub hosts: Vec<String>,
    #[serde(default)]
    pub route: OneOrMany,
    #[serde(default)]
    pub when: Option<String>,
    #[serde(default)]
    pub allow: Option<bool>,
    #[serde(default)]
    pub deny: Option<String>,
    #[serde(default)]
    pub check: Option<String>,
    #[serde(default)]
    pub follow: Option<String>,
    #[serde(default)]
    pub websites: Option<bool>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LookupDef {
    pub provider: String,
    pub key: String,
    pub allow_if: String,
    pub deny: String,
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PageDef {
    #[serde(default)]
    pub skip_hosts: Vec<String>,
    #[serde(default)]
    pub scripts: Vec<ScriptDef>,
    #[serde(default)]
    pub hide: Vec<HideDef>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScriptDef {
    #[serde(rename = "use")]
    pub name: String,
    #[serde(default)]
    pub when: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HideDef {
    #[serde(default)]
    pub when: Option<String>,
    pub css: Vec<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TestsDef {
    /// A policy.json, as YAML.
    pub policy: serde_json::Value,
    pub cases: Vec<CaseDef>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CaseDef {
    pub url: String,
    /// allow, deny or check.
    pub expect: String,
    /// allow or deny: the outcome in a real browser.
    #[serde(default)]
    pub live: Option<String>,
    /// CSS selectors that must match something on the loaded page.
    #[serde(default)]
    pub finds: Vec<String>,
}
