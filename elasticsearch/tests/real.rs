//! The plugin against real servers: each address in `ELASTICSEARCH_TEST_ADDRESS` (several
//! separated by commas: Elasticsearch 8, 9, OpenSearch 3), skipped when unset. Each run writes
//! made-up lines to an index of its own and deletes it after.

use std::time::{Duration, Instant};

use serde_json::{Value, json};
use unifyterm_plugin::client::Client;
use unifyterm_plugin::host::Host;
use unifyterm_plugin::types::{ActionDone, HostInfo, InitializeParams, LogLine, Row, StartedFor};
use unifyterm_plugin::wire::{CloseLog, GetRow, ListRows, Notice, OpenLog, RunAction};

const WAIT: Duration = Duration::from_secs(30);
const SEP: char = '\u{1f}';

fn params<T: serde::de::DeserializeOwned>(value: Value) -> T {
    serde_json::from_value(value).expect("params")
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

/// Milliseconds as RFC 3339, as log shippers write `@timestamp`.
fn stamp(millis: i64) -> String {
    chrono::DateTime::from_timestamp_millis(millis)
        .expect("a time")
        .to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}

fn agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .http_status_as_error(false)
        .build()
        .into()
}

/// Writes `lines` (seconds ago, service, level, message) to `index`, refreshed.
fn write(address: &str, index: &str, lines: &[(i64, &str, &str, &str)]) {
    let mut bulk = String::new();
    for (ago, service, level, message) in lines {
        bulk.push_str("{\"index\":{}}\n");
        bulk.push_str(
            &json!({"@timestamp": stamp(now() - ago * 1000), "service": {"name": service},
                    "log": {"level": level}, "message": message})
            .to_string(),
        );
        bulk.push('\n');
    }
    let answer = agent()
        .post(&format!("{address}/{index}/_bulk?refresh=true"))
        .header("content-type", "application/x-ndjson")
        .send(&bulk)
        .expect("written");
    assert!(answer.status().is_success(), "{}", answer.status());
}

struct Index<'a> {
    address: &'a str,
    name: String,
}

impl Drop for Index<'_> {
    fn drop(&mut self) {
        let _ = agent()
            .delete(&format!("{}/{}", self.address, self.name))
            .call();
    }
}

fn start(folder: &tempfile::TempDir, address: &str) -> Client {
    let params = InitializeParams {
        protocol: unifyterm_plugin::PROTOCOL,
        host: HostInfo {
            name: "UnifyTerm".into(),
            version: "0.40.0".into(),
            os: std::env::consts::OS.into(),
            nerd_font: None,
            settings: serde_json::Map::new(),
        },
        data_dir: folder.path().join("data"),
        settings: json!({"connections": [{"name": "real", "address": address}]}),
        proxy: None,
        locale: "en".into(),
        started_for: StartedFor::Window,
    };
    let (client, left_out) = Client::start(
        &[env!("CARGO_BIN_EXE_unifyterm-elasticsearch").to_owned()],
        &params,
        Host::new("elasticsearch", None),
    )
    .expect("started");
    assert!(left_out.is_empty(), "{left_out:?}");
    client
}

#[allow(clippy::needless_pass_by_value)]
fn act(
    client: &mut Client,
    action: &str,
    item: Option<&str>,
    form: Value,
) -> anyhow::Result<ActionDone> {
    client.call::<RunAction>(&params(
        json!({"action": action, "view": "search", "item": item, "form": form}),
    ))
}

fn lines_of(client: &mut Client, view: &str, item: &str, count: usize) -> (String, Vec<LogLine>) {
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
    (opened.stream, lines)
}

