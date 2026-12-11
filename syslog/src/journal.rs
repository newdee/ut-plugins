//! Linux's journal, read with `journalctl -o json` (one record a line) and `systemctl show`.

use std::collections::BTreeSet;
use std::time::{Duration, Instant};

use anyhow::{Result, bail};
use serde_json::{Map, Value};
use ut_logwin::{Hit, Level};
use ut_plugin_kit::command::Program;

use crate::model::{
    Ask, LINES_MOST, Read, SOURCES_MOST, Source, System, TROUBLES_MOST, capped_message, newest,
};

/// What `journalctl` says when the person may read only their own lines.
const NOT_ALL: &str = "not seeing messages from other users";
/// The unit kinds listed as sources (sessions, mounts and slices are not).
const LISTED: [&str; 3] = [".service", ".socket", ".timer"];
/// The fields a line's source is taken from, the first a record has, and the kind of source each
/// makes, listed in this order: system units, user units, identifiers, commands.
const FIELDS: [(&str, &str); 4] = [
    ("_SYSTEMD_UNIT", "unit"),
    ("_SYSTEMD_USER_UNIT", "user unit"),
    ("SYSLOG_IDENTIFIER", "identifier"),
    ("_COMM", "command"),
];

pub struct Journal {
    pub journalctl: Program,
    /// None: not on this machine; a unit's details lack its state then.
    pub systemctl: Option<Program>,
    /// What the window says when the journal is only the person's own.
    pub only_own: &'static str,
}

/// `millis` as `journalctl` takes a time: `@seconds.micros`.
fn at(millis: i64) -> String {
    format!(
        "@{}.{:06}",
        millis.div_euclid(1000),
        millis.rem_euclid(1000) * 1000
    )
}

/// A field as text: the journal writes text that is not UTF-8 as a list of bytes.
fn text_of(value: &Value) -> Option<String> {
    match value {
        Value::String(text) => Some(text.clone()),
        Value::Array(bytes) => {
            let bytes: Vec<u8> = bytes
                .iter()
                .filter_map(Value::as_u64)
                .filter_map(|byte| u8::try_from(byte).ok())
                .collect();
            Some(String::from_utf8_lossy(&bytes).into_owned())
        }
        _ => None,
    }
}

/// A journal record as a line: its time, level (from `PRIORITY`), source (its unit, else its
/// identifier, else its command) and message; the fields the journal keeps for itself (`__…`)
/// left out.
#[must_use]
pub fn hit_of(record: &Map<String, Value>) -> Option<Hit> {
    let micros: i64 = record
        .get("__REALTIME_TIMESTAMP")
        .and_then(text_of)?
        .parse()
        .ok()?;
    let level = record
        .get("PRIORITY")
        .and_then(text_of)
        .and_then(|priority| priority.parse::<u8>().ok())
        .map(|priority| match priority {
            0..=3 => Level::Error,
            4 => Level::Warn,
            5 | 6 => Level::Info,
            _ => Level::Debug,
        });
    let (source_field, source) = FIELDS
        .iter()
        .find_map(|(field, _)| {
            record
                .get(*field)
                .and_then(text_of)
                .filter(|text| !text.is_empty())
                .map(|text| ((*field).to_owned(), text))
        })
        .unwrap_or_default();
    let message = record.get("MESSAGE").and_then(text_of).unwrap_or_default();
    let id = record
        .get("__CURSOR")
        .and_then(text_of)
        .unwrap_or_else(|| format!("{micros}:{source}"));
    let fields: Map<String, Value> = record
        .iter()
        .filter(|(key, _)| !key.starts_with("__"))
        .map(|(key, value)| {
            (
                key.clone(),
                text_of(value).map_or_else(|| value.clone(), Value::String),
            )
        })
        .collect();
    Some(Hit {
        id,
        time: micros / 1000,
        level,
        source,
        source_field,
        message: capped_message(&message),
        origin: "journal".to_owned(),
        fields: ut_logwin::hit::capped(&Value::Object(fields)),
    })
}

/// The lines of `journalctl -o json`'s output that are records.
fn hits_of(out: &str) -> Vec<Hit> {
    out.lines()
        .filter_map(|line| serde_json::from_str::<Map<String, Value>>(line).ok())
        .filter_map(|record| hit_of(&record))
        .collect()
}

