//! The plugin as UnifyTerm runs it: started and spoken to by UnifyTerm's own client
//! (`unifyterm-plugin`), reading pretend logs: a journal (`examples/fake_journalctl`,
//! `fake_systemctl`) and macOS's unified log (`examples/fake_log`), shaped as the real ones write
//! them; and on Windows this machine's own event logs, read only. Every name here is made up.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use unifyterm_plugin::client::Client;
use unifyterm_plugin::confirm::{Answer, Confirm};
use unifyterm_plugin::host::Host;
use unifyterm_plugin::types::{
    ActionDone, HostInfo, InitializeParams, LogLine, Row, RowDetails, StartedFor, ToolDone,
};
use unifyterm_plugin::wire::{CallTool, CloseLog, GetRow, ListRows, Notice, OpenLog, RunAction};

const WAIT: Duration = Duration::from_secs(20);
const SEP: char = '\u{1f}';
const MINUTE: i64 = 60_000;

fn plugin() -> String {
    env!("CARGO_BIN_EXE_unifyterm-syslog").to_owned()
}

fn fake(name: &str) -> PathBuf {
    Path::new(env!("CARGO_BIN_EXE_unifyterm-syslog"))
        .parent()
        .expect("its folder")
        .join("examples")
        .join(format!("{name}{}", std::env::consts::EXE_SUFFIX))
}

fn id(parts: &[&str]) -> String {
    parts.join(&SEP.to_string())
}

fn now() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

/// `rows/list` answered as sent, every field kept.
struct RowsAsSent;

impl unifyterm_plugin::wire::Call for RowsAsSent {
    const METHOD: &'static str = "rows/list";
    type Params = unifyterm_plugin::types::ItemsListParams;
    type Answer = Value;
}

fn params<T: serde::de::DeserializeOwned>(value: Value) -> T {
    serde_json::from_value(value).expect("params")
}

/// A journal record, `ago` milliseconds old.
fn record(ago: i64, priority: u8, unit: Option<&str>, identifier: &str, message: &str) -> Value {
    let micros = (now() - ago) * 1000;
    let mut record = json!({
        "__CURSOR": format!("s=made-up;t={micros:x};m={identifier}"),
        "__REALTIME_TIMESTAMP": micros.to_string(),
        "PRIORITY": priority.to_string(),
        "SYSLOG_IDENTIFIER": identifier,
        "MESSAGE": message,
        "_PID": "4242",
        "_TRANSPORT": "syslog"
    });
    if let Some(unit) = unit {
        record["_SYSTEMD_UNIT"] = json!(unit);
    }
    record
}

/// A unified log record, `ago` milliseconds old.
fn mac_record(ago: i64, kind: &str, process: &str, message: &str) -> Value {
    let at = chrono::DateTime::from_timestamp_millis(now() - ago)
        .expect("a time")
        .with_timezone(&chrono::Local)
        .format("%Y-%m-%d %H:%M:%S%.6f%z")
        .to_string();
    json!({"timezoneName": "", "messageType": kind, "eventType": "logEvent", "source": null,
           "subsystem": "com.example.made-up", "category": "core", "threadID": 7,
           "processImagePath": format!("/usr/libexec/{process}"), "senderImagePath": format!("/usr/libexec/{process}"),
           "timestamp": at, "machTimestamp": now() - ago, "traceID": 1, "processID": 42,
           "eventMessage": message, "backtrace": {"frames": []}})
}

struct Fixture {
    folder: tempfile::TempDir,
}

impl Fixture {
    fn new() -> Self {
        let fixture = Self {
            folder: tempfile::tempdir().expect("a folder"),
        };
        fixture.write(
            "journal.json",
            &json!([
                record(
                    30 * 60 * MINUTE,
                    3,
                    Some("made-up-web.service"),
                    "made-up-web",
                    "an old failure"
                ),
                record(30 * MINUTE, 3, None, "made-up-cron", "job 42 failed"),
                record(
                    20 * MINUTE,
                    4,
                    Some("made-up-api.service"),
                    "made-up-api",
                    "slow answer from db-7"
                ),
                record(
                    10 * MINUTE,
                    3,
                    Some("made-up-api.service"),
                    "made-up-api",
                    "connection to db-7 failed after 1234 ms"
                ),
                record(
                    5 * MINUTE,
                    3,
                    Some("made-up-api.service"),
                    "made-up-api",
                    "connection to db-7 failed after 987 ms"
                ),
                record(
                    2 * MINUTE,
                    6,
                    Some("made-up-web.service"),
                    "made-up-web",
                    "served / to 10.0.0.9"
                ),
                record(
                    MINUTE,
                    6,
                    Some("made-up-web.service"),
                    "made-up-web",
                    "served /about to 10.0.0.9"
                )
            ]),
        );
        fixture.write("units.json", &json!({"made-up-api.service": {
            "Description": "Made-up API", "ActiveState": "failed", "SubState": "failed", "NRestarts": "3"}}));
        fixture.write(
            "log.json",
            &json!([
                mac_record(
                    50 * MINUTE,
                    "Error",
                    "madeupd",
                    "cannot reach the made-up server"
                ),
                mac_record(
                    20 * MINUTE,
                    "Fault",
                    "madeupd",
                    "the made-up cache is corrupt"
                ),
                mac_record(10 * MINUTE, "Default", "madeupd", "started again"),
                mac_record(5 * MINUTE, "Info", "otherd", "a quiet made-up note"),
                mac_record(
                    2 * MINUTE,
                    "Error",
                    "otherd",
                    "otherd lost its made-up peer"
                )
            ]),
        );
        fixture
    }

