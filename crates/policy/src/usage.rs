//! Daily screen-time accounting. Pure data; the shell supplies the local date and
//! decides when time counts (window focused).

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Usage {
    /// Local date, `YYYY-MM-DD`.
    pub date: String,
    pub seconds: u64,
    /// Seconds per host, for the parent's statistics.
    #[serde(default)]
    pub per_host: BTreeMap<String, u64>,
}

impl Usage {
    /// Start a fresh day if `today` differs from the stored date.
    pub fn roll(&mut self, today: &str) {
        if self.date != today {
            *self = Usage { date: today.to_string(), ..Default::default() };
        }
    }

    pub fn add(&mut self, today: &str, seconds: u64, host: Option<&str>) {
        self.roll(today);
        self.seconds = self.seconds.saturating_add(seconds);
        if let Some(h) = host.filter(|h| !h.is_empty()) {
            *self.per_host.entry(h.to_string()).or_default() += seconds;
        }
    }

    /// Seconds left today, or `None` when there is no limit.
    pub fn remaining(&self, today: &str, limit_minutes: Option<u32>) -> Option<u64> {
        let limit = u64::from(limit_minutes?) * 60;
        let used = if self.date == today { self.seconds } else { 0 };
        Some(limit.saturating_sub(used))
    }

    pub fn exhausted(&self, today: &str, limit_minutes: Option<u32>) -> bool {
        self.remaining(today, limit_minutes) == Some(0)
    }
}
