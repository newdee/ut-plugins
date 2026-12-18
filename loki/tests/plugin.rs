//! The plugin as UnifyTerm runs it: started and spoken to by UnifyTerm's own client
//! (`unifyterm-plugin`), with a pretend Loki behind it (answers shaped as Loki 3.5 gives them;
//! `tests/real.rs` holds the plugin to a real one). Every name and line here is made up.

use std::collections::{BTreeMap, HashMap};
use std::io::{BufRead as _, BufReader, Read as _, Write as _};
use std::net::TcpListener;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use unifyterm_plugin::client::Client;
use unifyterm_plugin::confirm::{Answer, Confirm};
use unifyterm_plugin::host::Host;
use unifyterm_plugin::types::{
    ActionDone, HostInfo, InitializeParams, LogLine, Row, RowDetails, StartedFor, ToolDone,
};
use unifyterm_plugin::wire::{
    AddSource, CallTool, CloseLog, GetRow, ListRows, Notice, OpenLog, RunAction,
};
use unifyterm_secrets::{FILE, Keeper, Key};

const WAIT: Duration = Duration::from_secs(20);
const SEP: char = '\u{1f}';
const MINUTE: i64 = 60_000;
const NANOS: i64 = 1_000_000;

fn plugin() -> String {
    env!("CARGO_BIN_EXE_unifyterm-loki").to_owned()
}

fn id(parts: &[&str]) -> String {
    parts.join(&SEP.to_string())
}

fn now() -> i64 {
    i64::try_from(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("after 1970")
            .as_millis(),
    )
    .expect("a time")
}

fn params<T: serde::de::DeserializeOwned>(value: Value) -> T {
    serde_json::from_value(value).expect("params")
}

/// A line of the pretend Loki: its stream's labels, when (nanoseconds) and its text.
#[derive(Clone)]
struct Entry {
    labels: BTreeMap<String, String>,
    nanos: i64,
    line: String,
}

struct World {
    entries: Vec<Entry>,
    asked: Vec<(String, HashMap<String, String>)>,
    headers: Vec<(String, String)>,
}

impl World {
    fn add(&mut self, service: &str, ago: i64, line: &str) {
        let labels = [("env", "lab"), ("service_name", service)]
            .iter()
            .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
            .collect();
        self.entries.push(Entry {
            labels,
            nanos: (now() - ago) * NANOS + 123,
            line: line.to_owned(),
        });
    }

    fn queries(&self) -> Vec<HashMap<String, String>> {
        self.asked
            .iter()
            .filter(|(path, _)| path == "/loki/api/v1/query_range")
            .map(|(_, query)| query.clone())
            .collect()
    }
}

fn world() -> World {
    let mut world = World {
        entries: Vec::new(),
        asked: Vec::new(),
        headers: Vec::new(),
    };
    world.add("api", 50 * MINUTE, "level=info msg=\"handled request 1\"");
    world.add(
        "worker",
        40 * MINUTE,
        "level=error msg=\"timeout talking to db-1 (made up)\"",
    );
    world.add(
        "api",
        30 * MINUTE,
        "{\"level\":\"warn\",\"msg\":\"retrying job 7\"}",
    );
    world.add("worker", 20 * MINUTE, "level=info msg=\"job 8 done\"");
    world.add(
        "worker",
        10 * MINUTE,
        "level=error msg=\"timeout talking to db-2 (made up)\"",
    );
    world
}

