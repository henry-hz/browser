//! A site file's own `tests:` cases, checked against its rules (`make site-check`
//! and `cargo test`). The live part, in a real browser, is in the shell.

use super::{CaseDef, SiteSet};
use crate::config::{Policy, PolicyError};
use crate::decide::{FrameKind, Verdict};
use std::sync::Arc;

/// `allow`, `deny` or `check`.
pub fn verdict_word(v: &Verdict) -> &'static str {
    match v {
        Verdict::Allow => "allow",
        Verdict::Deny(_) => "deny",
        Verdict::CheckVideo(_) | Verdict::CheckChannel(_) => "check",
    }
}

/// The policy a site's test cases run with.
pub fn test_policy(set: &Arc<SiteSet>, site: &str) -> Result<Policy, PolicyError> {
    let tests = set.site(site).and_then(|s| s.tests.as_ref()).ok_or_else(|| PolicyError(format!("{site}: no tests")))?;
    Policy::parse(&tests.policy.to_string(), set.clone())
        .map_err(|e| PolicyError(format!("{site}: tests.policy: {e}")))
}

pub struct Outcome {
    pub case: CaseDef,
    pub got: Verdict,
    pub ok: bool,
}

/// Every case of `site`, decided by its rules.
pub fn offline(set: &Arc<SiteSet>, site: &str) -> Result<Vec<Outcome>, PolicyError> {
    let policy = test_policy(set, site)?;
    let cases = set.site(site).and_then(|s| s.tests.as_ref()).map(|t| t.cases.clone()).unwrap_or_default();
    Ok(cases
        .into_iter()
        .map(|case| {
            let got = policy.evaluate(&case.url, FrameKind::Main);
            let ok = verdict_word(&got) == case.expect;
            Outcome { case, got, ok }
        })
        .collect())
}
