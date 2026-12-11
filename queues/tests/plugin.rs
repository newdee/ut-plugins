//! queues 0.2.0, its last release, as UnifyTerm runs it: the window of all three engines as
//! before (the window is `ut-queuewin`'s, tested there and in the kafka, rabbitmq and rocketmq
//! plugins), and a status line that says which plugin to install instead.

use std::time::{Duration, Instant};

use serde_json::{Value, json};
use unifyterm_plugin::client::Client;
use unifyterm_plugin::host::Host;
use unifyterm_plugin::types::{HostInfo, InitializeParams, StartedFor};
use unifyterm_plugin::wire::Notice;

fn start(folder: &tempfile::TempDir, locale: &str) -> Client {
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
        locale: locale.into(),
        started_for: StartedFor::Window,
    };
    let (client, left_out) = Client::start(
        &[env!("CARGO_BIN_EXE_unifyterm-queues").to_owned()],
        &params,
        Host::new("queues", None),
    )
    .expect("started");
    assert!(
        left_out.is_empty(),
        "UnifyTerm leaves nothing out: {left_out:?}"
    );
    client
}

fn ids<'a>(list: &'a Value, key: &str) -> Vec<&'a str> {
    list.as_array()
        .expect("a list")
        .iter()
        .filter_map(|one| one[key].as_str())
        .collect()
}

/// The first status line the plugin says.
fn status(client: &mut Client) -> String {
    let until = Instant::now() + Duration::from_secs(20);
    while Instant::now() < until {
        for notice in client.notices(Duration::from_millis(100)) {
            if let Notice::Status(status) = notice {
                return status.text;
            }
        }
    }
    panic!("no status line");
}

#[test]
fn the_last_release_keeps_all_three_engines_and_says_where_they_went() {
    let folder = tempfile::tempdir().expect("a folder");
    let mut client = start(&folder, "en");
    let clashes: Vec<String> = ut_testkit::taken_in(&client.manifest)
        .iter()
        .map(ToString::to_string)
        .collect();
    assert_eq!(clashes, Vec::<String>::new());
    let manifest = serde_json::to_value(&client.manifest).expect("JSON");
    assert_eq!(
        (&manifest["name"], &manifest["title"], &manifest["version"]),
        (
            &json!("queues"),
            &json!("Message queues"),
            &json!(env!("CARGO_PKG_VERSION"))
        )
    );
    let fields = &manifest["views"][0]["components"][0]["fields"];
    assert_eq!(
        ids(fields, "id"),
        [
            "name",
            "engine",
            "address",
            "user",
            "password",
            "tls",
            "mechanism",
            "vhost"
        ]
    );
    assert_eq!(
        fields[1]["choices"],
        json!(["kafka", "rabbitmq", "rocketmq"])
    );
    assert_eq!(
        fields[2]["hint"],
        "Kafka host:9092,host:9092 · RabbitMQ http://host:15672 (its management API) · RocketMQ name server host:9876"
    );
    assert_eq!(
        ids(&manifest["actions"], "id"),
        ["peek", "peek_requeue", "readers", "terminal", "refresh"]
    );
    assert_eq!(ids(&manifest["tools"], "name"), ["lag", "peek"]);
    assert_eq!(
        status(&mut client),
        "0 topics · Split: install the kafka, rabbitmq or rocketmq plugin instead (this one gets no more releases)"
    );

    let folder = tempfile::tempdir().expect("a folder");
    let mut client = start(&folder, "zh-CN");
    assert_eq!(
        status(&mut client),
        "0 个主题 · 已拆分：请改装 kafka、rabbitmq 或 rocketmq 插件（本插件不再更新）"
    );
}