#[allow(clippy::too_many_lines)]
fn holds_to(address: &str) {
    let index = Index {
        address,
        name: format!("ut-real-{}-{}", std::process::id(), now()),
    };
    write(
        address,
        &index.name,
        &[
            (600, "api", "info", "made-up request handled"),
            (500, "worker", "error", "made-up timeout talking to db-1"),
            (400, "api", "warn", "made-up retry"),
            (300, "worker", "info", "made-up job done"),
            (200, "worker", "error", "made-up timeout talking to db-2"),
        ],
    );
    let folder = tempfile::tempdir().expect("a folder");
    let mut client = start(&folder, address);
    let row = format!("t{SEP}real{SEP}i:{}", index.name);
    let until = Instant::now() + WAIT;
    let rows: Vec<Row> = loop {
        let rows = client
            .call::<ListRows>(&params(json!({"view": "indices"})))
            .expect("rows")
            .rows;
        if rows.iter().any(|one| one.id == row) || Instant::now() > until {
            break rows;
        }
        std::thread::sleep(Duration::from_millis(200));
    };
    let found = rows
        .iter()
        .find(|one| one.id == row)
        .unwrap_or_else(|| panic!("{address}: no {row} in {rows:?}"));
    assert_eq!(found.cells["docs"], 5, "{address}");
    let details = client
        .call::<GetRow>(&params(json!({"view": "indices", "id": row})))
        .expect("details");
    assert!(
        details.text.contains("@timestamp  date") && details.text.contains("message  text"),
        "{address}: {}",
        details.text
    );
    let lab = client
        .call::<GetRow>(&params(
            json!({"view": "indices", "id": format!("c{SEP}real")}),
        ))
        .expect("details");
    let version = serde_json::to_value(&lab).expect("JSON")["fields"].to_string();
    assert!(
        version.contains("Elasticsearch ") || version.contains("OpenSearch "),
        "{version}"
    );

    let done = act(
        &mut client,
        "search",
        None,
        json!({"connection": "real", "target": index.name,
        "query": "log.level:error", "range": "1 hour", "most": "500"}),
    )
    .expect("searched");
    assert!(
        done.note
            .as_deref()
            .is_some_and(|note| note.starts_with("2 hits")),
        "{address}: {:?}",
        done.note
    );
    let item = done.open.expect("a log").item;
    let (_, lines) = lines_of(&mut client, "search", &item, 2);
    let texts: Vec<&str> = lines.iter().map(|line| line.text.as_str()).collect();
    assert_eq!(
        texts,
        [
            "made-up timeout talking to db-1",
            "made-up timeout talking to db-2"
        ],
        "{address}"
    );

    let refused = act(
        &mut client,
        "search",
        None,
        json!({"connection": "real", "target": index.name,
        "query": "level:(error", "range": "1 hour"}),
    )
    .expect_err("refused");
    let said = refused.to_string();
    // Elasticsearch says it cannot parse the query; OpenSearch says the same in its words.
    assert!(
        said.contains("answered 400") && said.to_lowercase().contains("parse"),
        "{address}: {said}"
    );

    act(
        &mut client,
        "search",
        None,
        json!({"connection": "real", "target": index.name,
        "range": "1 hour"}),
    )
    .expect("searched");
    let hits = client
        .call::<ListRows>(&params(json!({"view": "hits", "filter": "Errors"})))
        .expect("hits")
        .rows;
    let older = hits.last().expect("an error").id.clone();
    let done = act(&mut client, "around", Some(&older), json!({})).expect("around");
    let (_, lines) = lines_of(&mut client, "search", &done.open.expect("a log").item, 3);
    let texts: Vec<&str> = lines.iter().map(|line| line.text.as_str()).collect();
    assert_eq!(
        texts,
        [
            "made-up timeout talking to db-1",
            "made-up job done",
            "made-up timeout talking to db-2"
        ],
        "{address}: worker's lines only"
    );

    let done = act(&mut client, "follow", None, json!({})).expect("follows");
    let (stream, lines) = lines_of(&mut client, "live", &done.open.expect("live").item, 5);
    assert_eq!(lines.len(), 5, "{address}");
    write(
        address,
        &index.name,
        &[(0, "api", "error", "made-up new failure")],
    );
    let mut more: Vec<String> = Vec::new();
    let until = Instant::now() + WAIT;
    while more.is_empty() && Instant::now() < until {
        for notice in client.notices(Duration::from_millis(100)) {
            if let Notice::LogLines(told) = notice
                && told.stream == stream
            {
                more.extend(told.lines.into_iter().map(|line| line.text));
            }
        }
    }
    assert_eq!(more, ["made-up new failure"], "{address}");
    client
        .call::<CloseLog>(&params(json!({"stream": stream})))
        .expect("closed");
    client.shutdown();
}

#[test]
fn real_servers() {
    let Ok(addresses) = std::env::var("ELASTICSEARCH_TEST_ADDRESS") else {
        eprintln!("ELASTICSEARCH_TEST_ADDRESS is not set: skipped");
        return;
    };
    for address in addresses
        .split(',')
        .map(str::trim)
        .filter(|one| !one.is_empty())
    {
        holds_to(address.trim_end_matches('/'));
    }
}