/// At most [`SOURCES_MOST`] of `names` (ranked), those with errors or warnings first: a journal
/// keeps every unit it ever saw (each `systemd-run` makes one), and a quiet one is the one to leave
/// out. In their rank's order again.
fn kept(names: BTreeSet<(u8, String)>, troubles: &[Hit]) -> BTreeSet<(u8, String)> {
    if names.len() <= SOURCES_MOST {
        return names;
    }
    let failing: BTreeSet<&str> = troubles.iter().map(|hit| hit.source.as_str()).collect();
    let (loud, quiet): (Vec<_>, Vec<_>) = names
        .into_iter()
        .partition(|(_, name)| failing.contains(name.as_str()));
    loud.into_iter().chain(quiet).take(SOURCES_MOST).collect()
}

impl Journal {
    fn run(&self, args: &[&str], until: Instant) -> Result<(String, String)> {
        let within = until
            .saturating_duration_since(Instant::now())
            .max(Duration::from_millis(100));
        let output = self
            .journalctl
            .run(args, None, &[("SYSTEMD_COLORS", "0")], within)?;
        if !output.succeeded {
            let said = output.err.trim();
            bail!(
                "journalctl: {}",
                if said.is_empty() { "failed" } else { said }
            );
        }
        Ok((output.out, output.err))
    }

    /// The lines of one source (or all, `source` none).
    fn lines_of(&self, source: Option<&Source>, ask: &Ask, until: Instant) -> Result<Vec<Hit>> {
        let most = ask.most.clamp(1, LINES_MOST);
        // A text is looked for here: `--grep` needs a journalctl built with it. More lines are
        // read then, to find enough.
        let read = if ask.text.is_empty() {
            most
        } else {
            TROUBLES_MOST
        };
        let (since, until_at, count) = (at(ask.from), at(ask.to), read.to_string());
        let mut args = vec![
            "-o",
            "json",
            "--no-pager",
            "-r",
            "--since",
            &since,
            "--until",
            &until_at,
            "-n",
            &count,
        ];
        let priority;
        if let Some(least) = ask.least {
            priority = match least {
                Level::Error => "3",
                Level::Warn => "4",
                Level::Info => "6",
                Level::Debug | Level::Trace => "7",
            };
            args.extend(["-p", priority]);
        }
        let command;
        if let Some(source) = source {
            // Each kind matched by its own field; a source not listed (named in a search) is a
            // unit when it is written as one, else an identifier.
            let kind = match source.kind {
                "" if LISTED
                    .iter()
                    .chain(&[".scope", ".mount", ".slice"])
                    .any(|end| source.id.ends_with(end)) =>
                {
                    "unit"
                }
                "" => "identifier",
                kind => kind,
            };
            match kind {
                "unit" => args.extend(["-u", source.id.as_str()]),
                "user unit" => args.extend(["--user-unit", source.id.as_str()]),
                "command" => {
                    command = format!("_COMM={}", source.id);
                    args.push(&command);
                }
                _ => args.extend(["-t", source.id.as_str()]),
            }
        }
        let (out, _) = self.run(&args, until)?;
        let mut hits: Vec<Hit> = hits_of(&out)
            .into_iter()
            .filter(|hit| ask.keeps(hit))
            .collect();
        hits.truncate(most);
        Ok(hits)
    }
}

impl System for Journal {
    fn read(&self, since: i64, until: Instant) -> Result<Read> {
        let count = TROUBLES_MOST.to_string();
        let since_at = at(since);
        let (out, err) = self.run(
            &[
                "-o",
                "json",
                "--no-pager",
                "-r",
                "-p",
                "4",
                "--since",
                &since_at,
                "-n",
                &count,
            ],
            until,
        )?;
        let troubles = hits_of(&out);
        let (units, _) = self.run(&["--field", "_SYSTEMD_UNIT", "--no-pager"], until)?;
        let mut names: BTreeSet<(u8, String)> = units
            .lines()
            .map(str::trim)
            .filter(|unit| LISTED.iter().any(|end| unit.ends_with(end)))
            .map(|unit| (0, unit.to_owned()))
            .collect();
        for hit in &troubles {
            let rank = FIELDS
                .iter()
                .position(|(field, _)| *field == hit.source_field);
            if let Some(rank) = rank
                && !hit.source.is_empty()
                && !names.iter().any(|(_, name)| *name == hit.source)
            {
                names.insert((u8::try_from(rank).unwrap_or(u8::MAX), hit.source.clone()));
            }
        }
        let cut = troubles.len() >= TROUBLES_MOST || names.len() > SOURCES_MOST;
        let sources = kept(names, &troubles)
            .into_iter()
            .map(|(rank, id)| Source {
                id,
                kind: FIELDS
                    .get(usize::from(rank))
                    .map_or("identifier", |(_, kind)| kind),
                ..Source::default()
            })
            .collect();
        Ok(Read {
            sources,
            troubles,
            cut,
            note: err.contains(NOT_ALL).then(|| self.only_own.to_owned()),
        })
    }

