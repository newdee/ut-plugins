//! A pretend `journalctl` for the tests: `fake_journalctl --fake-dir DIR <journalctl's arguments>`.
//!
//! DIR/journal.json holds the records, each as `journalctl -o json` writes one (oldest first).
//! It answers `--field NAME` (the values, once each) and `-o json` with `--since @s`, `--until @s`,
//! `-p N`, `-u UNIT`, `--user-unit UNIT`, `-t IDENTIFIER`, `FIELD=value`, `-n N` and `-r`. DIR/only-own makes it say, as journalctl
//! does to a person outside its groups, that others' lines are not shown. Each call is added to
//! DIR/calls.jsonl.

use std::collections::BTreeSet;
use std::io::Write as _;
use std::path::PathBuf;

use serde_json::{Map, Value};

fn seconds(at: &str) -> f64 {
    at.trim_start_matches('@').parse().unwrap_or(0.0)
}

// A test's pretend program, read top to bottom as journalctl would act.
#[allow(clippy::cast_precision_loss, clippy::too_many_lines)]
fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (dir, args) = match args.split_first() {
        Some((flag, rest)) if flag == "--fake-dir" && !rest.is_empty() => {
            (PathBuf::from(&rest[0]), rest[1..].to_vec())
        }
        _ => {
            eprintln!("usage: fake_journalctl --fake-dir DIR ARGS…");
            std::process::exit(2);
        }
    };
    if let Ok(mut calls) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join("calls.jsonl"))
    {
        let _ = writeln!(
            calls,
            "{}",
            serde_json::to_string(&args).unwrap_or_default()
        );
    }
    let records: Vec<Map<String, Value>> = std::fs::read_to_string(dir.join("journal.json"))
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default();
    let value_after = |flag: &str| {
        args.iter()
            .position(|arg| arg == flag)
            .and_then(|at| args.get(at + 1))
            .cloned()
    };
    if dir.join("only-own").exists() {
        eprintln!("Hint: You are currently not seeing messages from other users and the system.");
        eprintln!("      Users in groups 'adm', 'systemd-journal' can see all messages.");
    }
    let text = |record: &Map<String, Value>, field: &str| {
        record
            .get(field)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned()
    };
    if let Some(field) = value_after("--field") {
        let values: BTreeSet<String> = records
            .iter()
            .map(|record| text(record, &field))
            .filter(|value| !value.is_empty())
            .collect();
        for value in values {
            println!("{value}");
        }
        return;
    }
    let since = value_after("--since").map(|at| seconds(&at) * 1e6);
    let until = value_after("--until").map(|at| seconds(&at) * 1e6);
    let priority: Option<u8> = value_after("-p").and_then(|p| p.parse().ok());
    let unit = value_after("-u");
    let identifier = value_after("-t");
    let user_unit = value_after("--user-unit");
    // Matches written as FIELD=value.
    let matches: Vec<(String, String)> = args
        .iter()
        .filter(|arg| arg.starts_with(|c: char| c == '_' || c.is_ascii_uppercase()))
        .filter_map(|arg| {
            arg.split_once('=')
                .map(|(field, value)| (field.to_owned(), value.to_owned()))
        })
        .collect();
    let most: usize = value_after("-n")
        .and_then(|n| n.parse().ok())
        .unwrap_or(usize::MAX);
    let mut kept: Vec<&Map<String, Value>> = records
        .iter()
        .filter(|record| {
            let micros: f64 = text(record, "__REALTIME_TIMESTAMP")
                .parse::<i64>()
                .unwrap_or(0) as f64;
            let level: u8 = text(record, "PRIORITY").parse().unwrap_or(6);
            since.is_none_or(|since| micros >= since)
                && until.is_none_or(|until| micros <= until)
                && priority.is_none_or(|most| level <= most)
                && unit
                    .as_ref()
                    .is_none_or(|unit| text(record, "_SYSTEMD_UNIT") == *unit)
                && identifier
                    .as_ref()
                    .is_none_or(|id| text(record, "SYSLOG_IDENTIFIER") == *id)
                && user_unit
                    .as_ref()
                    .is_none_or(|unit| text(record, "_SYSTEMD_USER_UNIT") == *unit)
                && matches
                    .iter()
                    .all(|(field, value)| text(record, field) == *value)
        })
        .collect();
    if args.iter().any(|arg| arg == "-r") {
        kept.reverse();
        kept.truncate(most);
    } else {
        let skip = kept.len().saturating_sub(most);
        kept.drain(..skip);
    }
    for record in kept {
        println!("{}", serde_json::to_string(record).unwrap_or_default());
    }
}
