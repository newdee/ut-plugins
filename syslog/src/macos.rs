//! macOS's unified log, read with `log show --style ndjson` (one record a line, oldest first,
//! then `{"count":…,"finished":1}`). Its output is large: it is read as it comes and only the
//! newest lines asked for are kept.

use std::collections::{BTreeMap, VecDeque};
use std::time::{Duration, Instant};

use anyhow::{Result, bail};
use serde_json::{Map, Value, json};
use ut_logwin::{Hit, Level};
use ut_plugin_kit::command::{Printed, Program};

use crate::model::{
    Ask, LINES_MOST, Read, SOURCES_MOST, Source, System, TROUBLES_MOST, capped_message,
};

/// Errors and faults only: macOS has no warning level.
const TROUBLES: &str = "(messageType == error OR messageType == fault)";
/// The fields a line's details keep.
const KEPT: [&str; 8] = [
    "subsystem",
    "category",
    "processImagePath",
    "processID",
    "senderImagePath",
    "messageType",
    "threadID",
    "activityIdentifier",
];

pub struct MacLog {
    pub log: Program,
    /// What a search says when `log show` ran out of time and found nothing.
    pub too_long: &'static str,
}

/// `text` inside a predicate's double quotes.
fn quoted(text: &str) -> String {
    format!("\"{}\"", text.replace('\\', "\\\\").replace('"', "\\\""))
}

/// `millis` as `log show` takes a time: this machine's, to the second.
fn local(millis: i64) -> String {
    chrono::DateTime::from_timestamp_millis(millis)
        .map(|at| {
            at.with_timezone(&chrono::Local)
                .format("%Y-%m-%d %H:%M:%S")
                .to_string()
        })
        .unwrap_or_default()
}

/// A record of `log show --style ndjson` as a line: its time, level (`messageType`), source (its
/// process's name) and message.
#[must_use]
pub fn hit_of(record: &Map<String, Value>) -> Option<Hit> {
    let stamp = record.get("timestamp")?.as_str()?;
    let time = chrono::DateTime::parse_from_str(stamp, "%Y-%m-%d %H:%M:%S%.f%z")
        .ok()?
        .timestamp_millis();
    let level = match record
        .get("messageType")
        .and_then(Value::as_str)
        .unwrap_or_default()
    {
        "Fault" | "Error" => Some(Level::Error),
        "Default" | "Info" => Some(Level::Info),
        "Debug" => Some(Level::Debug),
        _ => None,
    };
    let path = record
        .get("processImagePath")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let source = path.rsplit('/').next().unwrap_or(path).to_owned();
    let trace = record
        .get("traceID")
        .map(ToString::to_string)
        .unwrap_or_default();
    let mach = record
        .get("machTimestamp")
        .map(ToString::to_string)
        .unwrap_or_default();
    let fields: Map<String, Value> = KEPT
        .iter()
        .filter_map(|key| {
            record
                .get(*key)
                .filter(|value| !value.is_null())
                .map(|value| ((*key).to_owned(), value.clone()))
        })
        .collect();
    Some(Hit {
        id: format!("{mach}:{trace}"),
        time,
        level,
        source,
        source_field: "process".to_owned(),
        message: capped_message(
            record
                .get("eventMessage")
                .and_then(Value::as_str)
                .unwrap_or_default(),
        ),
        origin: "log".to_owned(),
        fields: json!(fields),
    })
}