    fn lines(&self, ask: &Ask, until: Instant) -> Result<Vec<Hit>> {
        if ask.sources.is_empty() {
            return self.lines_of(None, ask, until);
        }
        let mut all = Vec::new();
        for source in &ask.sources {
            all.extend(self.lines_of(Some(source), ask, until)?);
        }
        Ok(newest(all, ask.most.clamp(1, LINES_MOST)))
    }

    fn details(&self, source: &Source, until: Instant) -> Vec<(String, String)> {
        if source.kind != "unit" {
            return Vec::new();
        }
        let within = until
            .saturating_duration_since(Instant::now())
            .max(Duration::from_millis(100));
        let Some(Ok(output)) = self.systemctl.as_ref().map(|systemctl| {
            systemctl.run(
            &[
                "show",
                "--no-pager",
                "-p",
                "Description,LoadState,ActiveState,SubState,Result,NRestarts,ActiveEnterTimestamp",
                &source.id,
            ],
            None,
            &[],
            within,
        )
        }) else {
            return Vec::new();
        };
        output
            .out
            .lines()
            .filter_map(|line| line.split_once('='))
            .filter(|(_, value)| !value.trim().is_empty())
            .map(|(key, value)| (key.to_owned(), value.trim().to_owned()))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_record_is_read_as_the_journal_writes_it() {
        let record: Map<String, Value> = serde_json::from_str(
            r#"{"__CURSOR":"s=1;i=2","__REALTIME_TIMESTAMP":"1796942249678830","PRIORITY":"3",
                "_SYSTEMD_UNIT":"made-up.service","SYSLOG_IDENTIFIER":"made-up","MESSAGE":"it failed",
                "_PID":"299"}"#,
        )
        .expect("JSON");
        let hit = hit_of(&record).expect("a line");
        assert_eq!(hit.time, 1_796_942_249_678);
        assert_eq!(hit.level, Some(Level::Error));
        assert_eq!(
            (hit.source.as_str(), hit.source_field.as_str()),
            ("made-up.service", "_SYSTEMD_UNIT")
        );
        assert_eq!(hit.id, "s=1;i=2");
        assert!(hit.fields.get("__CURSOR").is_none());
        assert_eq!(hit.fields["_PID"], "299");
        let bytes: Map<String, Value> = serde_json::from_str(
            r#"{"__REALTIME_TIMESTAMP":"1000","PRIORITY":"4","SYSLOG_IDENTIFIER":"kernel","MESSAGE":[104,105,255]}"#,
        )
        .expect("JSON");
        let hit = hit_of(&bytes).expect("a line");
        assert_eq!(
            (hit.message.as_str(), hit.level, hit.source.as_str()),
            ("hi\u{fffd}", Some(Level::Warn), "kernel")
        );
        assert_eq!(at(1_796_942_249_678), "@1796942249.678000");
    }

    #[test]
    fn over_the_most_sources_the_quiet_are_left_out() {
        let names: BTreeSet<(u8, String)> = (0..SOURCES_MOST + 10)
            .map(|at| (0, format!("run-u{at:04}.service")))
            .chain([(2, "made-up-failing".to_owned())])
            .collect();
        let trouble: Map<String, Value> = serde_json::from_str(
            r#"{"__REALTIME_TIMESTAMP":"1000","PRIORITY":"3","SYSLOG_IDENTIFIER":"made-up-failing","MESSAGE":"x"}"#,
        )
        .expect("JSON");
        let troubles = vec![hit_of(&trouble).expect("a line")];
        let kept = kept(names.clone(), &troubles);
        assert_eq!(kept.len(), SOURCES_MOST);
        assert!(kept.contains(&(2, "made-up-failing".to_owned())));
        assert_eq!(
            kept.iter().next(),
            Some(&(0, "run-u0000.service".to_owned())),
            "in rank order"
        );
        let few: BTreeSet<(u8, String)> = names.into_iter().take(3).collect();
        assert_eq!(
            super::kept(few.clone(), &troubles),
            few,
            "under the most: all, as they were"
        );
    }
}
