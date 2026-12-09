use std::fmt::Write as _;

use crate::pipeline::Outcome;

/// Totals for one run. Per-track detail lives in the track list (`manifest.rs`).
#[derive(Debug, Default)]
pub struct Report {
    pub uploaded: usize,
    /// Of `uploaded`, how many came from local copies.
    pub reused: usize,
    pub bytes: u64,
    pub already_stored: usize,
    pub not_found: usize,
    pub failed: usize,
    /// Queued tracks dropped by an interrupt.
    pub cancelled: usize,
}

impl Report {
    pub fn record(&mut self, outcome: &Outcome) {
        match outcome {
            Outcome::Uploaded { bytes, reused, .. } => {
                self.uploaded += 1;
                self.reused += usize::from(*reused);
                self.bytes += bytes;
            }
            Outcome::AlreadyStored => self.already_stored += 1,
            Outcome::NotFound => self.not_found += 1,
            Outcome::Failed(_) => self.failed += 1,
        }
    }

    pub fn processed(&self) -> usize {
        self.uploaded + self.already_stored + self.not_found + self.failed
    }

    pub fn summary(&self) -> String {
        let mut s = format!(
            "saved {} ({}, {} from local copies), already stored {}, not found {}, failed {}",
            self.uploaded,
            megabytes(self.bytes),
            self.reused,
            self.already_stored,
            self.not_found,
            self.failed,
        );
        if self.cancelled > 0 {
            let _ = write!(s, ", cancelled {}", self.cancelled);
        }
        s
    }
}

pub fn megabytes(bytes: u64) -> String {
    format!("{:.1} MB", bytes as f64 / 1_000_000.0)
}