fn decoded(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'%' if i + 2 < bytes.len() => {
                let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).unwrap_or("00");
                out.push(u8::from_str_radix(hex, 16).unwrap_or(b'?'));
                i += 3;
            }
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            byte => {
                out.push(byte);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// A selector's matchers: `{a="b", c=~".+"}` as (name, op, value); none when it is not one.
fn matchers(selector: &str) -> Option<Vec<(String, String, String)>> {
    let inner = selector.trim().strip_prefix('{')?.strip_suffix('}')?;
    let mut out = Vec::new();
    for part in inner.split(", ").flat_map(|part| part.split(',')) {
        let part = part.trim();
        let (name, op, value) = if let Some((name, value)) = part.split_once("=~") {
            (name, "=~", value)
        } else {
            let (name, value) = part.split_once('=')?;
            (name, "=", value)
        };
        let value = value
            .strip_prefix('"')?
            .strip_suffix('"')?
            .replace("\\\"", "\"");
        out.push((name.to_owned(), op.to_owned(), value));
    }
    Some(out)
}

fn matched(entry: &Entry, matchers: &[(String, String, String)]) -> bool {
    matchers.iter().all(|(name, op, value)| {
        let have = entry.labels.get(name);
        match op.as_str() {
            "=~" => have.is_some(),
            _ => have == Some(value),
        }
    })
}

fn bad(text: &str) -> (u16, String) {
    (400, text.to_owned())
}

/// A `query_range` as Loki runs it, for what the tests ask: a selector, then `|= "text"`.
/// `categorized`: the line's detected level apart from its stream's labels, as Loki 3 does when
/// asked.
fn query_range(world: &World, query: &HashMap<String, String>, categorized: bool) -> (u16, String) {
    let text = query.get("query").cloned().unwrap_or_default();
    if text.starts_with("count_over_time") {
        return (
            200,
            json!({"status": "success", "data": {"resultType": "matrix", "result": []}})
                .to_string(),
        );
    }
    let (selector, pipeline) = match text.find('}') {
        Some(end) => text.split_at(end + 1),
        None => {
            return bad(
                "parse error at line 0, col 12: syntax error: unexpected |=, expecting } or ,",
            );
        }
    };
    let Some(matchers) = matchers(selector) else {
        return bad("parse error at line 0, col 1: syntax error: unexpected IDENTIFIER");
    };
    let pipeline = pipeline.trim();
    let contains = match pipeline.strip_prefix("|=") {
        Some(rest) => Some(rest.trim().trim_matches('"').to_owned()),
        None if pipeline.is_empty() => None,
        None => return bad(&format!("parse error : unexpected {pipeline}")),
    };
    let number = |key: &str| query.get(key).and_then(|text| text.parse::<i64>().ok());
    let (start, end) = (
        number("start").unwrap_or(0),
        number("end").unwrap_or(i64::MAX),
    );
    let limit = number("limit")
        .and_then(|limit| usize::try_from(limit).ok())
        .unwrap_or(100);
    let mut entries: Vec<&Entry> = world
        .entries
        .iter()
        .filter(|entry| matched(entry, &matchers))
        .filter(|entry| entry.nanos >= start && entry.nanos < end)
        .filter(|entry| {
            contains
                .as_ref()
                .is_none_or(|text| entry.line.contains(text.as_str()))
        })
        .collect();
    entries.sort_by_key(|entry| entry.nanos);
    if query.get("direction").map(String::as_str) != Some("forward") {
        entries.reverse();
    }
    entries.truncate(limit);
    // One stream a label set, its lines in the order asked; Loki adds the detected level.
    let mut streams: BTreeMap<String, (Value, Vec<Value>)> = BTreeMap::new();
    for entry in entries {
        let mut labels = json!(entry.labels);
        let level = if entry.line.contains("error") {
            "error"
        } else {
            "info"
        };
        let value = if categorized {
            json!([entry.nanos.to_string(), entry.line, {"structuredMetadata": {"detected_level": level}}])
        } else {
            labels["detected_level"] = json!(level);
            json!([entry.nanos.to_string(), entry.line])
        };
        let key = labels.to_string();
        streams
            .entry(key)
            .or_insert_with(|| (labels, Vec::new()))
            .1
            .push(value);
    }
    let result: Vec<Value> = streams
        .into_values()
        .map(|(labels, values)| json!({"stream": labels, "values": values}))
        .collect();
    (
        200,
        json!({"status": "success", "data": {"resultType": "streams", "result": result,
        "stats": {"summary": {"totalEntriesReturned": 0}}}})
        .to_string(),
    )
}

fn answer(
    world: &World,
    path: &str,
    query: &HashMap<String, String>,
    categorized: bool,
) -> (u16, String) {
    let labels: BTreeMap<&str, Vec<&str>> = {
        let mut labels: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
        for entry in &world.entries {
            for (name, value) in &entry.labels {
                let values = labels.entry(name.as_str()).or_default();
                if !values.contains(&value.as_str()) {
                    values.push(value.as_str());
                }
            }
        }
        labels
    };
    match path {
        "/loki/api/v1/status/buildinfo" => (
            200,
            json!({"version": "3.5.0", "revision": "4b16bc4f"}).to_string(),
        ),
        "/loki/api/v1/labels" => (
            200,
            json!({"status": "success", "data": labels.keys().collect::<Vec<_>>()}).to_string(),
        ),
        "/loki/api/v1/query_range" => query_range(world, query, categorized),
        "/loki/api/v1/series" => {
            let selector = query.get("match[]").cloned().unwrap_or_default();
            let Some(matchers) = matchers(&selector) else {
                return bad("parse error");
            };
            let mut series: Vec<Value> = world
                .entries
                .iter()
                .filter(|entry| matched(entry, &matchers))
                .map(|entry| json!(entry.labels))
                .collect();
            series.dedup();
            (
                200,
                json!({"status": "success", "data": series}).to_string(),
            )
        }
        _ => match path
            .strip_prefix("/loki/api/v1/label/")
            .and_then(|rest| rest.strip_suffix("/values"))
        {
            Some(name) => {
                let mut values = labels.get(name).cloned().unwrap_or_default();
                values.sort_unstable();
                (
                    200,
                    json!({"status": "success", "data": values}).to_string(),
                )
            }
            None => (404, "404 page not found\n".to_owned()),
        },
    }
}

/// Serves the pretend Loki, a connection each, until the test ends.
fn serve(world: Arc<Mutex<World>>) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").expect("a port");
    let address = format!("http://{}", listener.local_addr().expect("its address"));
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { return };
            let world = Arc::clone(&world);
            std::thread::spawn(move || {
                let mut reader = BufReader::new(stream.try_clone().expect("a stream"));
                let mut first = String::new();
                if reader.read_line(&mut first).is_err() {
                    return;
                }
                let mut length = 0;
                let mut headers = Vec::new();
                loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line).is_err() || line.trim_end().is_empty() {
                        break;
                    }
                    if let Some((name, value)) = line.trim_end().split_once(": ") {
                        if name.eq_ignore_ascii_case("content-length") {
                            length = value.parse().unwrap_or(0);
                        }
                        headers.push((name.to_lowercase(), value.to_owned()));
                    }
                }
                let mut sent = vec![0; length];
                let _ = reader.read_exact(&mut sent);
                let target = first
                    .split_whitespace()
                    .nth(1)
                    .unwrap_or_default()
                    .to_owned();
                let (path, raw) = target.split_once('?').unwrap_or((&target, ""));
                let query: HashMap<String, String> = raw
                    .split('&')
                    .filter_map(|pair| pair.split_once('='))
                    .map(|(name, value)| (decoded(name), decoded(value)))
                    .collect();
                let (status, body) = {
                    let mut world = world.lock().expect("the world");
                    world.asked.push((path.to_owned(), query.clone()));
                    let categorized = headers.iter().any(|(name, value)| {
                        name == "x-loki-response-encoding-flags" && value == "categorize-labels"
                    });
                    world.headers.extend(headers);
                    answer(&world, path, &query, categorized)
                };
                let kind = if body.starts_with('{') {
                    "application/json"
                } else {
                    "text/plain; charset=utf-8"
                };
                let _ = write!(
                    stream,
                    "HTTP/1.1 {status} X\r\ncontent-type: {kind}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                    body.len()
                );
            });
        }
    });
    address
}

