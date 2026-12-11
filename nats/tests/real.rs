//! The plugin, built with NATS's client only, against a real server:
//! `NATS_TEST_ADDRESS` (`nats://host:4222`, with JetStream; skipped when unset; its user and
//! password in `NATS_TEST_USER` / `NATS_TEST_PASSWORD` when it asks) with a stream `orders` holding
//! at least one message. The engine's own tests (`ut-queuewin`) check its reading
//! in depth; this checks the plugin as it is built and shipped reaches the cluster, lists the
//! stream and peeks at it.

use std::time::{Duration, Instant};

use serde_json::{Value, json};
use unifyterm_plugin::client::Client;
use unifyterm_plugin::host::Host;
use unifyterm_plugin::types::{
    ActionRunParams, HostInfo, InitializeParams, ItemsListParams, Row, StartedFor,
};
use unifyterm_plugin::wire::{ListRows, RunAction};

const SEP: char = '\u{1f}';

fn rows(client: &mut Client, view: &str) -> Vec<Row> {
    filtered(client, view, None)
}

fn filtered(client: &mut Client, view: &str, filter: Option<&str>) -> Vec<Row> {
    client
        .call::<ListRows>(&ItemsListParams {
            view: view.into(),
            filter: filter.map(str::to_owned),
            query: None,
            cursor: None,
        })
        .expect("rows")
        .rows
}

/// The plugin started on `NATS_TEST_ADDRESS` with `settings` besides the connection, once it
/// lists `orders`; none when the address is not set.
fn started(settings: &Value) -> Option<(Client, tempfile::TempDir)> {
    let Ok(address) = std::env::var("NATS_TEST_ADDRESS") else {
        eprintln!("skipped: NATS_TEST_ADDRESS is not set");
        return None;
    };
    let folder = tempfile::tempdir().expect("a folder");
    let mut all = json!({"connections": [{
        "name": "real", "address": address,
        "user": std::env::var("NATS_TEST_USER").unwrap_or_default(),
        "password_env": "NATS_TEST_PASSWORD"}]});
    if let (Some(all), Some(given)) = (all.as_object_mut(), settings.as_object()) {
        all.extend(given.clone());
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
        settings: all,
        proxy: None,
        locale: "en".into(),
        started_for: StartedFor::Window,
    };
    let (mut client, _) = Client::start(
        &[env!("CARGO_BIN_EXE_unifyterm-nats").to_owned()],
        &params,
        Host::new("nats", None),
    )
    .expect("started");
    let until = Instant::now() + Duration::from_secs(40);
    loop {
        let listed = rows(&mut client, "topics");
        if listed.iter().any(|row| row.id == orders()) {
            break;
        }
        assert!(Instant::now() < until, "orders not listed: {listed:?}");
        std::thread::sleep(Duration::from_millis(200));
    }
    Some((client, folder))
}

fn orders() -> String {
    format!("t{SEP}real{SEP}{SEP}orders")
}

fn peek(client: &mut Client) -> String {
    client
        .call::<RunAction>(&ActionRunParams {
            action: "peek".into(),
            view: "topics".into(),
            item: Some(orders()),
            message: None,
            compose: None,
            form: None,
            items: None,
        })
        .expect("peeked")
        .note
        .unwrap_or_default()
}

#[test]
fn a_real_server_s_stream_is_listed_and_peeked() {
    let Some((mut client, _folder)) = started(&json!({"peek_count": 5})) else {
        return;
    };
    let note = peek(&mut client);
    assert!(note.ends_with("of orders"), "{note}");
    let messages = rows(&mut client, "messages");
    assert!(!messages.is_empty(), "{note}");
    assert!(
        messages
            .iter()
            .all(|row| row.cells.get("offset").is_some_and(Value::is_number)),
        "{messages:?}"
    );
    // With the fixture's second stream `audit` (one message, also a consumer `billing`), each
    // consumer is its own row.
    let consumers = rows(&mut client, "groups");
    let billing: Vec<(&str, Option<&Value>)> = consumers
        .iter()
        .filter(|row| row.id.ends_with(&format!("{SEP}billing")))
        .map(|row| (row.id.as_str(), row.cells.get("name")))
        .collect();
    if billing.len() > 1 {
        assert_eq!(
            billing,
            [
                (
                    format!("g{SEP}real{SEP}audit{SEP}billing").as_str(),
                    Some(&json!("audit/billing"))
                ),
                (
                    format!("g{SEP}real{SEP}orders{SEP}billing").as_str(),
                    Some(&json!("orders/billing"))
                ),
            ],
            "{consumers:?}"
        );
    }
    println!("SHOWN {note}; {} consumers named billing", billing.len());
}

/// The settings reach what is shown (the fixture's consumer `billing` of `orders` has read none
/// of its 3 or more messages): `peek_count` 2 peeks 2; `lag_warn` 0 makes it lagging, 1000 not.
#[test]
fn the_settings_change_what_is_shown() {
    let billing = format!("g{SEP}real{SEP}orders{SEP}billing");
    let Some((mut client, _folder)) = started(&json!({"peek_count": 2, "lag_warn": 0})) else {
        return;
    };
    let note = peek(&mut client);
    assert_eq!(rows(&mut client, "messages").len(), 2, "{note}");
    let lagging = filtered(&mut client, "groups", Some("Lagging"));
    assert!(lagging.iter().any(|row| row.id == billing), "{lagging:?}");
    client.shutdown();
    let Some((mut client, _folder)) = started(&json!({"lag_warn": 1000})) else {
        return;
    };
    let lagging = filtered(&mut client, "groups", Some("Lagging"));
    assert!(!lagging.iter().any(|row| row.id == billing), "{lagging:?}");
    println!("SET peek_count 2: {note}; lag_warn 0: lagging, 1000: not");
}
