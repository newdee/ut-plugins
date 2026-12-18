//! The plugin as UnifyTerm runs it: started and spoken to by UnifyTerm's own client
//! (`unifyterm-plugin`). The window is `ut-queuewin`'s, whose own tests hold Kafka's reading
//! against a real broker; these hold what the Kafka plugin offers. Every name here is made up.

use std::time::Duration;

use serde_json::{Value, json};
use unifyterm_plugin::client::Client;
use unifyterm_plugin::host::Host;
use unifyterm_plugin::types::{
    ActionDone, ActionRunParams, HostInfo, InitializeParams, StartedFor,
};
use unifyterm_plugin::wire::{AddSource, RunAction};

const SEP: char = '\u{1f}';

fn plugin() -> String {
    env!("CARGO_BIN_EXE_unifyterm-kafka").to_owned()
}

fn start(folder: &tempfile::TempDir, settings: Value) -> Client {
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
    let (client, left_out) =
        Client::start(&[plugin()], &params, Host::new("kafka", None)).expect("started");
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
fn the_window_offers_kafka_s_fields_p_and_the_agents_peek() {
    let folder = tempfile::tempdir().expect("a folder");
    let client = start(&folder, json!({}));
    let clashes: Vec<String> = ut_testkit::taken_in(&client.manifest)
        .iter()
        .map(ToString::to_string)
        .collect();
    assert_eq!(clashes, Vec::<String>::new());
    let manifest = serde_json::to_value(&client.manifest).expect("JSON");
    assert_eq!(
        (&manifest["name"], &manifest["title"], &manifest["version"]),
        (
            &json!("kafka"),
            &json!("Kafka"),
            &json!(env!("CARGO_PKG_VERSION"))
        )
    );
    let form = &manifest["views"][0]["components"][0];
    assert_eq!(
        ids(&form["fields"], "id"),
        ["name", "address", "user", "password", "tls", "mechanism"],
        "no engine to choose, no virtual host"
    );
    assert_eq!(form["fields"][1]["hint"], "Kafka host:9092,host:9092");
    assert_eq!(
        form["fields"][5].get("hint"),
        None,
        "SASL is Kafka's own here"
    );
    assert_eq!(
        ids(&manifest["actions"], "id"),
        ["peek", "readers", "terminal", "refresh"],
        "no P: that is RabbitMQ's"
    );
    assert_eq!(ids(&manifest["tools"], "name"), ["lag", "peek"]);
    let peek = &manifest["tools"][1];
    let title = peek["title"].as_str().expect("a title");
    assert!(
        title.starts_with("The last messages of a Kafka topic") && !title.contains("RabbitMQ"),
        "{title}"
    );
    assert_eq!(
        peek["inputSchema"]["properties"]["partition"]["description"],
        "Only this partition: Kafka \"3\"."
    );
}

#[test]
fn t_on_a_secured_kafka_gives_kcat_its_settings_but_not_the_password() {
    let folder = tempfile::tempdir().expect("a folder");
    // Any program that is there stands for kcat: the tab is only described, not run. No engine
    // is named: the plugin's is Kafka.
    let settings = json!({"kcat": plugin(), "connections": [
        {"name": "events", "address": "127.0.0.1:9", "user": "reader",
         "password_env": "KAFKA_TEST_NO_SUCH_VARIABLE", "mechanism": "PLAIN", "tls": "on"}]});
    let mut client = start(&folder, settings);
    let done = act(&mut client, "terminal", &format!("c{SEP}events")).expect("a tab");
    let command = serde_json::to_value(done.tab.expect("a tab")).expect("JSON")["command"].clone();
    assert_eq!(
        command,
        json!([
            plugin(),
            "-L",
            "-b",
            "127.0.0.1:9",
            "-X",
            "security.protocol=SASL_SSL",
            "-X",
            "sasl.mechanism=PLAIN",
            "-X",
            "sasl.username=reader"
        ])
    );
}

#[test]
fn a_connection_is_held_to_kafka_s_address_and_kept_as_kafka() {
    let folder = tempfile::tempdir().expect("a folder");
    let mut client = start(&folder, json!({}));
    let add = |fields: Value| {
        serde_json::from_value(json!({"view": "connections", "fields": fields})).expect("params")
    };
    let refused = client
        .call::<AddSource>(&add(
            json!({"name": "events", "address": "http://10.0.0.5:9092"}),
        ))
        .expect_err("not an address");
    assert!(
        refused
            .to_string()
            .contains("Not an address for kafka: it takes host:port (several split by , or ;)"),
        "{refused}"
    );
    let refused = client
        .call::<AddSource>(&add(
            json!({"name": "events", "engine": "rocketmq", "address": "10.0.0.5:9876"}),
        ))
        .expect_err("not Kafka");
    assert!(
        refused.to_string().contains("No engine rocketmq: kafka"),
        "{refused}"
    );
    // TEST-NET-1: nothing answers; the read that follows fails on its own time.
    let added = client
        .call::<AddSource>(&add(
            json!({"name": "events", "address": "192.0.2.1:9092", "mechanism": "plain"}),
        ))
        .expect("added");
    assert_eq!(added.id, "events");
    let kept =
        std::fs::read_to_string(folder.path().join("data").join("connections.json")).expect("kept");
    assert!(
        kept.contains("\"engine\":\"kafka\"") && kept.contains("\"mechanism\":\"PLAIN\""),
        "{kept}"
    );
    assert!(!kept.contains("password"), "no password is kept: {kept}");
}

/// Started for the web page beside the window: it says so, the connections added by both
/// runs in turn are all kept, the one the window added is read by the web page at once, and
/// nothing is told.
#[test]
fn a_run_for_the_web_page_shares_the_connections_with_the_window() {
    use ut_testkit::web::{WebRun, methods};
    let folder = tempfile::tempdir().expect("a folder");
    let mut window = start(&folder, json!({}));
    let mut web = WebRun::start(
        std::path::Path::new(&plugin()),
        &folder.path().join("data"),
        &json!({}),
    );
    assert_eq!(web.manifest["startedFor"], "web");
    let fields = |name: &str| json!({"view": "connections", "fields": {"name": name, "address": "127.0.0.1:9"}});
    let add = |window: &mut Client, name: &str| {
        window
            .call::<AddSource>(&serde_json::from_value(fields(name)).expect("params"))
            .expect("added");
    };
    add(&mut window, "first");
    web.call("sources/add", &fields("second")).expect("added");
    add(&mut window, "third");
    let kept: Value = serde_json::from_str(
        &std::fs::read_to_string(folder.path().join("data").join("connections.json"))
            .expect("kept"),
    )
    .expect("JSON");
    assert_eq!(ids(&kept, "name"), ["first", "second", "third"]);
    // The window's last one: read by the web page at once (refused, as nothing answers there),
    // before anything the web page changes reads the file.
    web.call("rows/list", &json!({"view": "topics"}))
        .expect("listed");
    let listed = web
        .call("sources/list", &json!({"view": "connections"}))
        .expect("listed");
    let third = listed["sources"]
        .as_array()
        .expect("sources")
        .iter()
        .find(|entry| entry["id"] == "third")
        .cloned()
        .expect("the window's connection shown");
    assert_eq!(third["state"]["tone"], "wrong", "read at once: {third}");
    let taken = web
        .call("sources/add", &fields("third"))
        .expect_err("taken by the window");
    assert!(
        taken.to_string().contains("A connection has that name"),
        "{taken}"
    );
    web.call(
        "action/run",
        &json!({"action": "refresh", "view": "connections"}),
    )
    .expect("refreshed");
    assert_eq!(
        methods(&web.notices(Duration::from_secs(1))),
        Vec::<String>::new()
    );
    window.shutdown();
}
