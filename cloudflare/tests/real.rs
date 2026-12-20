//! The plugin with the real cf, against a made-up Cloudflare API served here: the shapes the
//! plugin reads from cf's output (paging on standard error, errors in cf's box, the account a call
//! is in) are the real cf's, not the fake's. Ignored: run at acceptance, with cf pointed at this
//! API by whoever runs it, its home a temporary folder (cf keeps its state there):
//!
//! ```text
//! CLOUDFLARE_API_BASE_URL=http://127.0.0.1:18788/client/v4
//! CLOUDFLARE_API_TOKEN=made-up-token
//! UT_CF='["node", "<…>/node_modules/cf/bin/cf"]'   (else cf on PATH)
//! HOME, USERPROFILE, APPDATA, LOCALAPPDATA, XDG_CONFIG_HOME=<a temporary folder>
//! cargo test -p unifyterm-cloudflare --test real -- --ignored
//! ```

use std::io::{BufRead as _, BufReader, Read as _, Write as _};
use std::net::TcpListener;
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use unifyterm_plugin::client::Client;
use unifyterm_plugin::host::Host;
use unifyterm_plugin::types::{
    HostInfo, InitializeParams, ItemsListParams, LogOpenParams, Row, StartedFor,
};
use unifyterm_plugin::wire::{ListRows, Notice, OpenLog};

const WAIT: Duration = Duration::from_secs(120);
const PORT: u16 = 18788;
const SEP: char = '\u{1f}';
const ACCOUNT: &str = "0123456789abcdef0123456789abcdef";

fn id(parts: &[&str]) -> String {
    parts.join(&SEP.to_string())
}

/// 60 made-up zones (two pages of cf's 50), the first with 3 records; one Worker, 12 Pages
/// projects (two pages of 10), a tunnel; D1 refused.
fn answer(method: &str, path: &str, query: &str) -> (u16, Value) {
    let page = |items: Vec<Value>, most: usize| {
        let number = |key: &str, default: usize| {
            query
                .split('&')
                .find_map(|pair| pair.strip_prefix(&format!("{key}=")))
                .and_then(|value| value.parse::<usize>().ok())
                .unwrap_or(default)
        };
        let per_page = number("per_page", 20).min(most).max(1);
        let at = number("page", 1).max(1);
        let total = items.len();
        let shown: Vec<Value> = items
            .into_iter()
            .skip((at - 1) * per_page)
            .take(per_page)
            .collect();
        (
            200,
            json!({"success": true, "errors": [], "messages": [], "result": shown,
            "result_info": {"page": at, "per_page": per_page, "count": 0, "total_count": total,
                            "total_pages": total.div_ceil(per_page).max(1)}}),
        )
    };
    let one = |result: Value| {
        (
            200,
            json!({"success": true, "errors": [], "messages": [], "result": result}),
        )
    };
    let account = format!("/client/v4/accounts/{ACCOUNT}");
    match (method, path) {
        ("GET", "/client/v4/user/tokens/verify") => one(json!({"id": "t", "status": "active"})),
        ("GET", "/client/v4/user") => one(json!({"id": "u", "email": "made-up-person@example.com"})),
        ("GET", "/client/v4/memberships") => page(vec![json!({"id": "m", "account": {"id": ACCOUNT, "name": "Made-up"}})], 50),
        ("GET", "/client/v4/accounts") => page(vec![json!({"id": ACCOUNT, "name": "Made-up account"})], 50),
        ("GET", "/client/v4/zones") => page(
            (0..60)
                .map(|n| json!({"id": format!("{n:032x}"), "name": format!("zone{n:02}.example"),
                                "status": "active", "paused": false, "type": "full",
                                "plan": {"name": "Free Website"}, "account": {"id": ACCOUNT, "name": "x"}}))
                .collect(),
            50,
        ),
        ("GET", path) if path.starts_with("/client/v4/zones/") && path.ends_with("/dns_records") => {
            let records = if path.contains(&format!("{:032x}", 0)) {
                vec![json!({"id": "r1", "name": "zone00.example", "type": "A", "content": "192.0.2.1", "proxied": true, "ttl": 1}),
                     json!({"id": "r2", "name": "zone00.example", "type": "MX", "content": "mail.zone00.example", "priority": 10, "ttl": 300}),
                     json!({"id": "r3", "name": "zone00.example", "type": "TXT", "content": "v=spf1 -all", "ttl": 1})]
            } else {
                Vec::new()
            };
            page(records, 5_000_000)
        }
        ("GET", path) if path == format!("{account}/workers/workers") => page(
            vec![json!({"id": "w1", "name": "api", "observability": {"enabled": true},
                        "updated_on": "2026-12-01T00:00:00Z"})],
            100,
        ),
        ("GET", path) if path == format!("{account}/pages/projects") => page(
            (0..12).map(|n| json!({"name": format!("site{n:02}"), "domains": [format!("site{n:02}.pages.dev")],
                                   "latest_deployment": {"id": "d", "latest_stage": {"name": "deploy", "status": "success"}}}))
                .collect(),
            10,
        ),
        ("GET", path) if path == format!("{account}/d1/database") => (
            403,
            json!({"success": false, "errors": [{"code": 10000, "message": "Authentication error"}],
                   "messages": [], "result": null}),
        ),
        ("GET", path) if path == format!("{account}/storage/kv/namespaces") => page(vec![json!({"id": "kv1", "title": "sessions"})], 1000),
        ("GET", path) if path == format!("{account}/r2/buckets") => one(json!({"buckets": [{"name": "images", "location": "weur"}]})),
        // cf 1.1 asks `/tunnels`, cf 1.2 `/cfd_tunnel`.
        ("GET", path) if path == format!("{account}/tunnels") || path == format!("{account}/cfd_tunnel") => page(
            vec![json!({"id": "t1", "name": "home", "status": "healthy", "tun_type": "cfd_tunnel",
                        "connections": [{"colo_name": "ams", "client_version": "2026.11.0"}]})],
            1000,
        ),
        _ => (
            404,
            json!({"success": false, "errors": [{"code": 7003, "message": format!("Could not route to {path}")}],
                   "messages": [], "result": null}),
        ),
    }
}

