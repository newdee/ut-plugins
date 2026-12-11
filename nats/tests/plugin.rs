//! The plugin as UnifyTerm runs it: started and spoken to by UnifyTerm's own client
//! (`unifyterm-plugin`). The window is `ut-queuewin`'s, whose own tests hold NATS's reading
//! against a real server; these hold what the NATS plugin offers. Every name here is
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
    env!("CARGO_BIN_EXE_unifyterm-nats").to_owned()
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
        Client::start(&[plugin()], &params, Host::new("nats", None)).expect("started");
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
fn the_window_offers_nats_s_fields_and_words_and_the_agents_peek() {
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
            &json!("nats"),
            &json!("NATS"),
            &json!(env!("CARGO_PKG_VERSION"))
        )
    );
    let form = &manifest["views"][0]["components"][0];
    assert_eq!(
        ids(&form["fields"], "id"),
        ["name", "address", "user", "password", "tls", "creds"],
        "no engine choice, no SASL, no virtual host"
    );
    assert_eq!(
        form["fields"][1]["hint"],
        "NATS nats://host:4222 (several split by ,)"
    );
    assert_eq!(
        ids(&manifest["actions"], "id"),
        ["peek", "readers", "terminal", "refresh"]
    );
    let titles = |view: &str| -> Vec<String> {
        let views = manifest["views"].as_array().expect("views");
        let found = views.iter().find(|one| one["id"] == view).expect(view);
        found["columns"]
            .as_array()
            .expect("columns")
            .iter()
            .filter_map(|column| column["title"].as_str().map(str::to_owned))
            .collect()
    };
    let views = manifest["views"].as_array().expect("views");
    let title_of = |id: &str| {
        views
            .iter()
            .find(|one| one["id"] == id)
            .map(|one| one["title"].clone())
    };
    assert_eq!(title_of("topics"), Some(json!("Streams")));
    assert_eq!(title_of("groups"), Some(json!("Consumers")));
    assert!(
        !titles("topics").iter().any(|title| title == "Partitions"),
        "a stream has no partitions: {:?}",
        titles("topics")
    );
    assert!(titles("messages").contains(&"Sequence".to_owned()));
    assert!(titles("messages").contains(&"Subject".to_owned()));
    assert_eq!(ids(&manifest["tools"], "name"), ["lag", "peek"]);
    let peek = &manifest["tools"][1]["inputSchema"]["properties"];
    assert!(peek.get("partition").is_none(), "{peek}");
    assert_eq!(peek["topic"]["description"], "The stream's name.");

    let folder = tempfile::tempdir().expect("a folder");
    let client = start(&folder, "zh-CN", json!({}));
    let manifest = serde_json::to_value(&client.manifest).expect("JSON");
    let form = &manifest["views"][0]["components"][0];
    assert_eq!(
        form["fields"][1]["hint"],
        "NATS 填 nats://host:4222（多个用 , 分隔）"
    );
    assert_eq!(form["fields"][5]["label"], "Creds 文件");
}

#[test]
fn t_opens_the_nats_cli_without_the_password() {
    let folder = tempfile::tempdir().expect("a folder");
    // Any program that is there stands for nats: the tab is only described, not run.
    let settings = json!({"nats_cli": plugin(), "connections": [
        {"name": "orders", "address": "nats://127.0.0.1:9", "user": "demo",
         "password_env": "UT_NATS_TEST_MADE_UP", "creds": "/tmp/made-up.creds"}]});
    let mut client = start(&folder, "en", settings);
    let done = act(&mut client, "terminal", &format!("c{SEP}orders")).expect("a tab");
    let command = serde_json::to_value(done.tab.expect("a tab")).expect("JSON")["command"].clone();
    assert_eq!(
        command,
        json!([
            plugin(),
            "stream",
            "ls",
            "-s",
            "nats://127.0.0.1:9",
            "--user",
            "demo",
            "--creds",
            "/tmp/made-up.creds"
        ])
    );
    assert!(!command.to_string().contains("UT_NATS_TEST_MADE_UP"));
}

#[test]
fn a_connection_is_held_to_a_nats_address() {
    let folder = tempfile::tempdir().expect("a folder");
    let mut client = start(&folder, "en", json!({}));
    let add = |fields: Value| {
        serde_json::from_value(json!({"view": "connections", "fields": fields})).expect("params")
    };
    let refused = client
        .call::<AddSource>(&add(
            json!({"name": "orders", "address": "nats://demo:made-up-secret@10.0.0.5:4222"}),
        ))
        .expect_err("a password in the address");
    let said = refused.to_string();
    assert!(said.contains("Not an address for nats"), "{said}");
    assert!(!said.contains("made-up-secret"), "{said}");
    // TEST-NET-1: nothing answers; the read that follows fails on its own time.
    let added = client
        .call::<AddSource>(&add(
            json!({"name": "orders", "address": "nats://192.0.2.1:4222, tls://192.0.2.2:4222"}),
        ))
        .expect("added");
    assert_eq!(added.id, "orders");
    let kept =
        std::fs::read_to_string(folder.path().join("data").join("connections.json")).expect("kept");
    assert!(kept.contains("\"engine\":\"nats\""), "{kept}");
}
