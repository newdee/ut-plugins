//! The plugin against this machine's real log on Linux (the journal) and macOS (the unified log):
//! a made-up line written with `logger`, then found by a search and by the agents' tool. Skipped
//! unless `SYSLOG_TEST_REAL=1`: it writes to the system's log. (Windows' own event logs are read
//! by `plugin.rs` on every run: writing a record there needs an administrator.)

#![cfg(unix)]

use std::time::{Duration, Instant};

use serde_json::{Value, json};
use unifyterm_plugin::client::Client;
use unifyterm_plugin::host::Host;
use unifyterm_plugin::types::{HostInfo, InitializeParams, Row, StartedFor, ToolDone};
use unifyterm_plugin::wire::{CallTool, ListRows, Notice, OpenLog, RunAction};

const WAIT: Duration = Duration::from_secs(30);

fn params<T: serde::de::DeserializeOwned>(value: Value) -> T {
    serde_json::from_value(value).expect("params")
}

fn start(folder: &std::path::Path, started_for: StartedFor) -> Client {
    let params = InitializeParams {
        protocol: unifyterm_plugin::PROTOCOL,
        host: HostInfo {
            name: "UnifyTerm".into(),
            version: "0.40.0".into(),
            os: std::env::consts::OS.into(),
            nerd_font: None,
            settings: serde_json::Map::new(),
        },
        data_dir: folder.join("data"),
        settings: json!({"agents_lines": "free"}),
        proxy: None,
        locale: "en".into(),
        started_for,
    };
    Client::start(
        &[env!("CARGO_BIN_EXE_unifyterm-syslog").to_owned()],
        &params,
        Host::new("syslog", None),
    )
    .expect("started")
    .0
}

/// What the person sees, for a look with `--nocapture`.
fn show(client: &mut Client, sources: &[Row], read_in: Duration) {
    let errors = client
        .call::<ListRows>(&params(json!({"view": "errors"})))
        .map(|listed| listed.rows)
        .unwrap_or_default();
    eprintln!(
        "SHOWN {} sources, {} error groups, read in {read_in:?}",
        sources.len(),
        errors.len()
    );
    for row in sources.iter().take(40) {
        eprintln!(
            "SHOWN source {} {}",
            row.id.replace('\u{1f}', "/"),
            serde_json::to_string(&row.cells).unwrap_or_default()
        );
    }
    for row in errors.iter().take(15) {
        eprintln!(
            "SHOWN error {}",
            serde_json::to_string(&row.cells).unwrap_or_default()
        );
    }
}

#[test]
fn a_line_written_with_logger_is_found() {
    if std::env::var("SYSLOG_TEST_REAL").as_deref() != Ok("1") {
        eprintln!("skipped: SYSLOG_TEST_REAL is not 1");
        return;
    }
    let folder = tempfile::tempdir().expect("a folder");
    let nonce = format!(
        "ut-syslog-test-{}-{}",
        std::process::id(),
        chrono::Utc::now().timestamp_millis()
    );
    let written = std::process::Command::new("logger")
        .args([
            "-t",
            "ut-syslog-test",
            "-p",
            "user.err",
            &format!("made-up failure {nonce}"),
        ])
        .status()
        .expect("logger runs");
    assert!(written.success());

    let mut client = start(folder.path(), StartedFor::Window);
    let started = Instant::now();
    let until = started + WAIT;
    let sources = loop {
        match client.call::<ListRows>(&params(json!({"view": "sources"}))) {
            Ok(listed) => break listed.rows,
            Err(error) if Instant::now() < until => {
                assert!(error.to_string().contains('…'), "{error:#}");
                std::thread::sleep(Duration::from_millis(200));
            }
            Err(error) => panic!("{error:#}"),
        }
    };
    assert!(!sources.is_empty(), "the log has sources");
    show(&mut client, &sources, started.elapsed());
    let done = client
        .call::<RunAction>(&params(json!({"action": "search", "view": "log", "form": {
            "source": "", "text": nonce, "range": "15 minutes", "least": "any"}})))
        .expect("searched");
    let item = serde_json::to_value(&done).expect("JSON")["open"]["item"]
        .as_str()
        .expect("an item")
        .to_owned();
    let found = (0..10).find_map(|_| {
        let opened = client
            .call::<OpenLog>(&params(json!({"view": "log", "item": item})))
            .expect("opened");
        let until = Instant::now() + Duration::from_secs(10);
        while Instant::now() < until {
            for notice in client.notices(Duration::from_millis(200)) {
                if let Notice::LogLines(told) = notice
                    && told.stream == opened.stream
                    && let Some(line) = told
                        .lines
                        .into_iter()
                        .find(|line| line.text.contains(&nonce))
                {
                    return Some(line);
                }
            }
        }
        None
    });
    let line = found.expect("the line written is found");
    assert_eq!(line.text, format!("made-up failure {nonce}"));
    // macOS's logger writes every priority as a Default record (measured: err, crit and warning
    // alike), which is read as info; the journal keeps the priority.
    let level = if cfg!(target_os = "macos") {
        "Info"
    } else {
        "Error"
    };
    assert_eq!(
        line.level.map(|level| format!("{level:?}")).as_deref(),
        Some(level)
    );
    client.shutdown();

    let mut agents = start(folder.path(), StartedFor::Tools);
    let done: ToolDone = agents
        .call::<CallTool>(&params(
            json!({"name": "lines", "arguments": {"text": nonce, "minutes": 15}}),
        ))
        .expect("called");
    let text: String = done
        .content
        .iter()
        .map(|piece| piece.text.as_str())
        .collect();
    assert!(
        !done.is_error
            && text.contains(&format!("{} ", level.to_lowercase()))
            && text.contains(&nonce),
        "{text}"
    );
    agents.shutdown();
}
