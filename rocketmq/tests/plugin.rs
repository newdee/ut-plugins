//! The plugin as UnifyTerm runs it: started and spoken to by UnifyTerm's own client
//! (`unifyterm-plugin`). The window is `ut-queuewin`'s, whose own tests hold RocketMQ's reading
//! against a real name server; these hold what the RocketMQ plugin offers. Every name here is
//! made up.

use serde_json::{Value, json};
use unifyterm_plugin::client::Client;
use unifyterm_plugin::host::Host;
use unifyterm_plugin::types::{
    ActionDone, ActionRunParams, HostInfo, InitializeParams, StartedFor,
};
use unifyterm_plugin::wire::{AddSource, RunAction};

const SEP: char = '\u{1f}';

fn plugin() -> String {
    env!("CARGO_BIN_EXE_unifyterm-rocketmq").to_owned()
}

fn start(folder: &tempfile::TempDir, locale: &str, settings: Value) -> Client {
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
        locale: locale.into(),
        started_for: StartedFor::Window,
    };
    let (client, left_out) =
        Client::start(&[plugin()], &params, Host::new("rocketmq", None)).expect("started");
    assert!(
        left_out.is_empty(),
        "UnifyTerm leaves nothing out: {left_out:?}"
    );
    client
}

fn act(client: &mut Client, action: &str, item: &str) -> anyhow::Result<ActionDone> {
    client.call::<RunAction>(&ActionRunParams {
        action: action.into(),
        view: "topics".into(),
        item: Some(item.to_owned()),
        message: None,
        compose: None,
        form: None,
        items: None,
    })
}

fn ids<'a>(list: &'a Value, key: &str) -> Vec<&'a str> {
    list.as_array()
        .expect("a list")
        .iter()
        .filter_map(|one| one[key].as_str())
        .collect()
}

#[test]
fn the_window_offers_rocketmq_s_fields_p_and_the_agents_peek() {
    let folder = tempfile::tempdir().expect("a folder");
    let client = start(&folder, "en", json!({}));
    let clashes: Vec<String> = ut_testkit::taken_in(&client.manifest)
        .iter()
        .map(ToString::to_string)
        .collect();
    assert_eq!(clashes, Vec::<String>::new());
    let manifest = serde_json::to_value(&client.manifest).expect("JSON");
    assert_eq!(
        (&manifest["name"], &manifest["title"], &manifest["version"]),
        (
            &json!("rocketmq"),
            &json!("RocketMQ"),
            &json!(env!("CARGO_PKG_VERSION"))
        )
    );
    let form = &manifest["views"][0]["components"][0];
    assert_eq!(
        ids(&form["fields"], "id"),
        ["name", "address", "user", "password"],
        "no engine, no TLS (its client has none), no SASL, no virtual host"
    );
    assert_eq!(form["fields"][2]["hint"], "RocketMQ access key");
    assert_eq!(
        ids(&manifest["actions"], "id"),
        ["peek", "readers", "terminal", "refresh"]
    );
    assert_eq!(ids(&manifest["tools"], "name"), ["lag", "peek"]);
    assert_eq!(
        manifest["tools"][1]["inputSchema"]["properties"]["partition"]["description"],
        "Only this partition: RocketMQ \"broker-a:3\"."
    );

    let folder = tempfile::tempdir().expect("a folder");
    let client = start(&folder, "zh-CN", json!({}));
    let manifest = serde_json::to_value(&client.manifest).expect("JSON");
    assert_eq!(manifest["title"], "RocketMQ");
    assert_eq!(
        manifest["views"][0]["components"][0]["fields"][1]["hint"],
        "RocketMQ 填 name server host:9876"
    );
}

#[test]
fn t_on_a_connection_opens_mqadmin_on_its_name_server() {
    let folder = tempfile::tempdir().expect("a folder");
    // Any program that is there stands for mqadmin: the tab is only described, not run.
    let settings = json!({"mqadmin": plugin(), "connections": [
        {"name": "orders", "address": "127.0.0.1:9"}]});
    let mut client = start(&folder, "en", settings);
    let done = act(&mut client, "terminal", &format!("c{SEP}orders")).expect("a tab");
    let command = serde_json::to_value(done.tab.expect("a tab")).expect("JSON")["command"].clone();
    assert_eq!(command, json!([plugin(), "topicList", "-n", "127.0.0.1:9"]));
}

#[test]
fn a_connection_is_held_to_a_name_server_s_address() {
    let folder = tempfile::tempdir().expect("a folder");
    let mut client = start(&folder, "en", json!({}));
    let add = |fields: Value| {
        serde_json::from_value(json!({"view": "connections", "fields": fields})).expect("params")
    };
    let refused = client
        .call::<AddSource>(&add(json!({"name": "orders", "address": "10.0.0.5"})))
        .expect_err("no port");
    assert!(
        refused
            .to_string()
            .contains("Not an address for rocketmq: it takes host:port"),
        "{refused}"
    );
    // TEST-NET-1: nothing answers; the read that follows fails on its own time.
    let added = client
        .call::<AddSource>(&add(
            json!({"name": "orders", "address": "192.0.2.1:9876;192.0.2.2:9876"}),
        ))
        .expect("added");
    assert_eq!(added.id, "orders");
    let kept =
        std::fs::read_to_string(folder.path().join("data").join("connections.json")).expect("kept");
    assert!(kept.contains("\"engine\":\"rocketmq\""), "{kept}");
}
