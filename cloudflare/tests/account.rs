//! The plugin with the real cf against the person's own Cloudflare account, read only. Ignored:
//! run at acceptance by whoever has signed cf in (best with a home of its own and read-only
//! scopes, so no other sign-in is touched):
//!
//! ```text
//! XDG_CONFIG_HOME=<a temporary folder>
//! cf auth login --no-use-keyring --scopes <the read scopes>
//! UT_CF='["node", "<…>/node_modules/cf/bin/cf"]'   (else cf on PATH)
//! cargo test -p unifyterm-cloudflare --test account -- --ignored --nocapture
//! ```
//!
//! Every view is read until nothing in it is waiting; then no row may say a list was not read,
//! and no view may fail. It prints only counts and the plugin's own words of trouble, never the
//! account's names, so its output can go into an acceptance record.

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use unifyterm_plugin::client::Client;
use unifyterm_plugin::host::Host;
use unifyterm_plugin::types::{HostInfo, InitializeParams, ItemsListParams, Row, StartedFor};
use unifyterm_plugin::wire::{ListRows, Notice};

const WAIT: Duration = Duration::from_secs(180);
const VIEWS: [&str; 6] = ["accounts", "zones", "dns", "workers", "storage", "tunnels"];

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

/// The words of trouble in a row: a list not read, or a red row (the first row of a view that
/// could read nothing new).
fn trouble(row: &Row) -> Option<String> {
    let said: Vec<String> = words(row)
        .into_iter()
        .filter(|word| word.starts_with("not read: "))
        .collect();
    if !said.is_empty() {
        return Some(said.join("; "));
    }
    (row.id == "!" || row.id == "-").then(|| words(row).join("; "))
}

#[test]
#[ignore = "needs cf signed in to a real Cloudflare account"]
fn every_view_of_the_real_account_is_read() {
    let folder = tempfile::tempdir().expect("a folder");
    let mut settings = json!({});
    if let Ok(cf) = std::env::var("UT_CF") {
        settings["cf"] = serde_json::from_str(&cf).unwrap_or(json!(cf));
    }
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
        settings,
        proxy: None,
        locale: "en".into(),
        started_for: StartedFor::Window,
    };
    let (mut client, left_out) = Client::start(
        &[env!("CARGO_BIN_EXE_unifyterm-cloudflare").to_owned()],
        &params,
        Host::new("cloudflare", None),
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
                Notice::Status(status) => serde_json::to_value(status.tone)
                    .ok()
                    .filter(|tone| tone != "waiting"),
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
        // Rows by the kind their id starts with (z zone, r record, w Worker, p Pages, …).
        let mut kinds: BTreeMap<String, usize> = BTreeMap::new();
        for row in rows {
            // An account's row is its id: counted, not shown.
            let kind = match row.id.split('\u{1f}').next().unwrap_or_default() {
                kind if kind.len() > 2 => "account".to_owned(),
                kind => kind.to_owned(),
            };
            *kinds.entry(kind).or_default() += 1;
            if let Some(said) = trouble(row) {
                troubles.push(format!("{view}: {said}"));
            }
        }
        println!("{view}: {} rows {kinds:?}", rows.len());
    }
    client.shutdown();
    assert!(troubles.is_empty(), "{troubles:#?}");
    assert!(
        read["accounts"].iter().any(|row| row.id != "-"),
        "signed in, yet no account"
    );
}