impl MacLog {
    /// Runs `log show` with `predicate` from `from` to `to`, keeping the newest `most` lines `keep`
    /// keeps; whether it read to the end by `until`.
    fn show(
        &self,
        predicate: &str,
        (from, to): (i64, i64),
        info: bool,
        most: usize,
        keep: impl Fn(&Hit) -> bool,
        until: Instant,
    ) -> Result<(Vec<Hit>, bool)> {
        // `--end` is to the second: the second `to` is in is read whole, then cut here.
        let (start, end) = (local(from), local(to + 1000));
        let mut args = vec![
            "show", "--style", "ndjson", "--start", &start, "--end", &end,
        ];
        if info {
            args.push("--info");
        }
        if !predicate.is_empty() {
            args.extend(["--predicate", predicate]);
        }
        let following = self.log.follow(&args, &[])?;
        let mut kept: VecDeque<Hit> = VecDeque::new();
        let mut said = String::new();
        let finished = loop {
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                following.stop();
                break false;
            }
            match following
                .lines
                .recv_timeout(left.min(Duration::from_millis(200)))
            {
                Ok(Printed::Out(line)) => {
                    let Ok(record) = serde_json::from_str::<Map<String, Value>>(&line) else {
                        continue;
                    };
                    if let Some(hit) = hit_of(&record)
                        .filter(|hit| hit.time >= from && hit.time <= to && keep(hit))
                    {
                        kept.push_back(hit);
                        if kept.len() > most {
                            kept.pop_front();
                        }
                    }
                }
                Ok(Printed::Err(line)) => {
                    if said.len() < 2000 {
                        said.push_str(line.trim());
                        said.push(' ');
                    }
                }
                Ok(Printed::Ended(code)) => {
                    if code != Some(0) && kept.is_empty() {
                        bail!(
                            "log: {}",
                            if said.trim().is_empty() {
                                "failed"
                            } else {
                                said.trim()
                            }
                        );
                    }
                    break true;
                }
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break true,
            }
        };
        Ok((kept.into_iter().rev().collect(), finished))
    }
}

impl System for MacLog {
    fn hours(&self) -> u32 {
        1
    }

    fn read(&self, since: i64, until: Instant) -> Result<Read> {
        let now = chrono::Utc::now().timestamp_millis();
        let (troubles, finished) = self.show(
            TROUBLES,
            (since, now),
            false,
            TROUBLES_MOST,
            |_| true,
            until,
        )?;
        let mut processes: BTreeMap<String, ()> = BTreeMap::new();
        for hit in &troubles {
            if !hit.source.is_empty() {
                processes.insert(hit.source.clone(), ());
            }
        }
        let cut = !finished || troubles.len() >= TROUBLES_MOST || processes.len() > SOURCES_MOST;
        Ok(Read {
            sources: processes
                .into_keys()
                .take(SOURCES_MOST)
                .map(|id| Source {
                    id,
                    kind: "process",
                    ..Source::default()
                })
                .collect(),
            troubles,
            cut,
            note: None,
        })
    }

    fn lines(&self, ask: &Ask, until: Instant) -> Result<Vec<Hit>> {
        let mut parts = Vec::new();
        if !ask.sources.is_empty() {
            let processes: Vec<String> = ask
                .sources
                .iter()
                .map(|source| format!("process == {}", quoted(&source.id)))
                .collect();
            parts.push(format!("({})", processes.join(" OR ")));
        }
        if !ask.text.is_empty() {
            parts.push(format!("eventMessage CONTAINS[c] {}", quoted(&ask.text)));
        }
        if matches!(ask.least, Some(Level::Error | Level::Warn)) {
            parts.push(TROUBLES.to_owned());
        }
        let info = ask.least.is_none_or(|least| least <= Level::Info);
        let (hits, finished) = self.show(
            &parts.join(" AND "),
            (ask.from, ask.to),
            info,
            ask.most.clamp(1, LINES_MOST),
            |hit| ask.keeps(hit),
            until,
        )?;
        if !finished && hits.is_empty() {
            bail!("{}", self.too_long);
        }
        Ok(hits)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_record_is_read_as_log_show_writes_it() {
        let record: Map<String, Value> = serde_json::from_str(
            r#"{"messageType":"Fault","subsystem":"com.example.madeup","category":"net",
                "processImagePath":"\/usr\/libexec\/madeupd","timestamp":"2026-12-11 09:41:14.433620+0800",
                "machTimestamp":26921309103356,"traceID":35223275936354308,"processID":395,
                "eventMessage":"it failed","backtrace":{"frames":[]}}"#,
        )
        .expect("JSON");
        let hit = hit_of(&record).expect("a line");
        assert_eq!(hit.time, 1_796_953_274_433);
        assert_eq!(
            (hit.level, hit.source.as_str(), hit.message.as_str()),
            (Some(Level::Error), "madeupd", "it failed")
        );
        assert_eq!(hit.fields["subsystem"], "com.example.madeup");
        assert!(hit.fields.get("backtrace").is_none());
        let trailer: Map<String, Value> =
            serde_json::from_str(r#"{"count":40912,"finished":1}"#).expect("JSON");
        assert!(hit_of(&trailer).is_none(), "the trailer is no line");
        assert_eq!(quoted(r#"a "b" \c"#), r#""a \"b\" \\c""#);
    }
}