fn serve() -> std::sync::Arc<std::sync::Mutex<Vec<String>>> {
    let asked = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let listener = TcpListener::bind(("127.0.0.1", PORT)).expect("the port");
    let told = std::sync::Arc::clone(&asked);
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let told = std::sync::Arc::clone(&told);
            std::thread::spawn(move || {
                let mut stream = stream;
                let Ok(clone) = stream.try_clone() else {
                    return;
                };
                let mut reader = BufReader::new(clone);
                let mut first = String::new();
                if reader.read_line(&mut first).is_err() {
                    return;
                }
                let mut length = 0;
                loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line).is_err() {
                        return;
                    }
                    let line = line.trim_end();
                    if line.is_empty() {
                        break;
                    }
                    if let Some((name, value)) = line.split_once(':')
                        && name.eq_ignore_ascii_case("content-length")
                    {
                        length = value.trim().parse().unwrap_or(0);
                    }
                }
                let mut body = vec![0; length];
                let _ = reader.read_exact(&mut body);
                let mut parts = first.split_whitespace();
                let method = parts.next().unwrap_or_default().to_owned();
                let target = parts.next().unwrap_or_default().to_owned();
                let (path, query) = target.split_once('?').unwrap_or((&target, ""));
                told.lock()
                    .expect("told")
                    .push(format!("{method} {target}"));
                let (status, body) = answer(&method, path, query);
                let body = body.to_string();
                let _ = write!(
                    stream,
                    "HTTP/1.1 {status} X\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                    body.len()
                );
            });
        }
    });
    asked
}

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

fn word(row: &Row, column: &str) -> String {
    let value = row.cells.get(column).cloned().unwrap_or(Value::Null);
    value
        .get("text")
        .and_then(Value::as_str)
        .or_else(|| value.as_str())
        .unwrap_or_default()
        .to_owned()
}

#[allow(clippy::too_many_lines)] // One read of every view, in order.
#[test]
#[ignore = "needs the real cf, pointed at this test's made-up API"]
fn the_real_cf_is_read_as_the_plugin_expects() {
    let asked = serve();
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
    let until = Instant::now() + WAIT;
    let storage = loop {
        if let Ok(rows) = rows(&mut client, "storage")
            && rows.iter().any(|row| row.id.starts_with('b'))
        {
            break rows;
        }
        assert!(
            Instant::now() < until,
            "not read in time: {:?}",
            asked.lock().expect("asked")
        );
        std::thread::sleep(Duration::from_millis(500));
    };
    // D1 refused: Cloudflare's words and code, through cf's box.
    let d1 = storage
        .iter()
        .find(|row| row.id == id(&["g", ACCOUNT, "d"]))
        .expect("D1's row");
    assert_eq!(word(d1, "kind"), "not read: Authentication error (10000)");
    let zones = rows(&mut client, "zones").expect("zones");
    assert_eq!(
        zones.iter().filter(|row| row.id.starts_with('z')).count(),
        60,
        "both pages"
    );
    let first = zones
        .iter()
        .find(|row| row.id == id(&["z", ACCOUNT, &format!("{:032x}", 0)]))
        .expect("zone00");
    assert_eq!(first.cells.get("records"), Some(&json!(3)));
    let workers = rows(&mut client, "workers").expect("workers");
    assert_eq!(
        workers.iter().filter(|row| row.id.starts_with('p')).count(),
        12,
        "two pages of 10"
    );
    let tunnels = rows(&mut client, "tunnels").expect("tunnels");
    assert_eq!(word(&tunnels[0], "status"), "healthy");
    let paths = asked.lock().expect("asked").clone();
    assert!(
        paths
            .iter()
            .any(|one| one.contains("/zones?") && one.contains("page=2")),
        "{paths:?}"
    );
    assert!(
        paths
            .iter()
            .any(|one| one.contains("/pages/projects?") && one.contains("page=2")),
        "{paths:?}"
    );
    assert!(
        paths.iter().any(
            |one| (one.contains("/tunnels?") || one.contains("/cfd_tunnel?"))
                && one.contains("is_deleted=false")
        ),
        "{paths:?}"
    );
    // The live tail against an API that has none: the log ends in cf's words.
    let opened = client
        .call::<OpenLog>(&LogOpenParams {
            view: "logs".into(),
            item: Some(id(&["w", ACCOUNT, "api"])),
            filter: None,
            since: None,
        })
        .expect("opened");
    let until = Instant::now() + WAIT;
    let why = loop {
        let ended = client
            .notices(Duration::from_millis(500))
            .into_iter()
            .find_map(|notice| match notice {
                Notice::LogEnded(ended) if ended.stream == opened.stream => Some(ended.why),
                _ => None,
            });
        if let Some(why) = ended {
            break why;
        }
        assert!(Instant::now() < until, "no end told");
    };
    println!("the tail ended: {why}");
    assert!(why.starts_with("The log ended: "), "{why}");
    assert!(
        !why.contains('│') && !why.contains("made-up-token"),
        "{why}"
    );
    client.shutdown();
}