    fn dir(&self) -> &Path {
        self.folder.path()
    }

    fn write(&self, file: &str, value: &Value) {
        std::fs::write(
            self.dir().join(file),
            serde_json::to_string(value).expect("JSON"),
        )
        .expect("written");
    }

    fn calls(&self) -> Vec<Vec<String>> {
        std::fs::read_to_string(self.dir().join("calls.jsonl"))
            .unwrap_or_default()
            .lines()
            .filter_map(|line| serde_json::from_str(line).ok())
            .collect()
    }

    fn program(&self, name: &str) -> Value {
        json!([
            fake(name).to_string_lossy(),
            "--fake-dir",
            self.dir().to_string_lossy()
        ])
    }

    fn journal(&self) -> Value {
        json!({"system": "journal", "journalctl": self.program("fake_journalctl"),
               "systemctl": self.program("fake_systemctl")})
    }

    fn macos(&self) -> Value {
        json!({"system": "macos", "log": self.program("fake_log")})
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
            data_dir: self.dir().join("data"),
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

    fn window(&self, settings: Value) -> Client {
        self.start(
            StartedFor::Window,
            settings,
            "en",
            Host::new("syslog", None),
        )
    }
}

fn list(
    client: &mut Client,
    view: &str,
    filter: Option<&str>,
) -> (Vec<Row>, std::collections::BTreeMap<String, u64>) {
    let until = Instant::now() + WAIT;
    loop {
        match client.call::<ListRows>(&params(json!({"view": view, "filter": filter}))) {
            Ok(listed) => return (listed.rows, listed.counts),
            Err(error) if Instant::now() < until && error.to_string().contains('…') => {
                std::thread::sleep(Duration::from_millis(100));
            }
            Err(error) => panic!("{view}: {error:#}"),
        }
    }
}

fn cell(rows: &[Row], id: &str, column: &str) -> Value {
    rows.iter()
        .find(|row| row.id == id)
        .unwrap_or_else(|| {
            panic!(
                "no row {id:?} in {:?}",
                rows.iter().map(|row| &row.id).collect::<Vec<_>>()
            )
        })
        .cells
        .get(column)
        .cloned()
        .unwrap_or(Value::Null)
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

/// The lines told on `stream` until `count` came, or the wait ended.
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

fn open(client: &mut Client, item: Option<&str>, count: usize) -> (String, String, Vec<LogLine>) {
    let opened = client
        .call::<OpenLog>(&params(json!({"view": "log", "item": item})))
        .expect("opened");
    let lines = told(client, &opened.stream, count);
    (opened.stream, opened.title, lines)
}

fn texts(lines: &[LogLine]) -> Vec<&str> {
    lines.iter().map(|line| line.text.as_str()).collect()
}

fn tool_text(done: &ToolDone) -> String {
    done.content
        .iter()
        .map(|piece| piece.text.as_str())
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn the_manifest_s_keys_are_free_and_its_views_are_as_designed() {
    let fixture = Fixture::new();
    let client = fixture.window(fixture.journal());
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
    assert_eq!(views, ["sources", "errors", "log"]);
    assert_eq!(
        manifest["views"][2]["components"][0],
        json!({"type": "log", "volume": true})
    );
    assert_eq!(manifest["tools"][0]["name"], "lines");
    client.shutdown();
}

#[test]
fn the_journal_s_sources_and_errors_are_counted_and_grouped() {
    let fixture = Fixture::new();
    let mut client = fixture.window(fixture.journal());
    let (sources, counts) = list(&mut client, "sources", None);
    let ids: Vec<&str> = sources.iter().map(|row| row.id.as_str()).collect();
    assert_eq!(
        ids,
        [
            id(&["s", "made-up-api.service"]),
            id(&["s", "made-up-web.service"]),
            id(&["s", "made-up-cron"])
        ],
        "units first, then identifiers"
    );
    let api = id(&["s", "made-up-api.service"]);
    assert_eq!(
        (
            cell(&sources, &api, "errors"),
            cell(&sources, &api, "warnings")
        ),
        (json!(2), json!(1))
    );
    let web = id(&["s", "made-up-web.service"]);
    assert_eq!(
        cell(&sources, &web, "errors"),
        0,
        "a day-old error is not counted"
    );
    assert_eq!(
        (counts["All"], counts["Failing"], counts["Quiet"]),
        (3, 2, 1)
    );
    let shown = details(&mut client, "sources", &api);
    assert_eq!(field(&shown, "ActiveState"), "failed");
    assert_eq!(field(&shown, "NRestarts"), "3");
    assert!(
        shown
            .text
            .contains("connection to db-7 failed after 987 ms"),
        "{}",
        shown.text
    );

    let (errors, counts) = list(&mut client, "errors", None);
    assert_eq!(
        (counts["All"], counts["Errors"], counts["Warnings"]),
        (3, 2, 1)
    );
    let api_error = errors
        .iter()
        .find(|row| row.cells["message"] == "connection to db-7 failed after 987 ms")
        .expect("the two failures, one group");
    assert_eq!(api_error.cells["times"], 2);
    assert_eq!(
        api_error.cells["level"],
        json!({"text": "error", "color": "red"})
    );
    let group = details(&mut client, "errors", &api_error.id);
    assert!(
        group
            .text
            .starts_with("The message\nconnection to db-7 failed after 987 ms"),
        "{}",
        group.text
    );
    assert!(
        group.text.contains("When it came (the last 2)") && group.text.contains("_PID: 4242"),
        "{}",
        group.text
    );
    assert_eq!(field(&group, "Times"), "2");
    client.shutdown();
}

/// Two sources' logs followed at once (`ut plugin serve` opens one for each web page): each
/// stream has its own source's lines, and closing one leaves the other followed.
#[test]
fn two_logs_followed_at_once_keep_their_own_lines_and_close_apart() {
    let fixture = Fixture::new();
    let mut client = fixture.window(fixture.journal());
    list(&mut client, "sources", None);
    let web = id(&["s", "made-up-web.service"]);
    let api = id(&["s", "made-up-api.service"]);
    let (web_stream, _, web_lines) = open(&mut client, Some(&web), 2);
    let (api_stream, _, _) = open(&mut client, Some(&api), 1);
    assert_ne!(web_stream, api_stream, "two streams");
    assert_eq!(
        texts(&web_lines),
        ["served / to 10.0.0.9", "served /about to 10.0.0.9"]
    );
    let push = |lines: &[(&str, &str, &str)]| {
        let mut journal: Vec<Value> = serde_json::from_str(
            &std::fs::read_to_string(fixture.dir().join("journal.json")).expect("read"),
        )
        .expect("JSON");
        for (unit, ident, text) in lines {
            journal.push(record(0, 6, Some(unit), ident, text));
        }
        fixture.write("journal.json", &json!(journal));
    };
    let take = |client: &mut Client, web_told: &mut Vec<String>, api_told: &mut Vec<String>| {
        for notice in client.notices(Duration::from_millis(100)) {
            if let Notice::LogLines(told) = notice {
                let texts = told.lines.into_iter().map(|line| line.text);
                if told.stream == web_stream {
                    web_told.extend(texts);
                } else if told.stream == api_stream {
                    api_told.extend(texts);
                }
            }
        }
    };
    let has = |told: &[String], text: &str| told.iter().any(|t| t == text);

    // A line of each comes to its own stream only.
    push(&[
        ("made-up-web.service", "made-up-web", "web later"),
        ("made-up-api.service", "made-up-api", "api later"),
    ]);
    let (mut web_told, mut api_told) = (Vec::new(), Vec::new());
    let until = Instant::now() + WAIT;
    while !(has(&web_told, "web later") && has(&api_told, "api later")) {
        assert!(
            Instant::now() < until,
            "both told: {web_told:?} {api_told:?}"
        );
        take(&mut client, &mut web_told, &mut api_told);
    }
    assert!(!has(&web_told, "api later"), "{web_told:?}");
    assert!(!has(&api_told, "web later"), "{api_told:?}");

    // One closed: the other is still followed, the closed one told nothing more.
    client
        .call::<CloseLog>(&params(json!({"stream": web_stream})))
        .expect("closed");
    std::thread::sleep(Duration::from_millis(500));
    take(&mut client, &mut web_told, &mut api_told);
    let web_before = web_told.len();
    push(&[
        ("made-up-web.service", "made-up-web", "web after close"),
        ("made-up-api.service", "made-up-api", "api after close"),
    ]);
    let until = Instant::now() + WAIT;
    while !has(&api_told, "api after close") {
        assert!(
            Instant::now() < until,
            "the open one still told: {api_told:?}"
        );
        take(&mut client, &mut web_told, &mut api_told);
    }
    std::thread::sleep(Duration::from_millis(500));
    take(&mut client, &mut web_told, &mut api_told);
    assert_eq!(web_told.len(), web_before, "closed: {web_told:?}");
    client
        .call::<CloseLog>(&params(json!({"stream": api_stream})))
        .expect("closed");
    client.shutdown();
}

#[test]
#[allow(clippy::too_many_lines)]
fn a_source_s_log_is_shown_followed_searched_and_closed() {
    let fixture = Fixture::new();
    let mut client = fixture.window(fixture.journal());
    list(&mut client, "sources", None);
    let web = id(&["s", "made-up-web.service"]);
    let done = act(&mut client, "sources", "log", Some(&web), Value::Null).expect("opened");
    assert_eq!(
        serde_json::to_value(&done).expect("JSON")["open"],
        json!({"view": "log", "item": web})
    );
    let (stream, title, lines) = open(&mut client, Some(&web), 2);
    assert_eq!(title, "made-up-web.service · last 1 hour");
    assert_eq!(
        texts(&lines),
        ["served / to 10.0.0.9", "served /about to 10.0.0.9"],
        "oldest first"
    );
    assert_eq!(
        lines[0].level.map(|level| format!("{level:?}")).as_deref(),
        Some("Info")
    );
    assert!(fixture.calls().iter().any(|call| {
        call.windows(2)
            .any(|pair| pair == ["-u", "made-up-web.service"])
    }));

    // A new line comes while it is shown; once closed, no more.
    let mut journal: Vec<Value> = serde_json::from_str(
        &std::fs::read_to_string(fixture.dir().join("journal.json")).expect("read"),
    )
    .expect("JSON");
    journal.push(record(
        0,
        6,
        Some("made-up-web.service"),
        "made-up-web",
        "served /new to 10.0.0.9",
    ));
    fixture.write("journal.json", &json!(journal));
    assert_eq!(
        texts(&told(&mut client, &stream, 1)),
        ["served /new to 10.0.0.9"]
    );
    client
        .call::<CloseLog>(&params(json!({"stream": stream})))
        .expect("closed");
    // A read that began just before the close may still be written down: wait it out first.
    std::thread::sleep(Duration::from_millis(500));
    let calls = fixture.calls().len();
    std::thread::sleep(Duration::from_secs(3));
    assert_eq!(fixture.calls().len(), calls, "a closed log is read no more");

    // An error's log: its source around its last time, not followed.
    let (errors, _) = list(&mut client, "errors", Some("Errors"));
    let failure = errors
        .iter()
        .find(|row| row.cells["source"] == "made-up-api.service")
        .expect("the failures");
    let (_, title, lines) = open(&mut client, Some(&failure.id), 3);
    assert!(title.starts_with("made-up-api.service around "), "{title}");
    assert_eq!(texts(&lines).len(), 3, "{lines:?}");

    // A search: a source not a unit, a text in another case, errors only.
    let done = act(
        &mut client,
        "log",
        "search",
        None,
        json!({"source": "made-up-cron", "text": "JOB", "range": "1 hour", "least": "error"}),
    )
    .expect("searched");
    let item = serde_json::to_value(&done).expect("JSON")["open"]["item"]
        .as_str()
        .expect("an item")
        .to_owned();
    let (_, title, lines) = open(&mut client, Some(&item), 1);
    assert_eq!(title, "made-up-cron · JOB · last 1 hour");
    assert_eq!(texts(&lines), ["job 42 failed"]);
    let last = fixture
        .calls()
        .into_iter()
        .rev()
        .find(|call| call.contains(&"-t".to_owned()))
        .expect("a call");
    assert!(last.windows(2).any(|pair| pair == ["-p", "3"]), "{last:?}");
    // The form is filled with the search made.
    let refilled = client
        .notices(Duration::from_millis(300))
        .into_iter()
        .chain(std::iter::empty())
        .find_map(|notice| match notice {
            Notice::ManifestChanged(manifest) => {
                Some(serde_json::to_value(&*manifest).expect("JSON"))
            }
            _ => None,
        });
    if let Some(manifest) = refilled {
        let fields = &manifest["actions"][1]["input"]["form"]["fields"];
        assert_eq!(fields[0]["value"], "made-up-cron");
        assert_eq!(fields[3]["value"], "error");
    }
    client.shutdown();
}

#[test]
fn a_journal_read_only_in_part_says_so() {
    let fixture = Fixture::new();
    std::fs::write(fixture.dir().join("only-own"), "").expect("written");
    let mut client = fixture.window(fixture.journal());
    let until = Instant::now() + WAIT;
    let mut said = Vec::new();
    while Instant::now() < until
        && !said
            .iter()
            .any(|text: &String| text.contains("Only your own lines"))
    {
        for notice in client.notices(Duration::from_millis(100)) {
            if let Notice::Status(status) = notice {
                said.push(status.text);
            }
        }
    }
    let last = said.last().cloned().unwrap_or_default();
    assert!(
        last.starts_with("3 errors in the last hour · 2 sources failing · Only your own lines"),
        "{said:?}"
    );
    client.shutdown();
}

#[test]
fn macos_s_unified_log_is_read_the_same_way() {
    let fixture = Fixture::new();
    let mut client = fixture.window(fixture.macos());
    let (sources, counts) = list(&mut client, "sources", None);
    let madeupd = id(&["s", "madeupd"]);
    assert_eq!(
        sources.len(),
        2,
        "the processes of the last hour's errors and faults"
    );
    assert_eq!(cell(&sources, &madeupd, "errors"), 2, "a fault is an error");
    assert_eq!(counts["Failing"], 2);
    let (lines_stream, _, lines) = open(&mut client, Some(&madeupd), 3);
    assert_eq!(
        texts(&lines),
        [
            "cannot reach the made-up server",
            "the made-up cache is corrupt",
            "started again"
        ]
    );
    client
        .call::<CloseLog>(&params(json!({"stream": lines_stream})))
        .expect("closed");
    let call = fixture
        .calls()
        .into_iter()
        .rev()
        .find(|call| call.contains(&"--predicate".to_owned()))
        .expect("a call");
    assert!(call.contains(&"--info".to_owned()), "{call:?}");
    assert!(
        call.iter().any(|arg| arg == "(process == \"madeupd\")"),
        "{call:?}"
    );
    let done = act(
        &mut client,
        "log",
        "search",
        None,
        json!({"source": "", "text": "Made-Up", "range": "1 hour", "least": "any"}),
    )
    .expect("searched");
    let item = serde_json::to_value(&done).expect("JSON")["open"]["item"]
        .as_str()
        .expect("an item")
        .to_owned();
    let (_, title, lines) = open(&mut client, Some(&item), 4);
    assert_eq!(title, "All sources · Made-Up · last 1 hour");
    assert_eq!(lines.len(), 4, "{:?}", texts(&lines));
    client.shutdown();
}

/// Started for the web page: it says so, reads nothing until asked, reads again only once
/// older than its refresh, tells nothing, and acts (an agent's run is held).
#[test]
fn a_run_for_the_web_page_reads_when_asked_and_acts() {
    use ut_testkit::web::{WebRun, methods};
    let fixture = Fixture::new();
    let mut settings = fixture.journal();
    settings["refresh_seconds"] = json!(60);
    let program = PathBuf::from(plugin());
    let mut web = WebRun::start(&program, &fixture.dir().join("data"), &settings);
    assert_eq!(web.manifest["startedFor"], "web");
    std::thread::sleep(Duration::from_secs(1));
    assert_eq!(fixture.calls().len(), 0, "nothing read until asked");
    let sources = |web: &mut WebRun| {
        web.call("rows/list", &json!({"view": "sources"}))
            .expect("listed")["rows"]
            .as_array()
            .map_or(0, Vec::len)
    };
    assert_eq!(sources(&mut web), 3, "read when asked");
    let read = fixture.calls().len();
    assert!(read > 0);
    assert_eq!(sources(&mut web), 3);
    assert_eq!(
        fixture.calls().len(),
        read,
        "not read again within the refresh"
    );
    web.call(
        "action/run",
        &json!({"action": "refresh", "view": "sources"}),
    )
    .expect("the person acts here");
    assert!(
        fixture.calls().len() > read,
        "read again: no rounds to wake"
    );
    assert_eq!(
        methods(&web.notices(Duration::from_secs(2))),
        Vec::<String>::new()
    );
}

#[test]
fn agents_read_lines_when_the_person_says_yes() {
    let fixture = Fixture::new();
    let asked = Arc::new(Mutex::new(Vec::new()));
    let seen = Arc::clone(&asked);
    let answer = Arc::new(Mutex::new(Answer::Yes));
    let given = Arc::clone(&answer);
    let confirm = Confirm::by(Arc::new(move |message: &str| {
        seen.lock().expect("asked").push(message.to_owned());
        *given.lock().expect("answer")
    }));
    let host = Host::new("syslog", None).asking(confirm.clone());
    let mut client = fixture.start(StartedFor::Tools, fixture.journal(), "en", host);
    std::thread::sleep(Duration::from_secs(1));
    assert_eq!(
        fixture.calls().len(),
        0,
        "a run for agents reads nothing until asked"
    );
    let (sources, _) = list(&mut client, "sources", None);
    assert_eq!(sources.len(), 3, "a run for agents reads when asked");
    confirm.open_for("System logs (syslog)".into());
    let call = |client: &mut Client| -> ToolDone {
        client
            .call::<CallTool>(&params(json!({"name": "lines", "arguments": {
                "source": "made-up-api.service", "text": "db-7", "level": "warning"}})))
            .expect("called")
    };
    let done = call(&mut client);
    let text = tool_text(&done);
    assert!(!done.is_error, "{text}");
    assert!(
        text.starts_with("3 lines of made-up-api.service over the last 60 minutes"),
        "{text}"
    );
    assert!(
        text.contains("error [made-up-api.service] connection to db-7 failed after 987 ms"),
        "{text}"
    );
    assert_eq!(
        asked.lock().expect("asked")[0],
        "System logs (syslog) asks: An agent asks for the system log's lines of made-up-api.service holding db-7, of the last 60 minutes. Allow it?"
    );
    *answer.lock().expect("answer") = Answer::No;
    // UnifyTerm lets a call ask once: the next call is opened again.
    confirm.open_for("System logs (syslog)".into());
    let refused = call(&mut client);
    assert!(refused.is_error, "{}", tool_text(&refused));
    assert_eq!(tool_text(&refused), "The person said no");
    confirm.close();
    let unasked = call(&mut client);
    assert!(unasked.is_error, "{}", tool_text(&unasked));
    assert!(
        tool_text(&unasked).starts_with("The person could not be asked"),
        "{}",
        tool_text(&unasked)
    );
    let acted =
        act(&mut client, "sources", "refresh", None, Value::Null).expect_err("agents only read");
    assert!(
        acted.to_string().contains("Agents only read here"),
        "{acted}"
    );
    client.shutdown();

    let mut settings = fixture.journal();
    settings["agents_lines"] = json!("free");
    let mut free = fixture.start(StartedFor::Tools, settings, "en", Host::new("syslog", None));
    let done = call(&mut free);
    assert!(!done.is_error, "{}", tool_text(&done));
    free.shutdown();
}

#[test]
fn each_kind_of_source_shows_its_own_lines() {
    let fixture = Fixture::new();
    let mut user = record(3 * MINUTE, 3, None, "made-up-sync", "sync failed");
    user["_SYSTEMD_USER_UNIT"] = json!("made-up-sync.service");
    user["SYSLOG_IDENTIFIER"] = json!("sync-helper");
    let mut command = record(2 * MINUTE, 4, None, "", "disk almost full");
    command
        .as_object_mut()
        .expect("a record")
        .remove("SYSLOG_IDENTIFIER");
    command["_COMM"] = json!("made-up-watch");
    let unit = record(
        MINUTE,
        3,
        Some("made-up-db.service"),
        "made-up-db",
        "db stopped",
    );
    fixture.write("journal.json", &json!([user, command, unit]));
    let mut client = fixture.window(fixture.journal());
    let (sources, _) = list(&mut client, "sources", None);
    let ids: Vec<&str> = sources.iter().map(|row| row.id.as_str()).collect();
    assert_eq!(
        ids,
        [
            id(&["s", "made-up-db.service"]),
            id(&["s", "made-up-sync.service"]),
            id(&["s", "made-up-watch"])
        ],
        "system units, user units, then commands"
    );
    for (source, kind, matched, message) in [
        (
            "made-up-sync.service",
            "user unit",
            ["--user-unit", "made-up-sync.service"],
            "sync failed",
        ),
        (
            "made-up-watch",
            "command",
            ["_COMM=made-up-watch", ""],
            "disk almost full",
        ),
        (
            "made-up-db.service",
            "unit",
            ["-u", "made-up-db.service"],
            "db stopped",
        ),
    ] {
        let item = id(&["s", source]);
        assert_eq!(field(&details(&mut client, "sources", &item), "Kind"), kind);
        let (stream, _, lines) = open(&mut client, Some(&item), 1);
        client
            .call::<CloseLog>(&params(json!({"stream": stream})))
            .expect("closed");
        assert_eq!(texts(&lines), [message], "{source}");
        let asked = fixture
            .calls()
            .into_iter()
            .rev()
            .find(|call| call.contains(&"--since".to_owned()))
            .expect("a call");
        let at = asked
            .iter()
            .position(|arg| *arg == matched[0])
            .expect("matched");
        assert!(
            matched[1].is_empty() || asked[at + 1] == matched[1],
            "{asked:?}"
        );
    }
    client.shutdown();
}

#[test]
fn an_empty_journal_and_a_damaged_record_show_nothing_wrong() {
    let fixture = Fixture::new();
    fixture.write("journal.json", &json!([]));
    let mut client = fixture.window(fixture.journal());
    let (sources, counts) = list(&mut client, "sources", None);
    assert_eq!(
        (
            sources.len(),
            counts["All"],
            counts["Failing"],
            counts["Quiet"]
        ),
        (0, 0, 0, 0)
    );
    let (errors, _) = list(&mut client, "errors", None);
    assert_eq!(errors.len(), 0);
    let (stream, _, _) = open(&mut client, None, 0);
    // The first read (and one follow) told nothing.
    let told: Vec<Notice> = client.notices(Duration::from_millis(2500));
    assert!(
        !told
            .iter()
            .any(|notice| matches!(notice, Notice::LogLines(lines) if lines.stream == stream)),
        "{told:?}"
    );
    client
        .call::<CloseLog>(&params(json!({"stream": stream})))
        .expect("closed");
    client.shutdown();

    // A record without its time is left out, and one without words (a blank line of a
    // kernel's report) is not an error; the one after them is read.
    fixture.write(
        "journal.json",
        &json!([{"PRIORITY": "3", "MESSAGE": "no time", "SYSLOG_IDENTIFIER": "made-up-broken"},
                record(2 * MINUTE, 4, None, "kernel", "  "),
                record(MINUTE, 3, None, "made-up-ok", "a whole record")]),
    );
    let mut client = fixture.window(fixture.journal());
    let (errors, _) = list(&mut client, "errors", None);
    let messages: Vec<&Value> = errors.iter().map(|row| &row.cells["message"]).collect();
    assert_eq!(messages, [&json!("a whole record")]);
    client.shutdown();
}

#[test]
fn read_again_finds_a_new_error_and_a_reopened_log_starts_after_its_last_line() {
    let fixture = Fixture::new();
    let mut client = fixture.window(fixture.journal());
    let (sources, _) = list(&mut client, "sources", None);
    assert_eq!(sources.len(), 3);
    let mut journal: Vec<Value> = serde_json::from_str(
        &std::fs::read_to_string(fixture.dir().join("journal.json")).expect("read"),
    )
    .expect("JSON");
    journal.push(record(
        0,
        3,
        Some("made-up-new.service"),
        "made-up-new",
        "it broke just now",
    ));
    fixture.write("journal.json", &json!(journal));
    let done = act(&mut client, "sources", "refresh", None, Value::Null).expect("asked");
    assert_eq!(
        serde_json::to_value(&done).expect("JSON")["note"],
        "Reading again"
    );
    let until = Instant::now() + WAIT;
    let new = id(&["s", "made-up-new.service"]);
    loop {
        let (sources, _) = list(&mut client, "sources", None);
        if sources.iter().any(|row| row.id == new) {
            assert_eq!(cell(&sources, &new, "errors"), 1);
            break;
        }
        assert!(Instant::now() < until, "not read again");
        std::thread::sleep(Duration::from_millis(100));
    }

    // Reopened with `since` (the newest line it has): only what came after.
    let web = id(&["s", "made-up-web.service"]);
    let (stream, _, lines) = open(&mut client, Some(&web), 2);
    client
        .call::<CloseLog>(&params(json!({"stream": stream})))
        .expect("closed");
    let since = lines[0].time;
    let opened = client
        .call::<OpenLog>(&params(json!({"view": "log", "item": web, "since": since})))
        .expect("opened");
    assert_eq!(
        texts(&told(&mut client, &opened.stream, 1)),
        ["served /about to 10.0.0.9"]
    );
    client.shutdown();
}

#[test]
fn the_same_journal_is_shown_the_same_byte_for_byte() {
    let fixture = Fixture::new();
    let shown = || {
        let mut client = fixture.window(fixture.journal());
        let mut all = Vec::new();
        for view in ["sources", "errors"] {
            // Read first (the first read takes a moment), then the rows as sent.
            list(&mut client, view, None);
            let rows = client
                .call::<RowsAsSent>(&params(json!({"view": view})))
                .expect("rows");
            for row in rows["rows"].as_array().expect("rows") {
                let id = row["id"].as_str().expect("an id");
                all.push(serde_json::to_string(&details(&mut client, view, id)).expect("JSON"));
            }
            all.push(rows.to_string());
        }
        client.shutdown();
        all
    };
    let first = shown();
    assert!(first.len() > 2, "{first:?}");
    assert_eq!(first, shown());
}

#[test]
fn a_system_not_known_is_said() {
    let fixture = Fixture::new();
    let mut client = fixture.window(json!({"system": "made-up"}));
    let until = Instant::now() + WAIT;
    let mut said = String::new();
    while Instant::now() < until && !said.starts_with("Cannot read") {
        for notice in client.notices(Duration::from_millis(100)) {
            if let Notice::Status(status) = notice {
                said = status.text;
            }
        }
    }
    assert_eq!(
        said,
        "Cannot read the system log: There is no made-up log on this machine; the setting system is windows, journal or macos"
    );
    client.shutdown();
}

#[test]
fn a_missing_program_is_said_not_hidden() {
    let fixture = Fixture::new();
    let mut client = fixture
        .window(json!({"system": "journal", "journalctl": "surely-no-such-journalctl-here"}));
    let until = Instant::now() + WAIT;
    let mut said = String::new();
    while Instant::now() < until && !said.starts_with("Cannot read") {
        for notice in client.notices(Duration::from_millis(100)) {
            if let Notice::Status(status) = notice {
                said = status.text;
            }
        }
    }
    assert!(
        said.starts_with("Cannot read the journal: starting surely-no-such-journalctl-here"),
        "{said}"
    );
    client.shutdown();
}

#[test]
fn the_window_speaks_chinese_when_the_person_does() {
    let fixture = Fixture::new();
    let mut settings = fixture.journal();
    settings["range"] = json!(90);
    let mut client = fixture.start(
        StartedFor::Window,
        settings,
        "zh-CN",
        Host::new("syslog", None),
    );
    let manifest = serde_json::to_value(&client.manifest).expect("JSON");
    assert_eq!(manifest["title"], "系统日志");
    let (_, counts) = list(&mut client, "sources", None);
    assert_eq!(counts.get("有错误"), Some(&2));
    // A range of the settings not among the search's: said in minutes, in Chinese.
    let (stream, title, _) = open(&mut client, None, 0);
    client
        .call::<CloseLog>(&params(json!({"stream": stream})))
        .expect("closed");
    assert_eq!(title, "全部来源 · 最近 90 分钟");
    // The search's choices come in the window's words.
    let done = act(
        &mut client,
        "log",
        "search",
        None,
        json!({"source": "made-up-api.service", "text": "DB-7", "range": "6 小时", "least": "错误"}),
    )
    .expect("searched");
    let item = serde_json::to_value(&done).expect("JSON")["open"]["item"]
        .as_str()
        .expect("an item")
        .to_owned();
    let (stream, title, lines) = open(&mut client, Some(&item), 2);
    client
        .call::<CloseLog>(&params(json!({"stream": stream})))
        .expect("closed");
    assert_eq!(title, "made-up-api.service · DB-7 · 最近 6 小时");
    assert_eq!(
        texts(&lines),
        [
            "connection to db-7 failed after 1234 ms",
            "connection to db-7 failed after 987 ms"
        ],
        "errors only: the warning about db-7 left out"
    );
    client.shutdown();
}

/// This machine's own event logs, read only: the main channels listed first, and System's
/// lines of the last week shown, each of source System.
#[cfg(windows)]
#[test]
fn windows_own_event_logs_are_read() {
    let fixture = Fixture::new();
    let mut client = fixture.window(json!({}));
    let (sources, _) = list(&mut client, "sources", None);
    let names: Vec<&str> = sources
        .iter()
        .take(4)
        .map(|row| row.cells["name"].as_str().unwrap_or_default())
        .collect();
    assert_eq!(
        names,
        ["System", "Application", "Security", "Setup"],
        "the main channels first"
    );
    // A product's row has two channels or more under it.
    for parent in sources.iter().filter(|row| row.id.starts_with('p')) {
        let under = sources
            .iter()
            .filter(|row| row.parent.as_deref() == Some(parent.id.as_str()))
            .count();
        assert!(under >= 2, "{} has {under}", parent.id);
    }
    // Security: read by an administrator, else said why not.
    let note = cell(&sources, &id(&["s", "Security"]), "note");
    assert!(
        note.is_null() || note == "Only an administrator may read it",
        "{note}"
    );
    let system = details(&mut client, "sources", &id(&["s", "System"]));
    assert!(
        !field(&system, "Records").is_empty() && field(&system, "Size").ends_with(" MB"),
        "{system:?}"
    );
    let done = act(
        &mut client,
        "sources",
        "search",
        None,
        json!({"source": "System", "text": "", "range": "7 days", "least": "any"}),
    )
    .expect("searched");
    let item = serde_json::to_value(&done).expect("JSON")["open"]["item"]
        .as_str()
        .expect("an item")
        .to_owned();
    let (_, _, lines) = open(&mut client, Some(&item), 1);
    assert!(!lines.is_empty(), "System has lines of the last week");
    assert!(
        lines
            .iter()
            .all(|line| line.source.as_deref() == Some("System"))
    );
    client.shutdown();
}
