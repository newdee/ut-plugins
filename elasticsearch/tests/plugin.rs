//! The plugin as UnifyTerm runs it: started and spoken to by UnifyTerm's own client
//! (`unifyterm-plugin`), with a pretend Elasticsearch behind it (answers shaped as Elasticsearch
//! 8.17 gives them; `tests/real.rs` holds the plugin to real servers). Every name and line here
//! is made up.

use std::collections::BTreeMap;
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
    AddSource, CallTool, CloseLog, GetRow, GetStats, ListRows, ListSources, Notice, OpenLog,
    RemoveSource, RunAction, UpdateSource,
};
use unifyterm_secrets::{FILE, Keeper, Key};

const WAIT: Duration = Duration::from_secs(20);
const SEP: char = '\u{1f}';
const OWNER: &str = "plugin:elasticsearch";
const MINUTE: i64 = 60_000;
const STREAM: &str = "logs-app-default";
const BACKING: &str = ".ds-logs-app-default-2026.12.11-000001";

fn plugin() -> String {
    env!("CARGO_BIN_EXE_unifyterm-elasticsearch").to_owned()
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

/// A document of the pretend cluster.
#[derive(Clone)]
struct Doc {
    index: String,
    id: String,
    time: i64,
    source: Value,
}

/// What the pretend cluster holds and what it was asked.
struct World {
    docs: Vec<Doc>,
    asked: Vec<(String, String, String)>,
    authorization: Vec<String>,
}

impl World {
    fn add(&mut self, index: &str, ago: i64, service: &str, level: &str, message: &str) {
        let time = now() - ago;
        let n = self.docs.len();
        let at = chrono_text(time);
        self.docs.push(Doc {
            index: index.to_owned(),
            id: format!("doc-{n}"),
            time,
            source: json!({"@timestamp": at, "log": {"level": level},
                           "service": {"name": service}, "message": message,
                           "host": {"name": "made-up-host"}}),
        });
    }

    fn searches(&self) -> Vec<(String, Value)> {
        self.asked
            .iter()
            .filter(|(_, path, _)| path.contains("/_search"))
            .map(|(_, path, body)| (path.clone(), serde_json::from_str(body).unwrap_or_default()))
            .collect()
    }
}

/// Milliseconds as RFC 3339, as Elasticsearch keeps `@timestamp`.
fn chrono_text(millis: i64) -> String {
    let seconds = millis.div_euclid(1000);
    let days = seconds.div_euclid(86_400);
    let left = seconds.rem_euclid(86_400);
    // Civil from days (Howard Hinnant's), for a test without a time crate.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}.{:03}Z",
        left / 3600,
        left % 3600 / 60,
        left % 60,
        millis.rem_euclid(1000)
    )
}

/// The stream's six lines and nginx's three, the last hour.
fn world() -> World {
    let mut world = World {
        docs: Vec::new(),
        asked: Vec::new(),
        authorization: Vec::new(),
    };
    world.add(
        BACKING,
        50 * MINUTE,
        "api",
        "info",
        "handled request 1 in 40 ms",
    );
    world.add(
        BACKING,
        40 * MINUTE,
        "worker",
        "error",
        "timeout talking to db-1 after 5000 ms (made up)",
    );
    world.add(
        BACKING,
        30 * MINUTE,
        "api",
        "warn",
        "retrying job 7, attempt 2",
    );
    world.add(BACKING, 20 * MINUTE, "billing", "info", "paid order 1001");
    world.add(BACKING, 10 * MINUTE, "worker", "info", "job 8 done");
    world.add(
        BACKING,
        5 * MINUTE,
        "worker",
        "error",
        "timeout talking to db-2 after 5000 ms (made up)",
    );
    for (n, (ago, line)) in [
        (45, "INFO 10.0.0.1 GET /api/items/1 200"),
        (25, "ERROR 10.0.0.2 GET /api/items/2 502"),
        (15, "INFO 10.0.0.3 GET /api/items/3 200"),
    ]
    .iter()
    .enumerate()
    {
        let time = now() - ago * MINUTE;
        world.docs.push(Doc {
            index: "nginx-access".into(),
            id: format!("ng-{n}"),
            time,
            source: json!({"@timestamp": chrono_text(time), "message": line}),
        });
    }
    world
}

fn cat_indices() -> Value {
    json!([
        {"health": "yellow", "status": "open", "index": BACKING, "pri": "1", "rep": "1",
         "docs.count": "6", "store.size": "42506", "creation.date": "1796949000000"},
        {"health": "green", "status": "open", "index": "nginx-access", "pri": "1", "rep": "0",
         "docs.count": "3", "store.size": "14588", "creation.date": "1796949750499"},
        {"health": "green", "status": "open", "index": ".kibana_1", "pri": "1", "rep": "0",
         "docs.count": "12", "store.size": "9000", "creation.date": "1796940000000"},
        {"health": null, "status": "close", "index": "old-closed", "pri": "1", "rep": "1",
         "docs.count": null, "store.size": null, "creation.date": "1796000000000"}
    ])
}

fn data_streams() -> Value {
    json!({"data_streams": [{"name": STREAM, "timestamp_field": {"name": "@timestamp"},
        "indices": [{"index_name": BACKING, "index_uuid": "u9Km3lGmQdaxNCJXIiYgAA"}],
        "generation": 1, "status": "YELLOW", "template": "logs", "ilm_policy": "logs",
        "hidden": false, "system": false}]})
}

