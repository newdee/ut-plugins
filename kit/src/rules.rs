//! The colors numbers take by their value (UnifyTerm 0.26's `rules`, plan 20.1), the same in every
//! plugin of this repository (the person's choice, 2026-12-04 and 05):
//!
//! - The whole machine's CPU share is yellow from 60 % and red from 85 %; a memory share yellow
//!   from 80 % and red from 90 %.
//! - A row's CPU (a process's, a container's) is a share of the whole machine too, where one core
//!   is a small part (3.1 % of 32 cores): it is red from [`ROW_CPU_RED`], the line procs also
//!   draws a row red at, tags "high CPU" and keeps as busy.
//! - Bytes take none: the same number of gigabytes means another thing on another machine.
//!
//! Below the first step a number keeps the plain text color (no `base`).
//!
//! And a table's `trend` cell (plan 20.2): the last minute of a row's CPU, from what the plugin
//! keeps (UnifyTerm keeps nothing of a table's rows).

use serde_json::{Value, json};

use crate::series::History;

/// The rule of a CPU share (0 to 1), by this name in the manifest.
pub const CPU: &str = "cpu";
/// The rule of a memory share (0 to 1).
pub const MEMORY: &str = "memory";
/// The rule of a row's CPU share (0 to 1 of the whole machine).
pub const ROW_CPU: &str = "row_cpu";
/// A row's CPU share from which it is red.
pub const ROW_CPU_RED: f64 = 0.10;
const CPU_YELLOW: f64 = 0.6;
const CPU_RED: f64 = 0.85;
const MEMORY_YELLOW: f64 = 0.8;
const MEMORY_RED: f64 = 0.9;
/// How far back a `trend` cell looks, milliseconds.
pub const TREND_SPAN: i64 = 60_000;
/// The most numbers UnifyTerm draws in a `trend` cell.
pub const TREND_MOST: usize = 120;
/// A `trend` cell's numbers are rounded to millionths: a line 14 pixels high shows no more, and a
/// share written whole (`0.0031250000000000002`) is 21 bytes where `0.003125` is 8. Each row has
/// up to 31 of them, sent with every read of the table.
const TREND_SCALE: f64 = 1_000_000.0;

fn steps(yellow: f64, red: f64) -> Value {
    json!({"steps": [{"from": yellow, "color": "yellow"}, {"from": red, "color": "red"}]})
}

/// The manifest's `rules` of the names given (each [`CPU`], [`MEMORY`] or [`ROW_CPU`]; another is
/// left out).
#[must_use]
pub fn of(names: &[&str]) -> Value {
    let mut rules = serde_json::Map::new();
    for name in names {
        let rule = match *name {
            CPU => steps(CPU_YELLOW, CPU_RED),
            MEMORY => steps(MEMORY_YELLOW, MEMORY_RED),
            ROW_CPU => json!({"steps": [{"from": ROW_CPU_RED, "color": "red"}]}),
            _ => continue,
        };
        rules.insert((*name).to_owned(), rule);
    }
    Value::Object(rules)
}

/// A `trend` cell: the last [`TREND_SPAN`] of `history` back from `now` (milliseconds), at most
/// [`TREND_MOST`] numbers.
#[must_use]
pub fn trend(history: &History, now: i64) -> Value {
    let numbers: Vec<f64> = history
        .recent(now, TREND_SPAN, TREND_MOST)
        .into_iter()
        .map(|number| (number * TREND_SCALE).round() / TREND_SCALE)
        .collect();
    json!(numbers)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_rules_are_the_person_s_steps_by_name() {
        assert_eq!(
            of(&[CPU, MEMORY, ROW_CPU, "disk"]),
            json!({
                "cpu": {"steps": [{"from": 0.6, "color": "yellow"}, {"from": 0.85, "color": "red"}]},
                "memory": {"steps": [{"from": 0.8, "color": "yellow"}, {"from": 0.9, "color": "red"}]},
                "row_cpu": {"steps": [{"from": 0.1, "color": "red"}]}
            })
        );
        assert_eq!(of(&[CPU]).as_object().map(serde_json::Map::len), Some(1));
    }

    #[test]
    fn a_trend_cell_is_the_last_minute() {
        let mut history = History::new(3_600_000);
        for second in 0..200 {
            history.push(
                second * 1_000,
                f64::from(u8::try_from(second % 100).unwrap_or(0)),
            );
        }
        assert_eq!(trend(&history, 300_000), json!([]), "stopped long ago");
        let mut share = History::new(60_000);
        share.push(1, 0.1 / 32.0);
        share.push(2, 1.0 / 3.0);
        assert_eq!(
            trend(&share, 2).to_string(),
            "[0.003125,0.333333]",
            "to millionths"
        );
        let cell = trend(&history, 199_000);
        let numbers = cell.as_array().map(Vec::len);
        assert_eq!(numbers, Some(61), "199 s back to 139 s, both kept");
        assert_eq!(cell[60], 99.0);
    }
}
