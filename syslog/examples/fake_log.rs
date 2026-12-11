//! A pretend macOS `log` for the tests: `fake_log --fake-dir DIR show --style ndjson --start T
//! --end T [--info] [--predicate P]`.
//!
//! DIR/log.json holds the records, each as `log show --style ndjson` writes one (oldest first).
//! Of a predicate it knows what the plugin writes: `process == "x"` (several: any), `eventMessage
//! CONTAINS[c] "text"`, and `messageType == error` (errors and faults only). Without `--info`,
//! Info and Debug records are left out, as `log show` does. It ends with `{"count":…,"finished":1}`.
//! Each call is added to DIR/calls.jsonl.

use std::io::Write as _;
use std::path::PathBuf;

use chrono::TimeZone as _;
use serde_json::{Map, Value};

/// Each `"…"` after `key` in `predicate`, unquoted.
fn quoted_after(predicate: &str, key: &str) -> Vec<String> {
    let mut found = Vec::new();
    let mut rest = predicate;
    while let Some(at) = rest.find(key) {
        rest = &rest[at + key.len()..];
        let Some(open) = rest.find('"') else { break };
        let mut value = String::new();
        let mut chars = rest[open + 1..].char_indices();
        let mut end = rest.len();
        while let Some((at, c)) = chars.next() {
            match c {
                '\\' => {
                    if let Some((_, next)) = chars.next() {
                        value.push(next);
                    }
                }
                '"' => {
                    end = open + 1 + at + 1;
                    break;
                }
                other => value.push(other),
            }
        }
        found.push(value);
        rest = &rest[end.min(rest.len())..];
    }
    found
}

fn millis_of_local(text: &str) -> Option<i64> {
    let naive = chrono::NaiveDateTime::parse_from_str(text, "%Y-%m-%d %H:%M:%S").ok()?;
    chrono::Local
        .from_local_datetime(&naive)
        .single()
        .map(|at| at.timestamp_millis())
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (dir, args) = match args.split_first() {
        Some((flag, rest)) if flag == "--fake-dir" && !rest.is_empty() => {
            (PathBuf::from(&rest[0]), rest[1..].to_vec())
        }
        _ => {
            eprintln!("usage: fake_log --fake-dir DIR ARGS…");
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
    if args.first().map(String::as_str) != Some("show") {
        eprintln!("log: only show is pretended");
        std::process::exit(64);
    }
    let value_after = |flag: &str| {
        args.iter()
            .position(|arg| arg == flag)
            .and_then(|at| args.get(at + 1))
            .cloned()
    };
    let start = value_after("--start")
        .and_then(|at| millis_of_local(&at))
        .unwrap_or(i64::MIN);
    let end = value_after("--end")
        .and_then(|at| millis_of_local(&at))
        .unwrap_or(i64::MAX);
    let predicate = value_after("--predicate").unwrap_or_default();
    let info = args.iter().any(|arg| arg == "--info");
    let processes = quoted_after(&predicate, "process ==");
    let texts: Vec<String> = quoted_after(&predicate, "CONTAINS[c]")
        .iter()
        .map(|text| text.to_lowercase())
        .collect();
    let troubles_only = predicate.contains("messageType == error");
    let records: Vec<Map<String, Value>> = std::fs::read_to_string(dir.join("log.json"))
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default();
    let text = |record: &Map<String, Value>, field: &str| {
        record
            .get(field)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned()
    };
    let mut count = 0;
    for record in &records {
        let at =
            chrono::DateTime::parse_from_str(&text(record, "timestamp"), "%Y-%m-%d %H:%M:%S%.f%z")
                .map_or(0, |at| at.timestamp_millis());
        let kind = text(record, "messageType");
        let process = text(record, "processImagePath")
            .rsplit('/')
            .next()
            .unwrap_or_default()
            .to_owned();
        let kept = at >= start
            && at < end
            && (info || !matches!(kind.as_str(), "Info" | "Debug"))
            && (!troubles_only || matches!(kind.as_str(), "Error" | "Fault"))
            && (processes.is_empty() || processes.contains(&process))
            && texts
                .iter()
                .all(|needle| text(record, "eventMessage").to_lowercase().contains(needle));
        if kept {
            count += 1;
            println!("{}", serde_json::to_string(record).unwrap_or_default());
        }
    }
    println!("{{\"count\":{count},\"finished\":1}}");
}