struct Fixture {
    folder: tempfile::TempDir,
    world: Arc<Mutex<World>>,
    address: String,
}

impl Fixture {
    fn new() -> Self {
        let world = Arc::new(Mutex::new(world()));
        let address = serve(Arc::clone(&world));
        Self {
            folder: tempfile::tempdir().expect("a folder"),
            world,
            address,
        }
    }

    fn data(&self) -> PathBuf {
        self.folder.path().join("data")
    }

    fn keeper(&self) -> Keeper {
        Keeper::given(
            self.folder.path().join(FILE),
            Key::from_text("a long enough key for the tests").expect("a key"),
        )
    }

    fn settings(&self) -> Value {
        json!({"connections": [{"name": "lab", "address": self.address}]})
    }

    fn start(&self, started_for: StartedFor, settings: Value, locale: &str, host: Host) -> Client {
        let params = InitializeParams {
            protocol: unifyterm_plugin::PROTOCOL,
            host: HostInfo {
                name: "UnifyTerm".into(),
                version: "0.40.0".into(),
                os: std::env::consts::OS.into(),
                nerd_font: None,
                settings: serde_json::Map::new(),
            },
            data_dir: self.data(),
            settings,
            proxy: None,
            locale: locale.into(),
            started_for,
        };
        let (client, left_out) = Client::start(&[plugin()], &params, host).expect("started");
        assert!(
            left_out.is_empty(),
            "UnifyTerm leaves nothing out: {left_out:?}"
        );
        client
    }

    fn window(&self) -> Client {
        self.start(
            StartedFor::Window,
            self.settings(),
            "en",
            Host::new("loki", Some(self.keeper())),
        )
    }

    fn queries(&self) -> Vec<HashMap<String, String>> {
        self.world.lock().expect("the world").queries()
    }
}

fn list(
    client: &mut Client,
    view: &str,
    filter: Option<&str>,
) -> (Vec<Row>, BTreeMap<String, u64>) {
    let listed = client
        .call::<ListRows>(&params(json!({"view": view, "filter": filter})))
        .expect("rows");
    (listed.rows, listed.counts)
}

fn ids(rows: &[Row]) -> Vec<String> {
    rows.iter().map(|row| row.id.clone()).collect()
}

