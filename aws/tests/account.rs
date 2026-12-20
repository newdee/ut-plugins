//! The plugin with the real aws CLI against the person's own AWS account, read only: views are
//! listed, no action is run. Ignored: run at acceptance by whoever has the CLI signed in:
//!
//! ```text
//! cargo test -p unifyterm-aws --test account -- --ignored --nocapture
//! ```
//!
//! Every view is read until nothing in it is waiting; then no row may say a list was not read,
//! and no view may fail. It prints only counts and the plugin's own words of trouble, never the
//! account's names or ids, so its output can go into an acceptance record.

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use unifyterm_plugin::client::Client;
use unifyterm_plugin::host::Host;
use unifyterm_plugin::types::{HostInfo, InitializeParams, ItemsListParams, Row, StartedFor};
use unifyterm_plugin::wire::{ListRows, Notice};

const WAIT: Duration = Duration::from_secs(300);
const VIEWS: [&str; 4] = ["profiles", "machines", "alarms", "functions"];

fn rows(client: &mut Client, view: &str) -> anyhow::Result<Vec<Row>> {
    Ok(client
        .call::<ListRows>(&ItemsListParams {
            view: view.into(),
            filter: None,
            query: None,
            cursor: None,
        })?
        .rows)
}

/// Every cell's words: a plain string, or the `text` of a styled cell.
fn words(row: &Row) -> Vec<String> {
    row.cells
        .values()
        .filter_map(|value| {
            value
                .get("text")
                .and_then(Value::as_str)
                .or_else(|| value.as_str())
                .map(str::to_owned)
        })
        .collect()
}

fn waiting(row: &Row) -> bool {
    words(row)
        .iter()
        .any(|word| word == "not read yet" || word == "waiting")
}

/// The words of a list not read, in a row.
fn trouble(row: &Row) -> Option<String> {
    let said: Vec<String> = words(row)
        .into_iter()
        .filter(|word| word.starts_with("not read: "))
        .collect();
    (!said.is_empty()).then(|| said.join("; "))
}

#[test]
#[ignore = "needs the aws CLI signed in to a real AWS account"]
fn every_view_of_the_real_account_is_read() {
    let folder = tempfile::tempdir().expect("a folder");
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
        settings: json!({}),
        proxy: None,
        locale: "en".into(),
        started_for: StartedFor::Window,
    };
    let (mut client, left_out) = Client::start(
        &[env!("CARGO_BIN_EXE_unifyterm-aws").to_owned()],
        &params,
        Host::new("aws", None),
    )
    .expect("started");
    assert!(left_out.is_empty(), "{left_out:?}");
    let started = Instant::now();
    // The first read is done when the status line stops saying it is reading.
    let tone = loop {
        let told = client
            .notices(Duration::from_millis(500))
            .into_iter()
            .find_map(|notice| match notice {
                // Its words are counts only: profiles, machines running, alarms ringing.
                Notice::Status(status) => serde_json::to_value(status.tone)
                    .ok()
                    .filter(|tone| tone != "waiting")
                    .map(|tone| format!("{tone} ({})", status.text)),
                _ => None,
            });
        if let Some(tone) = told {
            break tone;
        }
        assert!(started.elapsed() < WAIT, "no status after reading");
    };
    println!("status after the first read: {tone}");
    let read: BTreeMap<&str, Vec<Row>> = loop {
        let all: BTreeMap<&str, anyhow::Result<Vec<Row>>> = VIEWS
            .iter()
            .map(|view| (*view, rows(&mut client, view)))
            .collect();
        let settled = all
            .values()
            .all(|rows| rows.as_ref().is_ok_and(|rows| !rows.iter().any(waiting)));
        if settled {
            break all
                .into_iter()
                .map(|(view, rows)| (view, rows.expect("read")))
                .collect();
        }
        assert!(
            started.elapsed() < WAIT,
            "not read in time: {:?}",
            all.iter()
                .map(|(view, rows)| (
                    view,
                    rows.as_ref().map(Vec::len).map_err(ToString::to_string)
                ))
                .collect::<Vec<_>>()
        );
        std::thread::sleep(Duration::from_millis(500));
    };
    println!("read in {:.1} s", started.elapsed().as_secs_f64());
    let mut troubles = Vec::new();
    for (view, rows) in &read {
        let in_red = rows
            .iter()
            .filter(|row| serde_json::to_value(row.tone).ok() == Some(json!("red")))
            .count();
        println!("{view}: {} rows, {in_red} red", rows.len());
        for row in rows {
            if let Some(said) = trouble(row) {
                troubles.push(format!("{view}: {said}"));
            }
        }
    }
    client.shutdown();
    assert!(troubles.is_empty(), "{troubles:#?}");
    assert!(!read["profiles"].is_empty(), "signed in, yet no profile");
}
