//! The plugin, built with RocketMQ's client only, against a real cluster:
//! `ROCKETMQ_TEST_ADDRESS` (the name server, `host:9876`; skipped when unset) with a topic
//! `orders` holding at least one message. The engine's own tests (`ut-queuewin`) check its reading
//! in depth; this checks the plugin as it is built and shipped reaches the cluster, lists the
//! topic and peeks at it.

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

#[test]
fn a_real_cluster_s_topic_is_listed_and_peeked() {
    let Ok(address) = std::env::var("ROCKETMQ_TEST_ADDRESS") else {
        eprintln!("skipped: ROCKETMQ_TEST_ADDRESS is not set");
        return;
    };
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
        settings: json!({"peek_count": 5, "connections": [{"name": "real", "address": address}]}),
        proxy: None,
        locale: "en".into(),
        started_for: StartedFor::Window,
    };
    let (mut client, _) = Client::start(
        &[env!("CARGO_BIN_EXE_unifyterm-rocketmq").to_owned()],
        &params,
        Host::new("rocketmq", None),
    )
    .expect("started");
    let orders = format!("t{SEP}real{SEP}{SEP}orders");
    let until = Instant::now() + Duration::from_secs(40);
    loop {
        let listed = rows(&mut client, "topics");
        if listed.iter().any(|row| row.id == orders) {
            break;
        }
        assert!(Instant::now() < until, "orders not listed: {listed:?}");
        std::thread::sleep(Duration::from_millis(200));
    }
    let done = client
        .call::<RunAction>(&ActionRunParams {
            action: "peek".into(),
            view: "topics".into(),
            item: Some(orders),
            message: None,
            compose: None,
            form: None,
            items: None,
        })
        .expect("peeked");
    let note = done.note.unwrap_or_default();
    assert!(note.ends_with("of orders"), "{note}");
    let messages = rows(&mut client, "messages");
    assert!(!messages.is_empty(), "{note}");
    assert!(
        messages
            .iter()
            .all(|row| row.cells.get("offset").is_some_and(Value::is_number)),
        "{messages:?}"
    );
    println!("SHOWN {note}");
}