fn read_labels(client: &mut Client) -> Vec<Row> {
    let until = Instant::now() + WAIT;
    loop {
        let (rows, _) = list(client, "labels", None);
        if rows.len() > 1 || Instant::now() > until {
            return rows;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[allow(clippy::needless_pass_by_value)]
fn act(
    client: &mut Client,
    view: &str,
    action: &str,
    item: Option<&str>,
    form: Value,
) -> anyhow::Result<ActionDone> {
    client.call::<RunAction>(&params(
        json!({"action": action, "view": view, "item": item, "form": form}),
    ))
}

fn details(client: &mut Client, view: &str, id: &str) -> RowDetails {
    client
        .call::<GetRow>(&params(json!({"view": view, "id": id})))
        .expect("details")
}

fn field(details: &RowDetails, label: &str) -> String {
    let value = serde_json::to_value(details).expect("JSON");
    value["fields"]
        .as_array()
        .and_then(|fields| fields.iter().find(|field| field["label"] == label))
        .and_then(|field| field["value"].as_str())
        .unwrap_or_default()
        .to_owned()
}

fn told(client: &mut Client, stream: &str, count: usize) -> Vec<LogLine> {
    let mut lines = Vec::new();
    let until = Instant::now() + WAIT;
    while lines.len() < count && Instant::now() < until {
        for notice in client.notices(Duration::from_millis(100)) {
            if let Notice::LogLines(told) = notice
                && told.stream == stream
            {
                lines.extend(told.lines);
            }
        }
    }
    lines
}

fn log_lines(
    client: &mut Client,
    view: &str,
    item: &str,
    count: usize,
) -> (String, String, Vec<LogLine>) {
    let opened = client
        .call::<OpenLog>(&params(json!({"view": view, "item": item})))
        .expect("opened");
    let lines = told(client, &opened.stream, count);
    (opened.stream, opened.title, lines)
}

fn texts(lines: &[LogLine]) -> Vec<String> {
    lines.iter().map(|line| line.text.clone()).collect()
}

fn search_form(target: &str, query: &str) -> Value {
    json!({"connection": "lab", "target": target, "query": query, "range": "1 hour", "most": "500"})
}

#[test]
fn the_manifest_s_keys_are_free_and_labels_are_its_targets() {
    let fixture = Fixture::new();
    let client = fixture.window();
    assert_eq!(
        ut_testkit::taken_in(&client.manifest),
        Vec::<String>::new(),
        "no key taken first"
    );
    let manifest = serde_json::to_value(&client.manifest).expect("JSON");
    let views: Vec<&str> = manifest["views"]
        .as_array()
        .expect("views")
        .iter()
        .filter_map(|view| view["id"].as_str())
        .collect();
    assert_eq!(
        views,
        [
            "connections",
            "labels",
            "search",
            "hits",
            "searches",
            "live"
        ]
    );
    let source = manifest["views"][0]["components"].to_string();
    assert!(
        source.contains("\"tenant\"")
            && !source.contains("\"api_key\"")
            && !source.contains("\"time_field\""),
        "{source}"
    );
    client.shutdown();
}

#[test]
fn labels_and_their_values_show_as_a_tree() {
    let fixture = Fixture::new();
    let mut client = fixture.window();
    let rows = read_labels(&mut client);
    assert_eq!(
        ids(&rows),
        [
            id(&["c", "lab"]),
            id(&["t", "lab", "l:env"]),
            id(&["t", "lab", "v:env=lab"]),
            id(&["t", "lab", "l:service_name"]),
            id(&["t", "lab", "v:service_name=api"]),
            id(&["t", "lab", "v:service_name=worker"]),
        ]
    );
    let values = |id: &str| {
        rows.iter()
            .find(|row| row.id == id)
            .map(|row| row.cells["values"].clone())
    };
    assert_eq!(values(&id(&["t", "lab", "l:service_name"])), Some(json!(2)));
    assert_eq!(
        values(&id(&["c", "lab"])),
        Some(json!(3)),
        "the connection: its values (env=lab, api, worker), as the column says"
    );
    let asked = fixture.world.lock().expect("the world").asked.clone();
    let window = asked
        .iter()
        .find(|(path, query)| path == "/loki/api/v1/labels" && query.contains_key("start"))
        .map(|(_, query)| {
            query["end"].parse::<i64>().unwrap_or(0) - query["start"].parse::<i64>().unwrap_or(0)
        })
        .expect("labels asked over a time");
    assert_eq!(
        window,
        24 * 60 * MINUTE * NANOS,
        "the labels of the last day"
    );
    let label = details(&mut client, "labels", &id(&["t", "lab", "l:service_name"]));
    assert_eq!(field(&label, "Values"), "2");
    assert!(
        label.text.contains("Values\n  api\n  worker"),
        "{}",
        label.text
    );
    let value = details(
        &mut client,
        "labels",
        &id(&["t", "lab", "v:service_name=worker"]),
    );
    assert_eq!(field(&value, "Streams"), "1");
    assert!(
        value
            .text
            .contains("Streams\n  {env=\"lab\", service_name=\"worker\"}"),
        "{}",
        value.text
    );
    let lab = details(&mut client, "labels", &id(&["c", "lab"]));
    assert_eq!(field(&lab, "Version"), "Loki 3.5.0");
    client.shutdown();
}

#[test]
fn a_value_s_search_is_a_log_of_its_stream() {
    let fixture = Fixture::new();
    let mut client = fixture.window();
    read_labels(&mut client);
    let done = act(
        &mut client,
        "labels",
        "search_here",
        Some(&id(&["t", "lab", "v:service_name=worker"])),
        json!({"query": "|= \"timeout\"", "range": "1 hour", "most": "500"}),
    )
    .expect("searched");
    assert!(
        done.note
            .as_deref()
            .is_some_and(|note| note.starts_with("2 hits")),
        "{:?}",
        done.note
    );
    let query = fixture.queries().last().cloned().expect("a query");
    assert_eq!(query["query"], "{service_name=\"worker\"} |= \"timeout\"");
    assert_eq!(query["direction"], "backward");
    assert_eq!(query["limit"], "500");
    let span = query["end"].parse::<i64>().unwrap_or_default()
        - query["start"].parse::<i64>().unwrap_or_default();
    assert_eq!(
        span,
        (60 * MINUTE + 1) * NANOS,
        "an hour, its last millisecond within"
    );
    let (_, title, lines) = log_lines(&mut client, "search", &done.open.expect("a log").item, 2);
    assert!(title.contains("2 hits"), "{title}");
    assert_eq!(
        texts(&lines),
        [
            "level=error msg=\"timeout talking to db-1 (made up)\"",
            "level=error msg=\"timeout talking to db-2 (made up)\""
        ]
    );
    assert_eq!(lines[0].source.as_deref(), Some("worker"));

    // A label's row reads every stream with it; a JSON line is read as a document.
    act(
        &mut client,
        "labels",
        "search_here",
        Some(&id(&["t", "lab", "l:env"])),
        json!({"query": "", "range": "1 hour", "most": "500"}),
    )
    .expect("searched");
    assert_eq!(
        fixture.queries().last().expect("a query")["query"],
        "{env=~\".+\"}"
    );
    let (hits, counts) = list(&mut client, "hits", None);
    assert_eq!(hits.len(), 5);
    assert_eq!(counts.get("Errors"), Some(&2));
    assert_eq!(counts.get("Warnings"), Some(&1));
    let warn = hits
        .iter()
        .find(|hit| hit.cells["message"] == "retrying job 7")
        .expect("the JSON line");
    let shown = details(&mut client, "hits", &warn.id);
    assert_eq!(field(&shown, "Level"), "warn");
    assert!(
        shown.text.contains("labels.service_name: api")
            && shown.text.contains("json.msg: retrying job 7")
            && shown.text.contains("metadata.detected_level: info"),
        "{}",
        shown.text
    );

    // The connection's own row has no selector: a label is chosen first.
    let refused = act(
        &mut client,
        "labels",
        "search_here",
        Some(&id(&["c", "lab"])),
        json!({"query": "", "range": "1 hour", "most": "500"}),
    )
    .expect_err("refused");
    assert!(
        refused.to_string().contains("a row that can be searched"),
        "{refused}"
    );
    client.shutdown();
}

#[test]
fn what_loki_refuses_is_said_in_its_own_words() {
    let fixture = Fixture::new();
    let mut client = fixture.window();
    read_labels(&mut client);
    let refused = act(
        &mut client,
        "search",
        "search",
        None,
        search_form("{env=\"lab\" |= \"x\"", ""),
    )
    .expect_err("refused");
    assert!(refused.to_string().contains("answered 400: parse error at line 0, col 12: syntax error: unexpected |=, expecting } or ,"), "{refused}");
    let refused = act(
        &mut client,
        "search",
        "search",
        None,
        search_form("count_over_time({env=\"lab\"}[5m])", ""),
    )
    .expect_err("refused");
    assert!(
        refused
            .to_string()
            .contains("Only log queries are shown here"),
        "{refused}"
    );
    client.shutdown();
}

#[test]
fn around_a_line_are_its_stream_s_lines_without_loki_s_added_labels() {
    let fixture = Fixture::new();
    let mut client = fixture.window();
    read_labels(&mut client);
    act(
        &mut client,
        "search",
        "search",
        None,
        search_form("{env=\"lab\"}", "|= \"timeout\""),
    )
    .expect("searched");
    let (hits, _) = list(&mut client, "hits", None);
    let older = hits.last().expect("a hit").id.clone();
    let done = act(&mut client, "hits", "around", Some(&older), json!({})).expect("around");
    let (_, _, lines) = log_lines(&mut client, "search", &done.open.expect("a log").item, 3);
    assert_eq!(
        texts(&lines),
        [
            "level=error msg=\"timeout talking to db-1 (made up)\"",
            "level=info msg=\"job 8 done\"",
            "level=error msg=\"timeout talking to db-2 (made up)\""
        ]
    );
    let queries = fixture.queries();
    let last_two: Vec<&HashMap<String, String>> = queries.iter().rev().take(2).collect();
    for query in &last_two {
        assert_eq!(
            query["query"], "{env=\"lab\", service_name=\"worker\"}",
            "no detected_level in a selector"
        );
        assert_eq!(query["limit"], "51");
    }
    assert_eq!(
        (
            last_two[0]["direction"].as_str(),
            last_two[1]["direction"].as_str()
        ),
        ("forward", "backward")
    );
    client.shutdown();
}

#[test]
fn a_followed_search_tells_each_new_line_once() {
    let fixture = Fixture::new();
    let mut client = fixture.window();
    read_labels(&mut client);
    act(
        &mut client,
        "search",
        "search",
        None,
        search_form("{service_name=\"worker\"}", ""),
    )
    .expect("searched");
    let done = act(&mut client, "search", "follow", None, json!({})).expect("follows");
    let (stream, _, lines) = log_lines(&mut client, "live", &done.open.expect("live").item, 3);
    assert_eq!(lines.len(), 3);
    fixture.world.lock().expect("the world").add(
        "worker",
        0,
        "level=error msg=\"a new made-up failure\"",
    );
    let more = told(&mut client, &stream, 1);
    assert_eq!(texts(&more), ["level=error msg=\"a new made-up failure\""]);
    std::thread::sleep(Duration::from_millis(4500));
    let again: Vec<String> = client
        .notices(Duration::from_millis(100))
        .into_iter()
        .filter_map(|notice| match notice {
            Notice::LogLines(told) if told.stream == stream => Some(told.lines),
            _ => None,
        })
        .flatten()
        .map(|line| line.text)
        .collect();
    assert_eq!(again, Vec::<String>::new());
    client
        .call::<CloseLog>(&params(json!({"stream": stream})))
        .expect("closed");
    client.shutdown();
}

/// Two searches followed at once (`ut plugin serve` opens one for each web page): each stream has
/// its own search's lines, and closing one leaves the other followed.
/// Started for the web page beside the window: it says so; two searches made one after the
/// other are each followed by their own live log, opened after both (each page follows its
/// own); a live log opened again goes on from after `since`; the searches made by both runs are
/// all kept; nothing is told but the logs.
#[test]
#[allow(clippy::too_many_lines)]
fn a_run_for_the_web_page_follows_each_search_of_its_own_and_shares_the_searches() {
    use ut_testkit::web::{WebRun, methods};
    let fixture = Fixture::new();
    let mut window = fixture.window();
    read_labels(&mut window);
    let mut web = WebRun::start(
        &PathBuf::from(plugin()),
        &fixture.data(),
        &fixture.settings(),
    );
    assert_eq!(web.manifest["startedFor"], "web");
    let search = |web: &mut WebRun, service: &str| -> String {
        web.call(
            "action/run",
            &json!({"action": "search", "view": "search",
                    "form": search_form(&format!("{{service_name=\"{service}\"}}"), "")}),
        )
        .expect("searched");
        let done = web
            .call("action/run", &json!({"action": "follow", "view": "search"}))
            .expect("follows");
        done["open"]["item"]
            .as_str()
            .expect("the search")
            .to_owned()
    };
    let worker_item = search(&mut web, "worker");
    let api_item = search(&mut web, "api");
    let open = |web: &mut WebRun, item: &str, since: Option<i64>| -> Value {
        let mut asked = json!({"view": "live", "item": item});
        if let Some(since) = since {
            asked["since"] = json!(since);
        }
        web.call("log/open", &asked).expect("opened")["stream"].clone()
    };
    // Opened after both searches: each follows the search its item names.
    let worker = open(&mut web, &worker_item, None);
    let api = open(&mut web, &api_item, None);
    let mut told: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let take = |web: &mut WebRun, told: &mut BTreeMap<String, Vec<String>>| {
        for notice in web.notices(Duration::from_millis(200)) {
            assert_eq!(notice["method"], "log/lines", "only the logs are told");
            let stream = notice["params"]["stream"].to_string();
            for line in notice["params"]["lines"].as_array().expect("lines") {
                told.entry(stream.clone())
                    .or_default()
                    .push(line["text"].as_str().unwrap_or_default().to_owned());
            }
        }
    };
    let until = Instant::now() + WAIT;
    while told.get(&worker.to_string()).map_or(0, Vec::len) < 3
        || told.get(&api.to_string()).map_or(0, Vec::len) < 2
    {
        assert!(Instant::now() < until, "both told: {told:?}");
        take(&mut web, &mut told);
    }
    assert_eq!(
        (
            told[&worker.to_string()].len(),
            told[&api.to_string()].len()
        ),
        (3, 2),
        "each its own search: {told:?}"
    );
    for stream in [&worker, &api] {
        web.call("log/close", &json!({"stream": stream}))
            .expect("closed");
    }

    // Opened again after the lines shown: only a line made after `since`.
    let since = now();
    std::thread::sleep(Duration::from_millis(5));
    let again = open(&mut web, &worker_item, Some(since));
    fixture.world.lock().expect("the world").add(
        "worker",
        0,
        "level=info msg=\"worker after since\"",
    );
    let mut told = BTreeMap::new();
    let until = Instant::now() + WAIT;
    while told.get(&again.to_string()).is_none_or(Vec::is_empty) {
        assert!(Instant::now() < until, "the later line not told");
        take(&mut web, &mut told);
    }
    assert_eq!(
        told[&again.to_string()],
        ["level=info msg=\"worker after since\""]
    );
    web.call("log/close", &json!({"stream": again}))
        .expect("closed");

    // A search made in the window after the web page's: all three kept.
    act(
        &mut window,
        "search",
        "search",
        None,
        search_form("{env=\"lab\"}", ""),
    )
    .expect("searched");
    let kept: Value = serde_json::from_str(
        &std::fs::read_to_string(fixture.data().join("searches.json")).expect("kept"),
    )
    .expect("JSON");
    assert_eq!(
        kept["records"].as_array().map(Vec::len),
        Some(3),
        "every run's searches: {kept}"
    );
    assert_eq!(
        methods(&web.notices(Duration::from_secs(1))),
        Vec::<String>::new()
    );
    window.shutdown();
}

#[test]
fn two_logs_followed_at_once_keep_their_own_lines_and_close_apart() {
    let fixture = Fixture::new();
    let mut client = fixture.window();
    read_labels(&mut client);
    // Each followed as soon as it is searched: the live log follows the search shown when it is
    // opened (one search shown at a time).
    let follow = |client: &mut Client, service: &str, count: usize| {
        act(
            client,
            "search",
            "search",
            None,
            search_form(&format!("{{service_name=\"{service}\"}}"), ""),
        )
        .expect("searched");
        let done = act(client, "search", "follow", None, json!({})).expect("follows");
        log_lines(client, "live", &done.open.expect("live").item, count)
    };
    let (worker, _, worker_lines) = follow(&mut client, "worker", 3);
    let (api, _, api_lines) = follow(&mut client, "api", 2);
    assert_ne!(worker, api, "two streams");
    assert_eq!(
        (worker_lines.len(), api_lines.len()),
        (3, 2),
        "each its own"
    );
    let add = |service: &str, line: &str| {
        fixture
            .world
            .lock()
            .expect("the world")
            .add(service, 0, line);
    };

    // Both streams' lines are taken from the same notices: either may come first.
    let take = |client: &mut Client, worker_told: &mut Vec<String>, api_told: &mut Vec<String>| {
        for notice in client.notices(Duration::from_millis(100)) {
            if let Notice::LogLines(told) = notice {
                let texts = told.lines.into_iter().map(|line| line.text);
                if told.stream == worker {
                    worker_told.extend(texts);
                } else if told.stream == api {
                    api_told.extend(texts);
                }
            }
        }
    };

    // A new line of each comes to its own stream only.
    add("worker", "level=info msg=\"worker later\"");
    add("api", "level=info msg=\"api later\"");
    let (mut worker_told, mut api_told) = (Vec::new(), Vec::new());
    let until = Instant::now() + WAIT;
    while worker_told.is_empty() || api_told.is_empty() {
        assert!(
            Instant::now() < until,
            "both told: {worker_told:?} {api_told:?}"
        );
        take(&mut client, &mut worker_told, &mut api_told);
    }
    assert_eq!(worker_told, ["level=info msg=\"worker later\""]);
    assert_eq!(api_told, ["level=info msg=\"api later\""]);

    // One closed: the other is still followed, the closed one told nothing more.
    client
        .call::<CloseLog>(&params(json!({"stream": worker})))
        .expect("closed");
    std::thread::sleep(Duration::from_millis(500));
    take(&mut client, &mut worker_told, &mut api_told);
    let worker_before = worker_told.len();
    add("worker", "level=info msg=\"worker after close\"");
    add("api", "level=info msg=\"api after close\"");
    let until = Instant::now() + WAIT;
    while api_told.len() < 2 {
        assert!(
            Instant::now() < until,
            "the open one still told: {api_told:?}"
        );
        take(&mut client, &mut worker_told, &mut api_told);
    }
    assert_eq!(api_told[1], "level=info msg=\"api after close\"");
    // The search is made again every few seconds: wait past one more before looking.
    std::thread::sleep(Duration::from_millis(4500));
    take(&mut client, &mut worker_told, &mut api_told);
    assert_eq!(
        worker_told.len(),
        worker_before,
        "the closed one told nothing: {worker_told:?}"
    );
    client
        .call::<CloseLog>(&params(json!({"stream": api})))
        .expect("closed");
    client.shutdown();
}

#[test]
fn a_tenant_is_sent_and_a_connection_is_read_before_it_is_added() {
    let fixture = Fixture::new();
    let mut client = fixture.start(
        StartedFor::Window,
        json!({}),
        "en",
        Host::new("loki", Some(fixture.keeper())),
    );
    let added = client
        .call::<AddSource>(&params(json!({"view": "connections", "fields": {
            "name": "team", "address": fixture.address, "tenant": "team-a"}})))
        .expect("added");
    assert_eq!(added.id, "team");
    let headers = fixture.world.lock().expect("the world").headers.clone();
    assert!(
        headers
            .iter()
            .any(|(name, value)| name == "x-scope-orgid" && value == "team-a"),
        "{headers:?}"
    );
    let not_loki = serve_text_only();
    let refused = client
        .call::<AddSource>(&params(json!({"view": "connections", "fields": {
            "name": "web", "address": not_loki}})))
        .expect_err("refused");
    assert!(refused.to_string().contains("answered 404"), "{refused}");
    client.shutdown();
}

/// A web server that is no Loki: every path is not found.
fn serve_text_only() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").expect("a port");
    let address = format!("http://{}", listener.local_addr().expect("its address"));
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { return };
            let mut reader = BufReader::new(stream.try_clone().expect("a stream"));
            loop {
                let mut line = String::new();
                if reader.read_line(&mut line).is_err() || line.trim_end().is_empty() {
                    break;
                }
            }
            let _ = write!(
                stream,
                "HTTP/1.1 404 X\r\ncontent-length: 9\r\nconnection: close\r\n\r\nnot found"
            );
        }
    });
    address
}

