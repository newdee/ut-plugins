//! The plugin against the real internet: a site's certificate from the system's roots, a domain
//! from its registry's RDAP (found through IANA's bootstrap) and one only WHOIS knows (.cn).
//! Skipped unless `CHECKS_TEST_REAL=1`: it needs the network, and the answers are not ours.

use std::time::{Duration, Instant};

use serde_json::{Value, json};
use unifyterm_plugin::client::Client;
use unifyterm_plugin::host::Host;
use unifyterm_plugin::types::{HostInfo, InitializeParams, Row, StartedFor};
use unifyterm_plugin::wire::{GetRow, ListRows};

const WAIT: Duration = Duration::from_secs(60);
const SEP: char = '\u{1f}';

fn rows(client: &mut Client, view: &str) -> Vec<Row> {
    client
        .call::<ListRows>(&serde_json::from_value(json!({"view": view})).expect("params"))
        .expect("rows")
        .rows
}

fn when(client: &mut Client, view: &str, done: impl Fn(&[Row]) -> bool) -> Vec<Row> {
    let until = Instant::now() + WAIT;
    loop {
        let found = rows(client, view);
        if done(&found) {
            return found;
        }
        assert!(
            Instant::now() < until,
            "{view}: {:#?}",
            found
                .iter()
                .map(|row| (&row.id, &row.cells))
                .collect::<Vec<_>>()
        );
        std::thread::sleep(Duration::from_millis(500));
    }
}

fn cell<'a>(rows: &'a [Row], id: &str, column: &str) -> &'a Value {
    rows.iter()
        .find(|row| row.id == id)
        .and_then(|row| row.cells.get(column))
        .unwrap_or(&Value::Null)
}

#[test]
fn real_sites_certificates_and_domains() {
    if std::env::var("CHECKS_TEST_REAL").as_deref() != Ok("1") {
        eprintln!("skipped: CHECKS_TEST_REAL is not 1");
        return;
    }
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
        settings: json!({"checks": [
            {"name": "site", "target": "https://www.rust-lang.org/"},
            // A direct connection (a `tls` check takes no proxy): to a server reached directly
            // where github.com is not always (it timed out there one run in three).
            {"name": "tls", "kind": "tls", "target": "www.rust-lang.org"},
            {"name": "com", "kind": "domain", "target": "github.com"},
            {"name": "cn", "kind": "domain", "target": "baidu.cn"}
        ]}),
        proxy: std::env::var("CHECKS_TEST_PROXY").ok(),
        locale: "en".into(),
        started_for: StartedFor::Window,
    };
    let host = Host::new("checks", None);
    let (mut client, _) = Client::start(
        &[env!("CARGO_BIN_EXE_unifyterm-checks").to_owned()],
        &params,
        host,
    )
    .expect("started");
    let checks = when(&mut client, "checks", |rows| {
        ["site", "tls"]
            .iter()
            .all(|name| !cell(rows, &format!("c{SEP}{name}"), "checked").is_null())
    });
    for name in ["site", "tls"] {
        let id = format!("c{SEP}{name}");
        let state = cell(&checks, &id, "state")["text"]
            .as_str()
            .unwrap_or_default();
        if !["up", "slow"].contains(&state) {
            // Its error, to tell the network from the plugin.
            let said = client
                .call::<GetRow>(
                    &serde_json::from_value(json!({"view": "checks", "id": id})).expect("params"),
                )
                .map(|details| serde_json::to_value(details).unwrap_or_default());
            panic!("{name}: {state} (slow: a far site, no proxy): {said:?}");
        }
        let days = cell(&checks, &id, "cert")["text"]
            .as_str()
            .and_then(|days| days.parse::<i64>().ok());
        assert!(
            days.is_some_and(|days| (1..400).contains(&days)),
            "{name}: {days:?}"
        );
    }
    let domains = when(&mut client, "domains", |rows| {
        rows.len() == 3 && rows.iter().all(|row| row.cells.contains_key("read"))
    });
    // rust-lang.org too: the site's own domain, through the public-suffix list.
    for (name, from) in [
        ("github.com", "RDAP"),
        ("rust-lang.org", "RDAP"),
        ("baidu.cn", "WHOIS"),
    ] {
        let id = format!("d{SEP}{name}");
        assert_eq!(cell(&domains, &id, "from"), from, "{name}: {domains:?}");
        let days = cell(&domains, &id, "days")["text"]
            .as_str()
            .and_then(|days| days.parse::<i64>().ok());
        assert!(days.is_some_and(|days| days > 0), "{name}: {days:?}");
        assert!(
            !cell(&domains, &id, "registrar")
                .as_str()
                .unwrap_or_default()
                .is_empty(),
            "{name}"
        );
    }
    client.shutdown();
}
