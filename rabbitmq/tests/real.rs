//! The plugin, built with RabbitMQ's client only, against a real server:
//! `RABBITMQ_TEST_ADDRESS` (the management API, `http://host:15672`; skipped when unset), its user
//! in `RABBITMQ_TEST_USER` and password in `RABBITMQ_TEST_PASSWORD`, with a virtual host `shop`
//! whose queue `orders` holds at least one message. The engine's own tests (`ut-queuewin`) check
//! its reading in depth; this checks the plugin as it is built and shipped reaches the server,
//! lists the queue, and that `P` puts back what it took.

use std::time::{Duration, Instant};

use serde_json::json;
use unifyterm_plugin::client::Client;
use unifyterm_plugin::host::Host;
use unifyterm_plugin::types::{
    ActionRunParams, HostInfo, InitializeParams, ItemsListParams, Row, StartedFor,
};
use unifyterm_plugin::wire::{ListRows, RunAction};

const SEP: char = '\u{1f}';

fn rows(client: &mut Client, view: &str) -> Vec<Row> {
    client
        .call::<ListRows>(&ItemsListParams {
            view: view.into(),
            filter: None,
            query: None,
            cursor: None,
        })
        .expect("rows")
        .rows
}

/// Waits for the queue's row with its backlog read.
fn backlog(client: &mut Client, id: &str) -> u64 {
    let until = Instant::now() + Duration::from_secs(40);
    loop {
        let listed = rows(client, "topics");
        if let Some(backlog) = listed
            .iter()
            .find(|row| row.id == id)
            .and_then(|row| row.cells.get("backlog"))
            .and_then(serde_json::Value::as_u64)
        {
            return backlog;
        }
        assert!(Instant::now() < until, "{id} not listed: {listed:?}");
        std::thread::sleep(Duration::from_millis(200));
    }
}

#[test]
fn a_real_server_s_queue_is_listed_and_peeked_and_put_back() {
    let Ok(address) = std::env::var("RABBITMQ_TEST_ADDRESS") else {
        eprintln!("skipped: RABBITMQ_TEST_ADDRESS is not set");
        return;
    };
    let user = std::env::var("RABBITMQ_TEST_USER").expect("RABBITMQ_TEST_USER");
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
        settings: json!({"peek_count": 5, "connections": [{"name": "real", "address": address,
            "user": user, "password_env": "RABBITMQ_TEST_PASSWORD", "vhost": "shop"}]}),
        proxy: None,
        locale: "en".into(),
        started_for: StartedFor::Window,
    };
    let (mut client, _) = Client::start(
        &[env!("CARGO_BIN_EXE_unifyterm-rabbitmq").to_owned()],
        &params,
        Host::new("rabbitmq", None),
    )
    .expect("started");
    let orders = format!("t{SEP}real{SEP}shop{SEP}orders");
    let before = backlog(&mut client, &orders);
    assert!(before > 0, "orders is empty");
    let done = client
        .call::<RunAction>(&ActionRunParams {
            action: "peek_requeue".into(),
            view: "topics".into(),
            item: Some(orders.clone()),
            message: None,
            compose: None,
            form: None,
            items: None,
        })
        .expect("peeked");
    let note = done.note.unwrap_or_default();
    assert!(note.contains("from orders (put back"), "{note}");
    let messages = rows(&mut client, "messages");
    assert_eq!(
        u64::try_from(messages.len()).expect("a count"),
        before.min(5),
        "{note}"
    );
    // Read again: every message taken is back. The connection's state is when it was last read
    // (to the second): a new one shows the read is new.
    let state = |client: &mut Client| {
        rows(client, "topics")
            .iter()
            .find(|row| row.id == format!("c{SEP}real"))
            .and_then(|row| row.cells.get("state").cloned())
    };
    let read_at = state(&mut client);
    std::thread::sleep(Duration::from_millis(1100));
    client
        .call::<RunAction>(&ActionRunParams {
            action: "refresh".into(),
            view: "topics".into(),
            item: None,
            message: None,
            compose: None,
            form: None,
            items: None,
        })
        .expect("read again");
    let until = Instant::now() + Duration::from_secs(20);
    while state(&mut client) == read_at {
        assert!(Instant::now() < until, "not read again");
        std::thread::sleep(Duration::from_millis(100));
    }
    assert_eq!(backlog(&mut client, &orders), before, "put back");
    println!("SHOWN {note}; backlog {before} before and after");
}
