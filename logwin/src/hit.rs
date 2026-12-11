//! A log line found (a hit), and how its level, source and message are read from what the server
//! gave: the fields logs are written with most often, then the message's own first words.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use ut_plugin_kit::text::{one_line, shortened};

/// Bytes of a hit's fields kept and shown: more is cut.
pub const FIELDS_MOST: usize = 64 * 1024;
/// Words of a message's start a level is looked for in.
const LEVEL_WORDS: usize = 5;

/// The fields a level is written in, in the order they are looked at.
const LEVEL_FIELDS: [&str; 7] = [
    "level",
    "log.level",
    "severity",
    "levelname",
    "severity_text",
    "detected_level",
    "log_level",
];
/// The fields a source (the service writing) is written in.
const SOURCE_FIELDS: [&str; 7] = [
    "service.name",
    "service",
    "service_name",
    "app",
    "kubernetes.container.name",
    "container",
    "job",
];
/// The fields a message is written in.
const MESSAGE_FIELDS: [&str; 4] = ["message", "msg", "log", "@message"];

/// How much a line matters, as UnifyTerm's log draws it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Level {
    Trace,
    Debug,
    Info,
    Warn,
    Error,
}

impl Level {
    /// Its name in the protocol.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Trace => "trace",
            Self::Debug => "debug",
            Self::Info => "info",
            Self::Warn => "warn",
            Self::Error => "error",
        }
    }

    /// A level as logs write it, in any case: `error`, `ERR`, `fatal`, `warning`, `notice`, ….
    #[must_use]
    pub fn of_word(word: &str) -> Option<Self> {
        let word = word.trim().to_ascii_lowercase();
        Some(match word.as_str() {
            "error" | "err" | "fatal" | "critical" | "crit" | "panic" | "emerg" | "emergency"
            | "alert" | "severe" => Self::Error,
            "warn" | "warning" => Self::Warn,
            "info" | "information" | "informational" | "notice" => Self::Info,
            "debug" | "fine" => Self::Debug,
            "trace" | "verbose" | "finest" => Self::Trace,
            _ => return None,
        })
    }

    /// A level in a message's first words: a word in capitals (`ERROR`, `[WARN]`), `level=error`,
    /// or a first word ending in `:` (`error: …`).
    #[must_use]
    pub fn at_start(message: &str) -> Option<Self> {
        for (at, word) in message.split_whitespace().take(LEVEL_WORDS).enumerate() {
            if let Some((key, value)) = word.split_once('=')
                && matches!(
                    key.to_ascii_lowercase().as_str(),
                    "level" | "lvl" | "severity"
                )
            {
                return Self::of_word(value.trim_matches(|c: char| !c.is_alphanumeric()));
            }
            let bare = word.trim_matches(|c: char| !c.is_alphanumeric());
            if bare.is_empty() {
                continue;
            }
            let capitals = bare.chars().all(|c| c.is_ascii_uppercase());
            let first_with_colon = at == 0 && word.ends_with(':');
            if (capitals || first_with_colon)
                && let Some(level) = Self::of_word(bare)
            {
                return Some(level);
            }
        }
        None
    }
}

/// A line found.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Hit {
    /// What tells it from every other hit (an index and document id; a stream, time and line).
    pub id: String,
    /// When, in milliseconds.
    pub time: i64,
    pub level: Option<Level>,
    /// The service that wrote it; empty when not told.
    pub source: String,
    /// The field the source was read from: hits around it are those with the same.
    pub source_field: String,
    pub message: String,
    /// Where it was found: its index, or its stream's labels.
    pub origin: String,
    /// Everything the server gave of it, at most [`FIELDS_MOST`] bytes written.
    pub fields: Value,
}

impl Hit {
    /// A hit of a document: its level, source and message read from its fields, `extra` (a Loki
    /// stream's labels) looked at after them.
    #[must_use]
    pub fn of_document(
        id: String,
        time: i64,
        origin: String,
        document: &Value,
        extra: &Value,
    ) -> Self {
        let message = MESSAGE_FIELDS
            .iter()
            .find_map(|field| text_at(document, field))
            .map_or_else(|| one_line(&compact(document)), str::to_owned);
        let level = LEVEL_FIELDS
            .iter()
            .find_map(|field| text_at(document, field).or_else(|| text_at(extra, field)))
            .and_then(Level::of_word)
            .or_else(|| Level::at_start(&message));
        let (source_field, source) = SOURCE_FIELDS
            .iter()
            .find_map(|field| {
                text_at(document, field)
                    .or_else(|| text_at(extra, field))
                    .filter(|text| !text.trim().is_empty())
                    .map(|text| ((*field).to_owned(), one_line(text)))
            })
            .unwrap_or_default();
        Self {
            id,
            time,
            level,
            source: shortened(&source, 200),
            source_field,
            message,
            origin,
            fields: capped(document),
        }
    }

    /// The message on one line, as a log line shows it: its own line breaks shown as `↵`.
    #[must_use]
    pub fn line_text(&self) -> String {
        let text = self.message.trim_end_matches(['\r', '\n']);
        text.replace("\r\n", " ↵ ")
            .replace(['\n', '\r'], " ↵ ")
            .replace('\t', "  ")
    }
}

