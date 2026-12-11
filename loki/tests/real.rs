//! The plugin against a real Loki at `LOKI_TEST_ADDRESS`, skipped when unset. Each run pushes
//! made-up lines under a label of its own (`ut_run`); Loki keeps them until its retention ends,
//! so point this at a test Loki only.

use std::time::{Duration, Instant};

use serde_json::{Value, json};
use unifyterm_plugin::client::Client;
use unifyterm_plugin::host::Host;
use unifyterm_plugin::types::{ActionDone, HostInfo, InitializeParams, LogLine, StartedFor};
use unifyterm_plugin::wire::{CloseLog, GetRow, ListRows, Notice, OpenLog, RunAction};

const WAIT: Duration = Duration::from_secs(30);
const SEP: char = '\u{1f}';

fn params<T: serde::de::DeserializeOwned>(value: Value) -> T {
    serde_json::from_value(value).expect("params")
}

fn now_nanos() -> i64 {
    i64::try_from(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("after 1970")
            .as_nanos(),
    )
    .expect("a time")
}

/// Pushes `lines` (seconds ago, service, line) under `run`.
fn push(address: &str, run: &str, lines: &[(i64, &str, &str)]) {
    let streams: Vec<Value> = lines
        .iter()
        .map(|(ago, service, line)| {
            json!({"stream": {"ut_run": run, "service_name": service},
                   "values": [[(now_nanos() - ago * 1_000_000_000).to_string(), line]]})
        })
        .collect();
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .build()
        .into();
    let answer = agent
        .post(&format!("{address}/loki/api/v1/push"))
        .send_json(json!({"streams": streams}))
        .expect("pushed");
    assert!(answer.status().is_success(), "{}", answer.status());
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

fn texts(lines: &[LogLine]) -> Vec<&str> {
    lines.iter().map(|line| line.text.as_str()).collect()
}

#[test]
#[allow(clippy::too_many_lines)]
fn a_real_loki() {
    let Ok(address) = std::env::var("LOKI_TEST_ADDRESS") else {
        eprintln!("LOKI_TEST_ADDRESS is not set: skipped");
        return;
    };
    let address = address.trim().trim_end_matches('/').to_owned();
    let run = format!("r{}x{}", std::process::id(), now_nanos() % 1_000_000_000);
    push(
        &address,
        &run,
        &[
            (600, "api", "level=info msg=\"made-up request handled\""),
            (
                500,
                "worker",
                "level=error msg=\"made-up timeout talking to db-1\"",
            ),
            (400, "api", "{\"level\":\"warn\",\"msg\":\"made-up retry\"}"),
            (300, "worker", "level=info msg=\"made-up job done\""),
            (
                200,
                "worker",
                "level=error msg=\"made-up timeout talking to db-2\"",
            ),
        ],
    );
    let folder = tempfile::tempdir().expect("a folder");
    let init = InitializeParams {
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
    let (mut client, left_out) = Client::start(
        &[env!("CARGO_BIN_EXE_unifyterm-loki").to_owned()],
        &init,
        Host::new("loki", None),
    )
    .expect("started");
    assert!(left_out.is_empty(), "{left_out:?}");
    let row = format!("t{SEP}real{SEP}v:ut_run={run}");
    let until = Instant::now() + WAIT;
    loop {
        let rows = client
            .call::<ListRows>(&params(json!({"view": "labels"})))
            .expect("rows")
            .rows;
        if rows.iter().any(|one| one.id == row) {
            break;
        }
        assert!(
            Instant::now() < until,
            "no {row} in {:?}",
            rows.iter().map(|one| &one.id).collect::<Vec<_>>()
        );
        std::thread::sleep(Duration::from_millis(300));
        let _ = act(&mut client, "labels", "refresh", None, json!({}));
    }
    let lab = client
        .call::<GetRow>(&params(
            json!({"view": "labels", "id": format!("c{SEP}real")}),
        ))
        .expect("details");
    let about = serde_json::to_value(&lab).expect("JSON")["fields"].to_string();
    assert!(about.contains("Loki "), "{about}");
    // Loki 3 detects a line's level and keeps it apart; 2.9 does neither.
    let three = about.contains("Loki 3.");
    let value = client
        .call::<GetRow>(&params(json!({"view": "labels", "id": row})))
        .expect("details");
    assert!(
        value
            .text
            .contains(&format!("service_name=\"worker\", ut_run=\"{run}\"")),
        "{}",
        value.text
    );

    let done = act(
        &mut client,
        "labels",
        "search_here",
        Some(&row),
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
    let (_, lines) = lines_of(&mut client, "search", &done.open.expect("a log").item, 2);
    assert_eq!(
        texts(&lines),
        [
            "level=error msg=\"made-up timeout talking to db-1\"",
            "level=error msg=\"made-up timeout talking to db-2\""
        ]
    );
    assert_eq!(lines[0].source.as_deref(), Some("worker"));

    // A parser's labels stay with the line: the stream is still the stream.
    let target = format!("{{ut_run=\"{run}\"}}");
    let done = act(
        &mut client,
        "search",
        "search",
        None,
        json!({"connection": "real", "target": target,
        "query": "| json", "range": "1 hour", "most": "500"}),
    )
    .expect("searched");
    assert!(
        done.note
            .as_deref()
            .is_some_and(|note| note.starts_with("5 hits")),
        "{:?}",
        done.note
    );
    let hits = client
        .call::<ListRows>(&params(json!({"view": "hits"})))
        .expect("hits")
        .rows;
    let warn = hits
        .iter()
        .find(|hit| hit.cells["message"] == "made-up retry")
        .expect("the JSON line");
    assert_eq!(warn.cells["level"], "warn");
    let shown = client
        .call::<GetRow>(&params(json!({"view": "hits", "id": warn.id})))
        .expect("details");
    assert!(
        (!three || shown.text.contains("metadata.detected_level: warn"))
            && shown.text.contains("parsed.msg: made-up retry"),
        "{}",
        shown.text
    );
    assert!(
        !shown.text.contains("labels.msg") && !shown.text.contains("labels.level"),
        "{}",
        shown.text
    );

    let errors = client
        .call::<ListRows>(&params(json!({"view": "hits", "filter": "Errors"})))
        .expect("hits")
        .rows;
    let older = errors.last().expect("an error").id.clone();
    let done = act(&mut client, "hits", "around", Some(&older), json!({})).expect("around");
    let (_, lines) = lines_of(&mut client, "search", &done.open.expect("a log").item, 3);
    assert_eq!(
        texts(&lines),
        [
            "level=error msg=\"made-up timeout talking to db-1\"",
            "level=info msg=\"made-up job done\"",
            "level=error msg=\"made-up timeout talking to db-2\""
        ]
    );

    for (query, said) in [
        ("{ut_run=\"x\" |= \"y\"", "answered 400: parse error"),
        (
            "count_over_time({ut_run=\"x\"}[5m])",
            "Only log queries are shown here",
        ),
    ] {
        let refused = act(
            &mut client,
            "search",
            "search",
            None,
            json!({"connection": "real", "target": query, "range": "1 hour"}),
        )
        .expect_err("refused");
        assert!(refused.to_string().contains(said), "{refused}");
    }

    act(
        &mut client,
        "search",
        "search",
        None,
        json!({"connection": "real",
        "target": format!("{{ut_run=\"{run}\", service_name=\"worker\"}}"), "range": "1 hour"}),
    )
    .expect("searched");
    let done = act(&mut client, "search", "follow", None, json!({})).expect("follows");
    let (stream, lines) = lines_of(&mut client, "live", &done.open.expect("live").item, 3);
    assert_eq!(lines.len(), 3);
    push(
        &address,
        &run,
        &[(0, "worker", "level=error msg=\"made-up new failure\"")],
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
    assert_eq!(more, ["level=error msg=\"made-up new failure\""]);
    client
        .call::<CloseLog>(&params(json!({"stream": stream})))
        .expect("closed");
    client.shutdown();
}