/// Whether `name` is matched by the target part `pattern` (`*` any characters).
fn matches(pattern: &str, name: &str) -> bool {
    if pattern == "*" {
        return !name.starts_with('.');
    }
    match pattern.split_once('*') {
        None => pattern == name,
        Some((before, after)) => {
            name.len() >= before.len() + after.len()
                && name.starts_with(before)
                && name.ends_with(after)
        }
    }
}

/// A search as the pretend cluster runs it: the range, a few query forms, `match_phrase`, the
/// sort and the size; a query with an open bracket is refused as Elasticsearch refuses it.
#[allow(clippy::too_many_lines)]
fn search(world: &World, target: &str, body: &Value) -> (u16, Value) {
    let filters = body
        .pointer("/query/bool/filter")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let mut docs: Vec<&Doc> = world
        .docs
        .iter()
        .filter(|doc| {
            target.split(',').any(|part| {
                let stream = if doc.index == BACKING { STREAM } else { "" };
                matches(part, &doc.index) || (!stream.is_empty() && matches(part, stream))
            })
        })
        .collect();
    let known = target.split(',').all(|part| {
        part.contains('*') || part == STREAM || world.docs.iter().any(|doc| doc.index == part)
    });
    if !known {
        return (
            404,
            json!({"error": {"root_cause": [{"type": "index_not_found_exception",
            "reason": format!("no such index [{target}]")}], "type": "index_not_found_exception",
            "reason": format!("no such index [{target}]")}, "status": 404}),
        );
    }
    for filter in &filters {
        if let Some(range) = filter.pointer("/range/@timestamp") {
            let gte = range["gte"].as_i64();
            let lte = range["lte"].as_i64();
            docs.retain(|doc| {
                gte.is_none_or(|gte| doc.time >= gte) && lte.is_none_or(|lte| doc.time <= lte)
            });
        }
        if let Some(query) = filter
            .pointer("/query_string/query")
            .and_then(Value::as_str)
        {
            if query.contains('(') && !query.contains(')') {
                return (
                    400,
                    json!({"error": {"root_cause": [{"type": "query_shard_exception",
                    "reason": format!("Failed to parse query [{query}]")}],
                    "type": "search_phase_execution_exception", "reason": "all shards failed"},
                    "status": 400}),
                );
            }
            for term in query.split_whitespace().filter(|term| *term != "AND") {
                let term = term.trim_matches('"').to_lowercase();
                docs.retain(|doc| match term.split_once(':') {
                    Some((field, value)) => {
                        let found = field
                            .split('.')
                            .try_fold(&doc.source, |at, key| at.get(key));
                        found
                            .and_then(Value::as_str)
                            .map(str::to_lowercase)
                            .as_deref()
                            == Some(value)
                    }
                    None => doc.source["message"]
                        .as_str()
                        .is_some_and(|message| message.to_lowercase().contains(&term)),
                });
            }
        }
        if let Some(phrase) = filter.get("match_phrase").and_then(Value::as_object) {
            for (field, value) in phrase {
                docs.retain(|doc| {
                    field
                        .split('.')
                        .try_fold(&doc.source, |at, key| at.get(key))
                        == Some(value)
                });
            }
        }
    }
    let descending = body
        .pointer("/sort/0/@timestamp/order")
        .and_then(Value::as_str)
        != Some("asc");
    // As a real server with a `date_nanos` time field: the sort value in nanoseconds, unless the
    // sort asks for it as a date (milliseconds).
    let per_milli = if body.pointer("/sort/0/@timestamp/numeric_type") == Some(&json!("date")) {
        1
    } else {
        1_000_000
    };
    docs.sort_by_key(|doc| doc.time);
    if descending {
        docs.reverse();
    }
    let total = docs.len();
    let size = body["size"]
        .as_u64()
        .and_then(|size| usize::try_from(size).ok())
        .unwrap_or(10);
    let hits: Vec<Value> = docs
        .iter()
        .take(size)
        .map(|doc| {
            json!({"_index": doc.index, "_id": doc.id, "_score": null,
                          "_source": doc.source, "sort": [doc.time * per_milli]})
        })
        .collect();
    (
        200,
        json!({"took": 3, "timed_out": false,
                 "_shards": {"total": 1, "successful": 1, "skipped": 0, "failed": 0},
                 "hits": {"total": {"value": total, "relation": "eq"}, "max_score": null, "hits": hits}}),
    )
}

fn answer(world: &mut World, method: &str, path: &str, body: &str) -> (u16, Value) {
    let (route, _) = path.split_once('?').unwrap_or((path, ""));
    match (method, route) {
        ("GET", "/") => (
            200,
            json!({"name": "made-up-node", "cluster_name": "made-up",
            "version": {"number": "8.17.0", "build_flavor": "default", "lucene_version": "9.12.0"},
            "tagline": "You Know, for Search"}),
        ),
        ("GET", "/_cluster/health") => (
            200,
            json!({"cluster_name": "made-up", "status": "yellow",
            "number_of_nodes": 1, "active_shards_percent_as_number": 60.0}),
        ),
        ("GET", "/_cat/indices") => (200, cat_indices()),
        ("GET", "/_data_stream" | "/_data_stream/logs-app-default") => (200, data_streams()),
        ("GET", "/nginx-access/_settings") => (
            200,
            json!({"nginx-access": {"settings": {"index": {
            "number_of_shards": "1", "number_of_replicas": "0", "creation_date": "1796949750499",
            "lifecycle": {"name": "keep-30-days"}, "provided_name": "nginx-access"}}}}),
        ),
        ("GET", "/nginx-access/_alias") => (200, json!({"nginx-access": {"aliases": {"web": {}}}})),
        ("GET", "/nginx-access/_mapping" | "/.ds-logs-app-default-2026.12.11-000001/_mapping") => (
            200,
            json!({"nginx-access": {"mappings": {"properties": {
                "@timestamp": {"type": "date"},
                "message": {"type": "text", "fields": {"keyword": {"type": "keyword", "ignore_above": 256}}},
                "log": {"properties": {"level": {"type": "keyword"}}}}}}}),
        ),
        ("POST", route) if route.ends_with("/_search") => {
            let target = route.trim_start_matches('/').trim_end_matches("/_search");
            let body: Value = serde_json::from_str(body).unwrap_or_default();
            search(world, target, &body)
        }
        _ => (
            404,
            json!({"error": {"root_cause": [{"reason": format!("no handler for {route}")}]}, "status": 404}),
        ),
    }
}