/// The text at `path` of `value`: a key written with dots first (`log.level` as one key), then
/// the path through nested objects. Not text: none.
#[must_use]
pub fn text_at<'a>(value: &'a Value, path: &str) -> Option<&'a str> {
    at(value, path).and_then(Value::as_str)
}

/// The value at `path` of `value`, as [`text_at`] finds it.
#[must_use]
pub fn at<'a>(value: &'a Value, path: &str) -> Option<&'a Value> {
    let object = value.as_object()?;
    if let Some(found) = object.get(path) {
        return Some(found);
    }
    let (first, rest) = path.split_once('.')?;
    at(object.get(first)?, rest)
}

/// The fields, or their text cut, when written they are over [`FIELDS_MOST`] bytes.
#[must_use]
pub fn capped(value: &Value) -> Value {
    let written = compact(value);
    if written.len() <= FIELDS_MOST {
        return value.clone();
    }
    let mut end = FIELDS_MOST;
    while !written.is_char_boundary(end) {
        end -= 1;
    }
    Value::String(format!("{}…", &written[..end]))
}

fn compact(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        other => serde_json::to_string(other).unwrap_or_default(),
    }
}

/// Each field on its line, sorted, nested objects' fields with their path (`log.level: error`),
/// lists as JSON: what the details show of a hit.
#[must_use]
pub fn field_lines(value: &Value) -> String {
    let mut lines = Vec::new();
    match value {
        Value::Object(object) => flatten("", object, &mut lines),
        other => lines.push(compact(other)),
    }
    lines.sort();
    lines.join("\n")
}

fn flatten(prefix: &str, object: &Map<String, Value>, lines: &mut Vec<String>) {
    for (key, value) in object {
        let path = if prefix.is_empty() {
            key.clone()
        } else {
            format!("{prefix}.{key}")
        };
        match value {
            Value::Object(inner) if !inner.is_empty() => flatten(&path, inner, lines),
            Value::String(text) => lines.push(format!("{path}: {text}")),
            other => lines.push(format!("{path}: {}", compact(other))),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_level_is_read_from_its_field_or_the_message_start() {
        let hit = |document: Value| {
            Hit::of_document("1".into(), 0, "logs".into(), &document, &Value::Null).level
        };
        assert_eq!(
            hit(json!({"log": {"level": "error"}, "message": "x"})),
            Some(Level::Error)
        );
        assert_eq!(
            hit(json!({"log.level": "WARNING", "message": "x"})),
            Some(Level::Warn)
        );
        assert_eq!(hit(json!({"severity": "notice"})), Some(Level::Info));
        assert_eq!(
            hit(json!({"message": "ERROR 10.0.0.1 GET /x 502"})),
            Some(Level::Error)
        );
        assert_eq!(
            hit(json!({"message": "2026-12-11T00:00:00Z [WARN] slow"})),
            Some(Level::Warn)
        );
        assert_eq!(
            hit(json!({"message": "ts=1 level=debug msg=hi"})),
            Some(Level::Debug)
        );
        assert_eq!(
            hit(json!({"message": "error: the disk is full"})),
            Some(Level::Error)
        );
        assert_eq!(
            hit(json!({"message": "handled the error of request 7"})),
            None,
            "a word in the middle, not in capitals, is no level"
        );
        assert_eq!(
            hit(json!({"message": "one two three four five ERROR"})),
            None,
            "after the first five words"
        );
    }

    #[test]
    fn source_and_message_come_from_the_usual_fields() {
        let hit = Hit::of_document(
            "1".into(),
            0,
            "logs".into(),
            &json!({"service": {"name": "billing"}, "msg": "paid"}),
            &Value::Null,
        );
        assert_eq!(
            (
                hit.source.as_str(),
                hit.source_field.as_str(),
                hit.message.as_str()
            ),
            ("billing", "service.name", "paid")
        );
        let labels = json!({"service_name": "api", "detected_level": "warn"});
        let hit = Hit::of_document(
            "2".into(),
            0,
            "{}".into(),
            &json!({"a": 1, "b": "two"}),
            &labels,
        );
        assert_eq!(
            (hit.source.as_str(), hit.level, hit.message.as_str()),
            ("api", Some(Level::Warn), r#"{"a":1,"b":"two"}"#),
            "a document without a message is shown whole on one line"
        );
    }

    #[test]
    fn big_fields_are_cut_and_lines_are_flat() {
        let big = json!({"message": "x".repeat(FIELDS_MOST + 10)});
        let cut = capped(&big);
        assert!(
            cut.as_str()
                .is_some_and(|text| text.len() <= FIELDS_MOST + 3)
        );
        assert_eq!(capped(&json!({"a": 1})), json!({"a": 1}));
        assert_eq!(
            field_lines(&json!({"b": {"c": "d", "e": [1, 2]}, "a": "x"})),
            "a: x\nb.c: d\nb.e: [1,2]"
        );
        let hit = Hit::of_document(
            "1".into(),
            0,
            "logs".into(),
            &json!({"message": "one\ntwo\tthree\n"}),
            &Value::Null,
        );
        assert_eq!(hit.line_text(), "one ↵ two  three");
    }
}
