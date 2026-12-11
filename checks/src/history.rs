//! What is kept between runs, in the plugin's folder: each check's outcomes of the last 24 hours
//! and its last changes of state, the certificates and domains read, and which notices were
//! given.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::domains::{Bootstrap, Domain};
use crate::probe::Outcome;
use crate::tls::Chain;

pub const FILE: &str = "history.json";
/// The outcomes kept: a day.
pub const KEPT_MS: i64 = 24 * 60 * 60 * 1000;
/// The most points a check keeps (one a minute for a day).
pub const POINTS_MOST: usize = 1440;
/// The changes of state a check keeps.
pub const CHANGES_MOST: usize = 10;

/// One check run, as the chart and "up 24 h" read it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Point {
    pub at: i64,
    pub up: bool,
    pub millis: Option<u64>,
}

/// It went down, or came up again.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Change {
    pub at: i64,
    pub up: bool,
}

/// What is kept of a check.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Kept {
    pub points: Vec<Point>,
    pub changes: Vec<Change>,
    pub last: Option<Outcome>,
    /// Downs in a row.
    pub downs: u32,
    /// The person was told it is down, and not yet that it is up.
    pub told_down: bool,
}

impl Kept {
    /// Takes in `outcome`; the notice it calls for: `Some(false)` down (twice in a row),
    /// `Some(true)` up again.
    pub fn take(&mut self, outcome: Outcome) -> Option<bool> {
        let at = outcome.at;
        let up = outcome.up;
        let was = self.last.as_ref().map(|last| last.up);
        // A change: to the other state, or down at the first run (down since then).
        if was.map_or(!up, |was| was != up) {
            self.changes.push(Change { at, up });
            let over = self.changes.len().saturating_sub(CHANGES_MOST);
            self.changes.drain(..over);
        }
        self.points.push(Point {
            at,
            up,
            millis: outcome.millis,
        });
        self.points.retain(|point| point.at > at - KEPT_MS);
        let over = self.points.len().saturating_sub(POINTS_MOST);
        self.points.drain(..over);
        self.last = Some(outcome);
        if up {
            self.downs = 0;
            if self.told_down {
                self.told_down = false;
                return Some(true);
            }
            return None;
        }
        self.downs += 1;
        if self.downs >= 2 && !self.told_down {
            self.told_down = true;
            return Some(false);
        }
        None
    }

    /// Its points and changes within their bounds, the latest kept (a file edited by hand).
    pub fn bound(&mut self) {
        self.points.sort_by_key(|point| point.at);
        let over = self.points.len().saturating_sub(POINTS_MOST);
        self.points.drain(..over);
        self.changes.sort_by_key(|change| change.at);
        let over = self.changes.len().saturating_sub(CHANGES_MOST);
        self.changes.drain(..over);
    }

    /// The share of the last day's runs that were up; none before the first.
    #[must_use]
    pub fn up_share(&self, now: i64) -> Option<f64> {
        let within: Vec<&Point> = self
            .points
            .iter()
            .filter(|point| point.at > now - KEPT_MS)
            .collect();
        if within.is_empty() {
            return None;
        }
        let up = within.iter().filter(|point| point.up).count();
        #[allow(clippy::cast_precision_loss)]
        Some(up as f64 / within.len() as f64)
    }
}

/// A certificate chain as last read, and when.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Served {
    pub at: i64,
    pub chain: Chain,
}

/// A domain as last read (or the reason it could not be), and when.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Registration {
    pub at: i64,
    pub domain: Option<Domain>,
    pub error: Option<String>,
}

/// Everything kept.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct History {
    /// By check name.
    pub checks: BTreeMap<String, Kept>,
    /// By `host:port`.
    pub certificates: BTreeMap<String, Served>,
    /// By registrable domain.
    pub domains: BTreeMap<String, Registration>,
    pub bootstrap: Bootstrap,
    /// The notices of days left given: `cert␟host:port␟notAfter␟30`, `domain␟example.com␟ends␟7`.
    pub told: BTreeSet<String>,
}

/// The thresholds of days left a notice is given at.
pub const THRESHOLDS: [i64; 3] = [30, 7, 1];

/// The threshold `days` has passed that was not told yet under `key`, marking it told. Passing
/// several at once tells only the lowest.
pub fn passed(told: &mut BTreeSet<String>, key: &str, days: i64) -> Option<i64> {
    let mut found = None;
    for threshold in THRESHOLDS {
        if days <= threshold && told.insert(format!("{key}\u{1f}{threshold}")) {
            found = Some(threshold);
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    fn outcome(at: i64, up: bool) -> Outcome {
        Outcome {
            at,
            up,
            millis: up.then_some(40),
            ..Outcome::default()
        }
    }

    #[test]
    fn a_check_is_told_down_twice_in_a_row_and_up_once_again() {
        let mut kept = Kept::default();
        assert_eq!(kept.take(outcome(1, true)), None);
        assert_eq!(kept.take(outcome(2, false)), None, "once is not yet down");
        assert_eq!(kept.take(outcome(3, false)), Some(false));
        assert_eq!(kept.take(outcome(4, false)), None, "told once");
        assert_eq!(kept.take(outcome(5, true)), Some(true));
        assert_eq!(kept.take(outcome(6, false)), None);
        assert_eq!(
            kept.take(outcome(7, true)),
            None,
            "a single down was never told"
        );
        assert_eq!(
            kept.changes
                .iter()
                .map(|change| (change.at, change.up))
                .collect::<Vec<_>>(),
            [(2, false), (5, true), (6, false), (7, true)]
        );
        assert_eq!(kept.up_share(7), Some(3.0 / 7.0), "up at 1, 5 and 7");
        let mut first = Kept::default();
        first.take(outcome(1, false));
        first.take(outcome(2, true));
        assert_eq!(
            first
                .changes
                .iter()
                .map(|change| (change.at, change.up))
                .collect::<Vec<_>>(),
            [(1, false), (2, true)],
            "down since the first run"
        );
    }

    #[test]
    fn a_day_of_points_is_kept() {
        let mut kept = Kept::default();
        for minute in 0..2000_i64 {
            kept.take(outcome(minute * 60_000, true));
        }
        assert_eq!(kept.points.len(), POINTS_MOST);
        assert_eq!(
            kept.points[0].at,
            560 * 60_000,
            "the first minute within a day of the last"
        );
    }

    #[test]
    fn each_threshold_is_told_once_the_lowest_passed() {
        let mut told = BTreeSet::new();
        assert_eq!(passed(&mut told, "cert", 45), None);
        assert_eq!(passed(&mut told, "cert", 29), Some(30));
        assert_eq!(passed(&mut told, "cert", 20), None);
        assert_eq!(
            passed(&mut told, "cert", 0),
            Some(1),
            "7 and 1 passed at once: 1 told"
        );
        assert_eq!(passed(&mut told, "cert", 0), None);
        assert_eq!(passed(&mut told, "other", 3), Some(7));
    }
}