#[test]
fn agents_search_when_the_person_says_yes() {
    let fixture = Fixture::new();
    let asked = Arc::new(Mutex::new(Vec::new()));
    let seen = Arc::clone(&asked);
    let confirm = Confirm::by(Arc::new(move |message: &str| {
        seen.lock().expect("asked").push(message.to_owned());
        Answer::Yes
    }));
    let host = Host::new("loki", Some(fixture.keeper())).asking(confirm.clone());
    let mut client = fixture.start(StartedFor::Tools, fixture.settings(), "en", host);
    confirm.open_for("Loki (loki)".into());
    let done: ToolDone = client
        .call::<CallTool>(&params(json!({"name": "search", "arguments": {
            "target": "{service_name=\"worker\"}", "query": "|= \"timeout\""}})))
        .expect("called");
    confirm.close();
    let text = done
        .content
        .iter()
        .map(|piece| piece.text.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    assert!(!done.is_error, "{text}");
    assert!(
        text.starts_with("2 hits of {service_name=\"worker\"} on lab over the last 60 minutes"),
        "{text}"
    );
    assert!(
        text.contains(
            "error [worker] level=error msg=\"timeout talking to db-2 (made up)\" ({env=\"lab\""
        ),
        "{text}"
    );
    assert!(asked.lock().expect("asked")[0].contains("|= \"timeout\""));
    client.shutdown();
}

#[test]
fn the_window_speaks_chinese_when_the_person_does() {
    let fixture = Fixture::new();
    let client = fixture.start(
        StartedFor::Window,
        fixture.settings(),
        "zh-CN",
        Host::new("loki", Some(fixture.keeper())),
    );
    let manifest = serde_json::to_value(&client.manifest).expect("JSON");
    assert_eq!(manifest["views"][1]["title"], "标签");
    client.shutdown();
}