/// Serves the pretend cluster, a connection each, until the test ends.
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
                let mut authorization = String::new();
                loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line).is_err() || line.trim_end().is_empty() {
                        break;
                    }
                    if let Some((name, value)) = line.trim_end().split_once(": ") {
                        if name.eq_ignore_ascii_case("content-length") {
                            length = value.parse().unwrap_or(0);
                        }
                        if name.eq_ignore_ascii_case("authorization") {
                            value.clone_into(&mut authorization);
                        }
                    }
                }
                let mut sent = vec![0; length];
                let _ = reader.read_exact(&mut sent);
                let mut parts = first.split_whitespace();
                let method = parts.next().unwrap_or_default().to_owned();
                let path = parts.next().unwrap_or_default().to_owned();
                let body = String::from_utf8_lossy(&sent).into_owned();
                let (status, answer) = {
                    let mut world = world.lock().expect("the world");
                    world
                        .asked
                        .push((method.clone(), path.clone(), body.clone()));
                    world.authorization.push(authorization);
                    answer(&mut world, &method, &path, &body)
                };
                let text = answer.to_string();
                let _ = write!(
                    stream,
                    "HTTP/1.1 {status} X\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{text}",
                    text.len()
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

    fn keep_secret(&self, name: &str, value: &str) {
        self.keeper()
            .open()
            .expect("open")
            .set(OWNER, name, value)
            .expect("kept");
    }

    fn settings(&self) -> Value {
        json!({"connections": [{"name": "lab", "address": self.address}]})
    }

    fn start(&self, started_for: StartedFor, settings: Value, locale: &str) -> Client {
        self.start_host(
            started_for,
            settings,
            locale,
            Host::new("elasticsearch", Some(self.keeper())),
        )
    }

    fn start_host(
        &self,
        started_for: StartedFor,
        settings: Value,
        locale: &str,
        host: Host,
    ) -> Client {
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
        self.start(StartedFor::Window, self.settings(), "en")
    }

    fn searches(&self) -> Vec<(String, Value)> {
        self.world.lock().expect("the world").searches()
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

fn cell(rows: &[Row], id: &str, column: &str) -> Value {
    rows.iter()
        .find(|row| row.id == id)
        .unwrap_or_else(|| panic!("no row {id:?}"))
        .cells
        .get(column)
        .cloned()
        .unwrap_or(Value::Null)
}

/// The view's rows once `done` holds of them (the window reads in the background).
fn rows_when(
    client: &mut Client,
    view: &str,
    filter: Option<&str>,
    done: impl Fn(&[Row]) -> bool,
) -> Vec<Row> {
    let until = Instant::now() + WAIT;
    loop {
        let (rows, _) = list(client, view, filter);
        if done(&rows) || Instant::now() > until {
            return rows;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn read_indices(client: &mut Client) -> Vec<Row> {
    rows_when(client, "indices", None, |rows| rows.len() > 1)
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

/// Opens `view`'s log and gathers its lines until `count` came (or the wait ends).
fn log_lines(
    client: &mut Client,
    view: &str,
    item: Option<&str>,
    count: usize,
) -> (String, String, Vec<LogLine>) {
    let opened = client
        .call::<OpenLog>(&params(json!({"view": view, "item": item})))
        .expect("opened");
    let mut lines = Vec::new();
    let until = Instant::now() + WAIT;
    while lines.len() < count && Instant::now() < until {
        for notice in client.notices(Duration::from_millis(100)) {
            if let Notice::LogLines(told) = notice
                && told.stream == opened.stream
            {
                lines.extend(told.lines);
            }
        }
    }
    (opened.stream, opened.title, lines)
}

fn texts(lines: &[LogLine]) -> Vec<String> {
    lines.iter().map(|line| line.text.clone()).collect()
}

fn levels(lines: &[LogLine]) -> Vec<String> {
    lines
        .iter()
        .map(|line| {
            serde_json::to_value(line)
                .expect("JSON")
                .get("level")
                .and_then(Value::as_str)
                .unwrap_or("-")
                .to_owned()
        })
        .collect()
}

fn search_form(target: &str, query: &str, range: &str, most: &str) -> Value {
    json!({"connection": "lab", "target": target, "query": query, "range": range, "most": most})
}

#[test]
fn the_manifest_s_keys_are_free_and_its_views_are_as_designed() {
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
            "indices",
            "search",
            "hits",
            "searches",
            "live"
        ]
    );
    let view = |id: &str| {
        manifest["views"]
            .as_array()
            .and_then(|views| views.iter().find(|view| view["id"] == id))
            .cloned()
            .unwrap_or_default()
    };
    assert_eq!(view("indices")["agents"], "read");
    assert!(
        view("hits").get("agents").is_none(),
        "hits are the person's: agents search themselves"
    );
    for log in ["search", "live"] {
        assert_eq!(
            view(log)["components"],
            json!([{"type": "log", "volume": true}]),
            "{log}"
        );
    }
    let keys: BTreeMap<String, String> = manifest["actions"]
        .as_array()
        .expect("actions")
        .iter()
        .map(|action| {
            (
                action["id"].as_str().unwrap_or_default().to_owned(),
                action["key"].as_str().unwrap_or_default().to_owned(),
            )
        })
        .collect();
    assert_eq!(keys["search_here"], "n");
    assert_eq!(keys["search"], "e");
    assert_eq!(keys["follow"], "p");
    assert_eq!(manifest["tools"][0]["name"], "search");
    assert_eq!(manifest["tools"][0]["readOnly"], true);
    client.shutdown();
}

#[test]
fn indices_and_data_streams_show_as_a_tree_with_their_health() {
    let fixture = Fixture::new();
    let mut client = fixture.window();
    let rows = read_indices(&mut client);
    let lab = id(&["c", "lab"]);
    let stream = id(&["t", "lab", "d:logs-app-default"]);
    let nginx = id(&["t", "lab", "i:nginx-access"]);
    let closed = id(&["t", "lab", "i:old-closed"]);
    assert_eq!(
        ids(&rows),
        [lab.clone(), stream.clone(), nginx.clone(), closed.clone()]
    );
    assert_eq!(
        cell(&rows, &lab, "health"),
        json!({"text": "yellow", "color": "yellow"})
    );
    assert_eq!(
        cell(&rows, &lab, "docs"),
        9,
        "the internal index is not counted"
    );
    assert_eq!(cell(&rows, &stream, "docs"), 6);
    assert_eq!(cell(&rows, &stream, "size"), 42506);
    assert_eq!(cell(&rows, &nginx, "shards"), "1×0");
    assert_eq!(
        cell(&rows, &nginx, "health"),
        json!({"text": "green", "color": "green"})
    );
    assert_eq!(cell(&rows, &closed, "health"), "closed");
    assert_eq!(cell(&rows, &nginx, "created"), 1_796_949_750_499_i64);
    let (_, counts) = list(&mut client, "indices", None);
    assert_eq!(counts.get("All"), Some(&3));
    assert_eq!(
        counts.get("Trouble"),
        Some(&2),
        "the yellow stream and the yellow cluster"
    );
    assert_eq!(counts.get("Internal"), Some(&1));
    let (internal, _) = list(&mut client, "indices", Some("Internal"));
    assert_eq!(
        ids(&internal),
        [lab.clone(), id(&["t", "lab", "i:.kibana_1"])]
    );
    let (trouble, _) = list(&mut client, "indices", Some("Trouble"));
    assert_eq!(ids(&trouble), [lab, stream]);
    let stats = client
        .call::<GetStats>(&params(json!({"view": "indices"})))
        .expect("stats");
    let stats = serde_json::to_value(&stats).expect("JSON");
    let values: Vec<(String, i64)> = stats["stats"]
        .as_array()
        .expect("stats")
        .iter()
        .map(|stat| {
            (
                stat["label"].as_str().unwrap_or_default().to_owned(),
                stat["value"].as_i64().unwrap_or(-1),
            )
        })
        .collect();
    assert_eq!(
        values,
        [
            ("Connections".to_owned(), 1),
            ("Failing".to_owned(), 0),
            ("Indices".to_owned(), 3),
            ("Trouble".to_owned(), 1)
        ]
    );
    client.shutdown();
}

#[test]
fn an_index_s_and_a_stream_s_details_are_read_when_asked() {
    let fixture = Fixture::new();
    let mut client = fixture.window();
    read_indices(&mut client);
    let nginx = details(&mut client, "indices", &id(&["t", "lab", "i:nginx-access"]));
    assert_eq!(nginx.title, "nginx-access");
    assert_eq!(field(&nginx, "Kind"), "index");
    assert_eq!(field(&nginx, "Replicas"), "0");
    assert_eq!(field(&nginx, "Lifecycle policy"), "keep-30-days");
    let text = nginx.text.clone();
    assert!(text.contains("Aliases\n  web"), "{text}");
    assert!(
        text.contains("  log.level  keyword") && text.contains("  @timestamp  date"),
        "{text}"
    );
    let stream = details(
        &mut client,
        "indices",
        &id(&["t", "lab", "d:logs-app-default"]),
    );
    assert_eq!(field(&stream, "Kind"), "data stream");
    assert_eq!(field(&stream, "Lifecycle policy"), "logs");
    assert!(
        stream
            .text
            .contains(&format!("Backing indices\n  {BACKING}"))
    );
    let lab = details(&mut client, "indices", &id(&["c", "lab"]));
    assert_eq!(field(&lab, "Version"), "Elasticsearch 8.17.0");
    assert_eq!(field(&lab, "Time field"), "@timestamp");
    client.shutdown();
}

#[test]
#[allow(clippy::too_many_lines)]
fn a_search_is_a_log_with_its_levels_and_a_table_of_its_hits() {
    let fixture = Fixture::new();
    let mut client = fixture.window();
    read_indices(&mut client);
    let done = act(
        &mut client,
        "indices",
        "search_here",
        Some(&id(&["t", "lab", "d:logs-app-default"])),
        json!({"query": "", "range": "1 hour", "most": "500"}),
    )
    .expect("searched");
    assert!(
        done.note
            .as_deref()
            .is_some_and(|note| note.starts_with("6 hits")),
        "{:?}",
        done.note
    );
    let open = done.open.expect("opens the log");
    assert_eq!(open.view, "search");
    let (path, body) = fixture.searches().last().cloned().expect("a search");
    assert_eq!(path, "/logs-app-default/_search");
    assert_eq!(body["size"], 500);
    assert_eq!(
        body["sort"],
        json!([{"@timestamp": {"order": "desc", "unmapped_type": "date", "numeric_type": "date"}}])
    );
    let range = &body["query"]["bool"]["filter"][0]["range"]["@timestamp"];
    let span =
        range["lte"].as_i64().unwrap_or_default() - range["gte"].as_i64().unwrap_or_default();
    assert_eq!(span, 60 * MINUTE, "an hour");

    let (_, title, lines) = log_lines(&mut client, "search", Some(&open.item), 6);
    assert!(
        title.starts_with("logs-app-default · everything · 6 hits"),
        "{title}"
    );
    assert_eq!(
        texts(&lines)[0],
        "handled request 1 in 40 ms",
        "oldest first"
    );
    assert_eq!(
        levels(&lines),
        ["info", "error", "warn", "info", "info", "error"]
    );
    assert_eq!(lines[1].source.as_deref(), Some("worker"));
    assert!(lines.windows(2).all(|pair| pair[0].time <= pair[1].time));

    let (hits, counts) = list(&mut client, "hits", None);
    assert_eq!(hits.len(), 6);
    assert_eq!(
        hits[0].cells["message"], "timeout talking to db-2 after 5000 ms (made up)",
        "newest first"
    );
    assert_eq!(serde_json::to_value(&hits[0]).expect("JSON")["tone"], "red");
    assert_eq!(counts.get("Errors"), Some(&2));
    assert_eq!(counts.get("Warnings"), Some(&1));
    let (errors, _) = list(&mut client, "hits", Some("Errors"));
    assert_eq!(errors.len(), 2);
    let hit = details(&mut client, "hits", &hits[0].id);
    assert_eq!(field(&hit, "Level"), "error");
    assert_eq!(field(&hit, "From"), BACKING);
    let text = hit.text;
    assert!(
        text.contains("service.name: worker") && text.contains("host.name: made-up-host"),
        "{text}"
    );

    // A query narrows it; the form opens filled with the last search.
    let done = act(
        &mut client,
        "hits",
        "search",
        None,
        search_form("logs-*", "log.level:error", "6 hours", "50"),
    )
    .expect("searched");
    assert!(
        done.note
            .as_deref()
            .is_some_and(|note| note.starts_with("2 hits")),
        "{:?}",
        done.note
    );
    let (_, body) = fixture.searches().last().cloned().expect("a search");
    assert_eq!(
        body["query"]["bool"]["filter"][1]["query_string"]["query"],
        "log.level:error"
    );
    let manifest = client
        .notices(Duration::from_millis(500))
        .into_iter()
        .filter_map(|notice| match notice {
            Notice::ManifestChanged(manifest) => {
                Some(serde_json::to_value(&*manifest).expect("JSON"))
            }
            _ => None,
        })
        .next_back()
        .expect("the manifest again, the form filled");
    let form = manifest["actions"]
        .as_array()
        .and_then(|actions| actions.iter().find(|action| action["id"] == "search"))
        .map(|action| action["input"]["form"]["fields"].clone())
        .expect("the search form");
    let value = |id: &str| {
        form.as_array()
            .and_then(|fields| fields.iter().find(|field| field["id"] == id))
            .map(|field| field["value"].clone())
            .unwrap_or_default()
    };
    assert_eq!(
        (
            value("target"),
            value("query"),
            value("range"),
            value("most")
        ),
        (
            json!("logs-*"),
            json!("log.level:error"),
            json!("6 hours"),
            json!("50")
        )
    );

    let (searches, _) = list(&mut client, "searches", None);
    assert_eq!(searches.len(), 2);
    assert_eq!(searches[0].cells["query"], "log.level:error");
    assert_eq!(searches[0].cells["range"], "6 hours");
    assert_eq!(searches[0].cells["hits"], 2);

    // A most outside 50 to 5000, a range not offered, no target: refused before any search.
    let before = fixture.searches().len();
    for (form, said) in [
        (
            search_form("logs-*", "", "1 hour", "10"),
            "Most hits is a number from 50 to 5000",
        ),
        (
            search_form("logs-*", "", "2 hours", "500"),
            "The range is one of the choices given",
        ),
        (search_form("", "", "1 hour", "500"), "A target is needed"),
        (
            json!({"connection": "nope", "target": "x"}),
            "No connection named nope",
        ),
    ] {
        let refused = act(&mut client, "search", "search", None, form).expect_err("refused");
        assert!(refused.to_string().contains(said), "{refused}");
    }
    assert_eq!(fixture.searches().len(), before);
    client.shutdown();
}

#[test]
fn what_the_server_refuses_is_said_in_its_own_words() {
    let fixture = Fixture::new();
    let mut client = fixture.window();
    read_indices(&mut client);
    let refused = act(
        &mut client,
        "search",
        "search",
        None,
        search_form("logs-*", "level:(error", "1 hour", "500"),
    )
    .expect_err("refused");
    assert!(
        refused
            .to_string()
            .contains("answered 400: Failed to parse query [level:(error]"),
        "{refused}"
    );
    let refused = act(
        &mut client,
        "search",
        "search",
        None,
        search_form("nothing-here", "", "1 hour", "500"),
    )
    .expect_err("refused");
    assert!(
        refused
            .to_string()
            .contains("answered 404: no such index [nothing-here]"),
        "{refused}"
    );
    let (searches, _) = list(&mut client, "searches", None);
    assert!(searches.is_empty(), "a failed search is not kept");
    client.shutdown();
}

#[test]
fn around_a_hit_are_its_source_s_lines_before_and_after() {
    let fixture = Fixture::new();
    let mut client = fixture.window();
    read_indices(&mut client);
    act(
        &mut client,
        "search",
        "search",
        None,
        search_form("logs-app-default", "", "1 hour", "500"),
    )
    .expect("searched");
    let (hits, _) = list(&mut client, "hits", Some("Errors"));
    // The older error, of worker, 40 minutes ago: worker wrote also at 10 and 5 minutes ago.
    let older = hits.last().expect("an error").id.clone();
    let done = act(&mut client, "hits", "around", Some(&older), json!({})).expect("around");
    let open = done.open.expect("opens the log");
    let (_, title, lines) = log_lines(&mut client, "search", Some(&open.item), 3);
    assert!(
        title.starts_with("Around ") && title.ends_with(BACKING),
        "{title}"
    );
    assert_eq!(
        texts(&lines),
        [
            "timeout talking to db-1 after 5000 ms (made up)",
            "job 8 done",
            "timeout talking to db-2 after 5000 ms (made up)"
        ]
    );
    let asked: Vec<Value> = fixture
        .searches()
        .into_iter()
        .rev()
        .take(2)
        .map(|(_, body)| body)
        .collect();
    for body in &asked {
        assert_eq!(
            body["query"]["bool"]["filter"][1],
            json!({"match_phrase": {"service.name": "worker"}})
        );
        assert_eq!(body["size"], 51);
    }
    let refused =
        act(&mut client, "hits", "around", Some("h\u{1f}99"), json!({})).expect_err("no hit");
    assert!(refused.to_string().contains("no longer there"), "{refused}");
    client.shutdown();
}

#[test]
fn a_followed_search_tells_each_new_hit_once_until_closed() {
    let fixture = Fixture::new();
    let mut client = fixture.window();
    read_indices(&mut client);
    act(
        &mut client,
        "search",
        "search",
        None,
        search_form("logs-app-default", "", "1 hour", "500"),
    )
    .expect("searched");
    let done = act(&mut client, "search", "follow", None, json!({})).expect("follows");
    let open = done.open.expect("opens live");
    assert_eq!(open.view, "live");
    let (stream, title, lines) = log_lines(&mut client, "live", Some(&open.item), 6);
    assert_eq!(title, "Live · logs-app-default");
    assert_eq!(lines.len(), 6, "the hour first");
    fixture.world.lock().expect("the world").add(
        BACKING,
        0,
        "api",
        "error",
        "a new made-up failure",
    );
    let mut more = Vec::new();
    let until = Instant::now() + WAIT;
    while more.is_empty() && Instant::now() < until {
        for notice in client.notices(Duration::from_millis(100)) {
            if let Notice::LogLines(told) = notice
                && told.stream == stream
            {
                more.extend(told.lines);
            }
        }
    }
    assert_eq!(texts(&more), ["a new made-up failure"]);
    // Two more rounds: the same hit is not told again.
    std::thread::sleep(Duration::from_millis(4500));
    let again: Vec<LogLine> = client
        .notices(Duration::from_millis(100))
        .into_iter()
        .filter_map(|notice| match notice {
            Notice::LogLines(told) if told.stream == stream => Some(told.lines),
            _ => None,
        })
        .flatten()
        .collect();
    assert!(again.is_empty(), "{:?}", texts(&again));
    client
        .call::<CloseLog>(&params(json!({"stream": stream})))
        .expect("closed");
    std::thread::sleep(Duration::from_millis(300));
    let asked = fixture.searches().len();
    std::thread::sleep(Duration::from_millis(4500));
    assert_eq!(
        fixture.searches().len(),
        asked,
        "no search after the log closed"
    );
    client.shutdown();
}

#[test]
fn searches_are_kept_forgotten_and_still_there_after_a_restart() {
    let fixture = Fixture::new();
    let mut client = fixture.window();
    read_indices(&mut client);
    for query in ["timeout", "job", "paid"] {
        act(
            &mut client,
            "search",
            "search",
            None,
            search_form("logs-*", query, "1 hour", "500"),
        )
        .expect("searched");
    }
    let (searches, _) = list(&mut client, "searches", None);
    let queries: Vec<&Value> = searches.iter().map(|row| &row.cells["query"]).collect();
    assert_eq!(queries, ["paid", "job", "timeout"]);
    let keep = searches[2].id.clone();
    let done = act(&mut client, "searches", "keep", Some(&keep), json!({})).expect("kept");
    assert_eq!(done.note.as_deref(), Some("Kept: it stays in the list"));
    let done = act(
        &mut client,
        "searches",
        "forget",
        Some(&searches[1].id),
        json!({}),
    )
    .expect("forgotten");
    assert_eq!(done.note.as_deref(), Some("Forgotten"));
    let done = act(&mut client, "searches", "again", Some(&keep), json!({})).expect("again");
    assert!(
        done.note
            .as_deref()
            .is_some_and(|note| note.starts_with("2 hits")),
        "{:?}",
        done.note
    );
    client.shutdown();

    let mut client = fixture.window();
    let (searches, _) = list(&mut client, "searches", None);
    let kept: Vec<(Value, Value)> = searches
        .iter()
        .map(|row| {
            (
                row.cells["query"].clone(),
                row.cells.get("kept").cloned().unwrap_or(Value::Null),
            )
        })
        .collect();
    assert_eq!(
        kept,
        [
            (json!("timeout"), Value::Null),
            (json!("paid"), Value::Null),
            (json!("timeout"), json!("Kept"))
        ],
        "the kept one stays beside the same search made again"
    );
    let file = std::fs::read_to_string(fixture.data().join("searches.json")).expect("kept");
    assert!(
        !file.contains("made up"),
        "no hit is written to disk: {file}"
    );
    client.shutdown();
}

#[test]
fn a_connection_is_read_before_it_is_added_and_keeps_only_its_secret_s_name() {
    let fixture = Fixture::new();
    fixture.keep_secret("lab2-password", "made-up-password");
    let mut client = fixture.start(StartedFor::Window, json!({}), "en");
    let closed = TcpListener::bind("127.0.0.1:0").expect("a port");
    let nothing = format!("http://{}", closed.local_addr().expect("its address"));
    drop(closed);
    for (address, said) in [
        (
            "es.test:9200",
            "The address starts with http:// or https://",
        ),
        (nothing.as_str(), "Nothing took the connection"),
    ] {
        let refused = client
            .call::<AddSource>(&params(json!({"view": "connections", "fields": {
                "name": "lab2", "address": address}})))
            .expect_err("refused");
        assert!(refused.to_string().contains(said), "{refused}");
    }
    let added = client
        .call::<AddSource>(&params(json!({"view": "connections", "fields": {
            "name": "lab2", "address": fixture.address, "user": "reader",
            "password": {"secret": "lab2-password"}, "tls": "on"}})))
        .expect("added");
    assert_eq!(added.id, "lab2");
    let kept = std::fs::read_to_string(fixture.data().join("connections.json")).expect("kept");
    assert!(
        kept.contains("lab2-password") && !kept.contains("made-up-password"),
        "{kept}"
    );
    let authorization = fixture
        .world
        .lock()
        .expect("the world")
        .authorization
        .last()
        .cloned();
    // reader:made-up-password
    assert_eq!(
        authorization.as_deref(),
        Some("Basic cmVhZGVyOm1hZGUtdXAtcGFzc3dvcmQ=")
    );
    let rows = rows_when(&mut client, "indices", None, |rows| rows.len() > 1);
    assert_eq!(rows[0].id, id(&["c", "lab2"]));
    let listed = client
        .call::<ListSources>(&params(json!({"view": "connections"})))
        .expect("listed");
    assert_eq!(listed.sources.len(), 1);
    client
        .call::<UpdateSource>(&params(json!({"view": "connections", "id": "lab2",
            "fields": {"time_field": "event.created"}})))
        .expect("changed");
    let kept = std::fs::read_to_string(fixture.data().join("connections.json")).expect("kept");
    assert!(kept.contains("event.created"), "{kept}");
    client
        .call::<RemoveSource>(&params(json!({"view": "connections", "id": "lab2"})))
        .expect("removed");
    let listed = client
        .call::<ListSources>(&params(json!({"view": "connections"})))
        .expect("listed");
    assert_eq!(listed.sources.len(), 0);
    client.shutdown();

    // One the settings name cannot be removed here; its password comes from the environment.
    let mut client = fixture.start(
        StartedFor::Window,
        json!({"connections": [{"name": "lab", "address": fixture.address, "password_env": "UT_ES_TEST_UNSET_VARIABLE"}]}),
        "en",
    );
    let rows = rows_when(&mut client, "indices", None, |rows| {
        rows.first().is_some_and(|row| {
            row.cells["state"]
                .as_str()
                .is_some_and(|state| state.starts_with("failed"))
        })
    });
    assert!(
        rows[0].cells["state"]
            .as_str()
            .unwrap_or_default()
            .contains("UT_ES_TEST_UNSET_VARIABLE is not set"),
        "{:?}",
        rows[0].cells
    );
    let refused = client
        .call::<RemoveSource>(&params(json!({"view": "connections", "id": "lab"})))
        .expect_err("refused");
    assert!(refused.to_string().contains("in the settings"), "{refused}");
    client.shutdown();
}

/// A run for agents where the person answers `answer` (none: they cannot be asked).
fn agents(
    fixture: &Fixture,
    answer: Option<Answer>,
    settings: Value,
) -> (Client, Confirm, Arc<Mutex<Vec<String>>>) {
    let asked = Arc::new(Mutex::new(Vec::new()));
    let seen = Arc::clone(&asked);
    let confirm = answer.map_or_else(Confirm::default, |answer| {
        Confirm::by(Arc::new(move |message: &str| {
            seen.lock().expect("asked").push(message.to_owned());
            answer
        }))
    });
    let host = Host::new("elasticsearch", Some(fixture.keeper())).asking(confirm.clone());
    let client = fixture.start_host(StartedFor::Tools, settings, "en", host);
    (client, confirm, asked)
}

#[allow(clippy::needless_pass_by_value)]
fn call(client: &mut Client, confirm: &Confirm, arguments: Value) -> (bool, String) {
    confirm.open_for("Elasticsearch (elasticsearch)".into());
    let done: ToolDone = client
        .call::<CallTool>(&params(json!({"name": "search", "arguments": arguments})))
        .expect("called");
    confirm.close();
    let text = done
        .content
        .iter()
        .map(|piece| piece.text.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    (done.is_error, text)
}

#[test]
fn agents_search_only_when_the_person_says_yes() {
    let fixture = Fixture::new();
    let arguments = json!({"target": "logs-*", "query": "timeout", "minutes": 120});
    let (mut client, confirm, asked) = agents(&fixture, Some(Answer::No), fixture.settings());
    let (error, text) = call(&mut client, &confirm, arguments.clone());
    assert!(error && text.contains("said no"), "{text}");
    assert!(fixture.searches().is_empty(), "nothing searched");
    let question = asked.lock().expect("asked")[0].clone();
    assert!(
        question.contains("Search the logs of lab (logs-*) for timeout over the last 120 minutes"),
        "{question}"
    );
    let refused = act(
        &mut client,
        "search",
        "search",
        None,
        search_form("logs-*", "", "1 hour", "500"),
    )
    .expect_err("agents only read");
    assert!(
        refused.to_string().contains("Agents only read here"),
        "{refused}"
    );
    client.shutdown();

    let (mut client, confirm, _) = agents(&fixture, Some(Answer::Yes), fixture.settings());
    let (error, text) = call(&mut client, &confirm, arguments.clone());
    assert!(!error, "{text}");
    assert!(
        text.starts_with("2 hits of logs-* on lab over the last 120 minutes, newest first."),
        "{text}"
    );
    assert!(
        text.contains(
            " error [worker] timeout talking to db-2 after 5000 ms (made up) (.ds-logs-app-default"
        ),
        "{text}"
    );
    client.shutdown();

    let (mut client, confirm, asked) = agents(&fixture, None, fixture.settings());
    let (error, text) = call(&mut client, &confirm, arguments.clone());
    assert!(error && text.contains("cannot be asked"), "{text}");
    assert!(asked.lock().expect("asked").is_empty());
    client.shutdown();

    let mut free = fixture.settings();
    free["agents_search"] = json!("free");
    let (mut client, confirm, asked) = agents(&fixture, None, free);
    let (error, text) = call(&mut client, &confirm, arguments);
    assert!(!error && text.starts_with("2 hits"), "{text}");
    assert!(
        asked.lock().expect("asked").is_empty(),
        "not asked when free"
    );
    let rows = rows_when(&mut client, "indices", None, |rows| rows.len() > 1);
    assert_eq!(rows.len(), 4, "agents read the indices: read when asked");
    client.shutdown();
}

#[test]
fn the_window_speaks_chinese_when_the_person_does() {
    let fixture = Fixture::new();
    let mut client = fixture.start(StartedFor::Window, fixture.settings(), "zh-CN");
    let manifest = serde_json::to_value(&client.manifest).expect("JSON");
    let titles: Vec<&str> = manifest["views"]
        .as_array()
        .expect("views")
        .iter()
        .filter_map(|view| view["title"].as_str())
        .collect();
    assert_eq!(titles, ["连接", "索引", "搜索", "命中", "搜索记录", "实时"]);
    read_indices(&mut client);
    let done = act(
        &mut client,
        "search",
        "search",
        None,
        json!({"connection": "lab", "target": "logs-*", "range": "1 小时", "most": "500"}),
    )
    .expect("searched");
    assert!(
        done.note
            .as_deref()
            .is_some_and(|note| note.starts_with("6 条")),
        "{:?}",
        done.note
    );
    let refused = act(
        &mut client,
        "search",
        "search",
        None,
        json!({"connection": "lab", "target": "logs-*", "most": "9"}),
    )
    .expect_err("refused");
    assert!(refused.to_string().contains("最多条数"), "{refused}");
    client.shutdown();
}

/// A run for agents takes the kept connections as the window does: one edited by hand into one
/// that cannot be used, or under a name the settings hold, is left out of both.
#[test]
fn agents_see_the_connections_the_window_reads() {
    let fixture = Fixture::new();
    std::fs::create_dir_all(fixture.data()).expect("a folder");
    std::fs::write(
        fixture.data().join("connections.json"),
        json!([
            {"name": "usable", "address": fixture.address},
            {"name": "broken", "address": "not an address"},
            {"name": "lab", "address": "http://127.0.0.1:1"}
        ])
        .to_string(),
    )
    .expect("written");
    let tops = |client: &mut Client| {
        let rows = rows_when(client, "indices", None, |rows| {
            rows.iter().filter(|row| row.parent.is_none()).count() >= 2
        });
        let mut ids: Vec<String> = rows
            .iter()
            .filter(|row| row.parent.is_none())
            .map(|row| row.id.clone())
            .collect();
        ids.sort();
        ids
    };
    let mut window = fixture.start(StartedFor::Window, fixture.settings(), "en");
    let in_window = tops(&mut window);
    window.shutdown();
    let mut agents = fixture.start(StartedFor::Tools, fixture.settings(), "en");
    let for_agents = tops(&mut agents);
    agents.shutdown();
    assert_eq!(in_window.len(), 2, "{in_window:?}");
    assert_eq!(for_agents, in_window);
}
