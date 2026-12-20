//! The plugin as UnifyTerm runs it: started and spoken to by UnifyTerm's own client
//! (`unifyterm-plugin`), with a pretend cf behind it (`examples/fake_cf.rs`, answering in the
//! forms the real cf 1.1 gives, its lists shaped as Cloudflare's API reference shows) and a
//! pretend GraphQL Analytics API made here. Every account, zone, name and token is made up.

use std::collections::BTreeMap;
use std::io::{BufRead as _, BufReader, Read as _, Write as _};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use unifyterm_plugin::client::Client;
use unifyterm_plugin::host::{Host, Open};
use unifyterm_plugin::types::{
    ActionDone, ActionRunParams, HostInfo, InitializeParams, ItemsListParams, LogCloseParams,
    LogOpenParams, Row, RowDetails, RowGetParams, SeriesListParams, StartedFor, StatsGetParams,
};
use unifyterm_plugin::wire::{
    AddSource, CloseLog, GetRow, GetStats, ListRows, ListSeries, ListSources, Notice, OpenLog,
    RemoveSource, RunAction, UpdateSource,
};
use unifyterm_secrets::{FILE, Keeper, Key};

const WAIT: Duration = Duration::from_secs(30);
const SEP: char = '\u{1f}';
const OWNER: &str = "plugin:cloudflare";
const TOKEN: &str = "made-up-analytics-token";
const SHOP: &str = "a1";
const LAB: &str = "a2";
const SHOP_ZONE: &str = "zone-shop";
const BLOG_ZONE: &str = "zone-blog";
const LAB_ZONE: &str = "zone-lab";
const HOUR: i64 = 3_600_000;

fn plugin() -> String {
    env!("CARGO_BIN_EXE_unifyterm-cloudflare").to_owned()
}

fn fake_cf() -> PathBuf {
    Path::new(env!("CARGO_BIN_EXE_unifyterm-cloudflare"))
        .parent()
        .expect("its folder")
        .join("examples")
        .join(format!("fake_cf{}", std::env::consts::EXE_SUFFIX))
}

fn id(parts: &[&str]) -> String {
    parts.join(&SEP.to_string())
}

/// Milliseconds as a chart's points give them: whole and far below 2^53, so exact as 64.
#[allow(clippy::cast_precision_loss)]
fn point_time(millis: i64) -> f64 {
    millis as f64
}

fn now() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

fn iso(millis: i64) -> String {
    chrono::DateTime::from_timestamp_millis(millis)
        .expect("a time")
        .format("%Y-%m-%dT%H:%M:%SZ")
        .to_string()
}

fn zone(id: &str, name: &str, account: &str, status: &str, plan: &str) -> Value {
    json!({"id": id, "name": name, "status": status, "paused": false, "type": "full",
           "development_mode": 0, "name_servers": ["ada.ns.cloudflare.com", "bob.ns.cloudflare.com"],
           "original_name_servers": ["ns1.made-up-registrar.example"],
           "plan": {"id": "p", "name": plan}, "account": {"id": account, "name": "x"},
           "created_on": "2024-03-02T10:00:00Z", "modified_on": "2026-12-01T10:00:00Z",
           "activated_on": "2024-03-02T11:00:00Z"})
}

fn record(id: &str, name: &str, kind: &str, content: &str, proxied: bool) -> Value {
    json!({"id": id, "name": name, "type": kind, "content": content, "proxied": proxied,
           "proxiable": true, "ttl": 1, "comment": "", "tags": [],
           "created_on": "2025-01-01T00:00:00Z", "modified_on": "2025-06-01T00:00:00Z"})
}

fn tunnel(id: &str, name: &str, status: &str, places: &[&str]) -> Value {
    let connections: Vec<Value> = places
        .iter()
        .map(|place| {
            json!({"colo_name": place, "client_version": "2026.11.0",
                            "opened_at": iso(now() - 2 * HOUR), "id": "c", "uuid": "u",
                            "client_id": "x", "is_pending_reconnect": false})
        })
        .collect();
    json!({"id": id, "name": name, "status": status, "tun_type": "cfd_tunnel",
           "connections": connections, "conns_active_at": iso(now() - 2 * HOUR),
           "conns_inactive_at": null, "created_at": "2025-02-02T00:00:00Z",
           "config_src": "cloudflare", "account_tag": SHOP})
}

fn project(name: &str, status: &str) -> Value {
    json!({"name": name, "id": format!("pid-{name}"), "subdomain": format!("{name}.pages.dev"),
           "domains": [format!("{name}.pages.dev")], "production_branch": "main",
           "created_on": "2025-01-01T00:00:00Z",
           "source": {"type": "github", "config": {"owner": "made-up", "repo_name": name}},
           "latest_deployment": {"id": format!("d-{name}"), "environment": "production",
               "url": format!("https://abc.{name}.pages.dev"),
               "created_on": iso(now() - HOUR),
               "env_vars": {"API_KEY": {"type": "secret_text", "value": "made-up-secret-value"}},
               "latest_stage": {"name": "deploy", "status": status},
               "deployment_trigger": {"type": "github:push",
                   "metadata": {"branch": "main", "commit_message": "made-up change"}}}})
}

fn event(level: &str, message: &str) -> Value {
    json!({"timestamp": now(), "$metadata": {"level": level, "message": message,
           "service": "api", "url": "https://api.shop.example/orders", "statusCode": 200}})
}

/// Two accounts: the shop (two zones, its Workers, Pages, storage and tunnels) and the lab (one
/// zone, nothing else).
fn world() -> Value {
    json!({
        "who": "made-up-person@example.com",
        "accounts": [{"id": SHOP, "name": "Made-up Shop", "created_on": "2024-01-01T00:00:00Z"},
                     {"id": LAB, "name": "Made-up Lab"}],
        "zones": [zone(SHOP_ZONE, "shop.example", SHOP, "active", "Free Website"),
                  zone(BLOG_ZONE, "blog.example", SHOP, "pending", "Free Website"),
                  zone(LAB_ZONE, "lab.example", LAB, "active", "Pro Website")],
        "records": {
            SHOP_ZONE: [record("r1", "shop.example", "A", "192.0.2.10", true),
                        {"id": "r2", "name": "shop.example", "type": "MX",
                         "content": "mail.shop.example", "priority": 10, "proxied": false, "ttl": 300},
                        record("r3", "shop.example", "TXT", "\"v=spf1 -all\"", false),
                        {"id": "r4", "name": "www.shop.example", "type": "CNAME",
                         "content": "shop.example", "proxied": true, "ttl": 1,
                         "comment": "made-up comment", "tags": ["team:web"]}],
            BLOG_ZONE: [],
            LAB_ZONE: [record("r5", "lab.example", "A", "192.0.2.20", false)]
        },
        "workers": {SHOP: [
            {"id": "w-api", "name": "api", "created_on": "2025-01-01T00:00:00Z",
             "updated_on": iso(now() - 3 * HOUR), "deployed_on": iso(now() - 3 * HOUR),
             "observability": {"enabled": true},
             "references": {"domains": [{"hostname": "api.shop.example", "zone_id": SHOP_ZONE}]},
             "subdomain": {"enabled": false}, "tags": []},
            {"id": "w-cron", "name": "cron", "created_on": "2025-01-01T00:00:00Z",
             "updated_on": "2025-05-01T00:00:00Z", "subdomain": {"enabled": true}}
        ], LAB: []},
        "pages": {SHOP: [project("site", "success"), project("docs", "failure")], LAB: []},
        "d1": {SHOP: [{"uuid": "d1-orders", "name": "orders", "file_size": 1_048_576,
                       "num_tables": 4, "version": "production", "created_at": "2025-03-03T00:00:00Z"}],
               LAB: []},
        "kv": {SHOP: [{"id": "kv-sessions", "title": "sessions"}], LAB: []},
        "r2": {SHOP: {"buckets": [{"name": "images", "location": "weur",
                                   "creation_date": "2025-04-04T00:00:00Z", "storage_class": "Standard"}]}},
        "tunnels": {SHOP: [tunnel("t-home", "home", "healthy", &["ams", "fra", "ams"]),
                           tunnel("t-office", "office", "down", &[])],
                    LAB: []},
        "tail": {"api": [event("info", "order made"), event("error", "payment failed")]}
    })
}

// ---- The pretend GraphQL ----

/// What the pretend GraphQL was asked.
#[derive(Default)]
struct Asked {
    queries: Mutex<Vec<Value>>,
    /// Zones given as many groups as the query's limit, as Cloudflare gives a busy zone.
    full: Mutex<Vec<String>>,
}

fn read_request(stream: &mut std::net::TcpStream) -> Option<(String, String)> {
    let mut reader = BufReader::new(stream.try_clone().ok()?);
    let mut first = String::new();
    reader.read_line(&mut first).ok()?;
    let mut length = 0;
    let mut authorization = String::new();
    loop {
        let mut line = String::new();
        reader.read_line(&mut line).ok()?;
        let line = line.trim_end();
        if line.is_empty() {
            break;
        }
        let (name, value) = line.split_once(':')?;
        match name.to_ascii_lowercase().as_str() {
            "content-length" => length = value.trim().parse().ok()?,
            "authorization" => value.trim().clone_into(&mut authorization),
            _ => {}
        }
    }
    let mut body = vec![0; length];
    reader.read_exact(&mut body).ok()?;
    Some((authorization, String::from_utf8(body).ok()?))
}

/// GraphQL's answer: the shop's zone 1000 requests in the last hour (700 from the cache, 20
/// 5xx), the lab's 50; the shop's Workers api (500, 5 errors) and cron (10).
fn graphql_answer(authorization: &str, body: &Value, full: &[String]) -> Value {
    if authorization != format!("Bearer {TOKEN}") {
        return json!({"data": null, "errors": [{"message": "Authentication error",
                                                  "extensions": {"code": "authz"}}]});
    }
    let query = body["query"].as_str().unwrap_or_default();
    let hour = iso(now() - now().rem_euclid(HOUR) - HOUR);
    let group = |cache: &str, status: u64, count: u64| {
        json!({"count": count, "dimensions": {"datetimeHour": hour, "cacheStatus": cache,
               "edgeResponseStatus": status}})
    };
    if query.contains("httpRequestsAdaptiveGroups") {
        let zones: Vec<Value> = body["variables"]["zones"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|zone| {
                let groups = match zone.as_str()? {
                    one if full.iter().any(|full| full == one) => {
                        let most: usize = query
                            .split("limit: ")
                            .nth(1)
                            .and_then(|rest| rest.split(|c: char| !c.is_ascii_digit()).next())
                            .and_then(|digits| digits.parse().ok())
                            .expect("a limit");
                        Value::Array(vec![group("miss", 200, 1); most])
                    }
                    SHOP_ZONE => json!([
                        group("hit", 200, 700),
                        group("miss", 200, 280),
                        group("dynamic", 502, 20)
                    ]),
                    LAB_ZONE => json!([group("miss", 200, 50)]),
                    _ => return None,
                };
                Some(json!({"zoneTag": zone, "httpRequestsAdaptiveGroups": groups}))
            })
            .collect();
        return json!({"data": {"viewer": {"zones": zones}}, "errors": null});
    }
    if query.contains("workersInvocationsAdaptive") {
        let groups = if body["variables"]["account"] == SHOP {
            json!([{"sum": {"requests": 500, "errors": 5}, "quantiles": {"cpuTimeP50": 1200.0},
                    "dimensions": {"scriptName": "api"}},
                   {"sum": {"requests": 10, "errors": 0}, "quantiles": {"cpuTimeP50": 300.0},
                    "dimensions": {"scriptName": "cron"}}])
        } else {
            json!([])
        };
        return json!({"data": {"viewer": {"accounts": [{"workersInvocationsAdaptive": groups}]}},
                      "errors": null});
    }
    json!({"data": {"viewer": {"__typename": "viewer"}}, "errors": null})
}

fn graphql(asked: Arc<Asked>) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").expect("a port");
    let base = format!("http://{}", listener.local_addr().expect("its address"));
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let asked = Arc::clone(&asked);
            std::thread::spawn(move || {
                let mut stream = stream;
                let Some((authorization, body)) = read_request(&mut stream) else {
                    return;
                };
                let body: Value = serde_json::from_str(&body).unwrap_or(Value::Null);
                asked.queries.lock().expect("asked").push(body.clone());
                let full = asked.full.lock().expect("full").clone();
                let answer = graphql_answer(&authorization, &body, &full).to_string();
                let _ = write!(
                    stream,
                    "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{answer}",
                    answer.len()
                );
            });
        }
    });
    base
}

// ---- The plugin ----

struct Fixture {
    folder: tempfile::TempDir,
    asked: Arc<Asked>,
    api: String,
}

impl Fixture {
    fn new(world: &Value) -> Self {
        let folder = tempfile::tempdir().expect("a folder");
        std::fs::create_dir_all(folder.path().join("cf")).expect("its folder");
        let asked = Arc::new(Asked::default());
        let fixture = Self {
            folder,
            api: graphql(Arc::clone(&asked)),
            asked,
        };
        fixture.set_world(world);
        let open = fixture.keeper().open().expect("open");
        open.set(OWNER, "analytics", TOKEN).expect("kept");
        open.set(OWNER, "wrong", "cfut_made-up-wrong-token-0123456789")
            .expect("kept");
        fixture
    }

    fn dir(&self) -> PathBuf {
        self.folder.path().join("cf")
    }

    fn data(&self) -> PathBuf {
        self.folder.path().join("data")
    }

    fn keeper(&self) -> Keeper {
        Keeper::given(
            self.folder.path().join(FILE),
            Key::from_text("a long enough key for the tests").expect("a key"),
        )
    }

    /// Written beside, then moved over: the fake's calls running meanwhile read the old world or
    /// the new one, never half of one.
    fn set_world(&self, world: &Value) {
        let beside = self.dir().join("world.next.json");
        std::fs::write(&beside, serde_json::to_string_pretty(world).expect("JSON"))
            .expect("written");
        std::fs::rename(&beside, self.dir().join("world.json")).expect("moved");
    }

    /// Each call the plugin made: its arguments joined by spaces, its account, its telemetry.
    fn calls(&self) -> Vec<Value> {
        std::fs::read_to_string(self.dir().join("calls.jsonl"))
            .unwrap_or_default()
            .lines()
            .filter_map(|line| serde_json::from_str::<Value>(line).ok())
            .collect()
    }

    fn call_lines(&self) -> Vec<String> {
        self.calls()
            .iter()
            .map(|call| {
                let args: Vec<&str> = call["args"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .collect();
                format!(
                    "{} @{}",
                    args.join(" "),
                    call["account"].as_str().unwrap_or_default()
                )
            })
            .collect()
    }

    fn start(&self, started_for: StartedFor, more: Value) -> (Client, Host) {
        self.start_in(started_for, more, "en")
    }

    fn start_in(&self, started_for: StartedFor, more: Value, locale: &str) -> (Client, Host) {
        self.start_with(started_for, more, locale, None)
    }

    fn start_with(
        &self,
        started_for: StartedFor,
        more: Value,
        locale: &str,
        proxy: Option<&str>,
    ) -> (Client, Host) {
        let mut settings = json!({"cf": [fake_cf().to_string_lossy(), "--fake-dir",
                                         self.dir().to_string_lossy()]});
        if let (Some(settings), Value::Object(more)) = (settings.as_object_mut(), more) {
            settings.extend(more);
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
            data_dir: self.data(),
            settings,
            proxy: proxy.map(str::to_owned),
            locale: locale.into(),
            started_for,
        };
        let host = Host::new("cloudflare", Some(self.keeper()));
        let command = [plugin(), "--pretend-api".to_owned(), self.api.clone()];
        let (client, left_out) = Client::start(&command, &params, host.clone()).expect("started");
        assert!(
            left_out.is_empty(),
            "UnifyTerm leaves nothing out: {left_out:?}"
        );
        (client, host)
    }
}

fn list(
    client: &mut Client,
    view: &str,
    filter: Option<&str>,
) -> (Vec<Row>, BTreeMap<String, u64>) {
    let list = client
        .call::<ListRows>(&ItemsListParams {
            view: view.into(),
            filter: filter.map(str::to_owned),
            query: None,
            cursor: None,
        })
        .expect("rows");
    (list.rows, list.counts)
}

fn ids(rows: &[Row]) -> Vec<String> {
    rows.iter().map(|row| row.id.clone()).collect()
}

fn row<'a>(rows: &'a [Row], id: &str) -> &'a Row {
    rows.iter()
        .find(|row| row.id == id)
        .unwrap_or_else(|| panic!("no row {id:?} in {rows:?}"))
}

fn cell(row: &Row, column: &str) -> Value {
    row.cells.get(column).cloned().unwrap_or(Value::Null)
}

/// A cell's words (a tag's text).
fn word(row: &Row, column: &str) -> String {
    let value = cell(row, column);
    value
        .get("text")
        .and_then(Value::as_str)
        .or_else(|| value.as_str())
        .unwrap_or_default()
        .to_owned()
}

fn tone(row: &Row) -> Option<String> {
    serde_json::to_value(row).expect("JSON")["tone"]
        .as_str()
        .map(str::to_owned)
}

/// Waits until `done` holds of the view's rows.
fn rows_when(client: &mut Client, view: &str, done: impl Fn(&[Row]) -> bool) -> Vec<Row> {
    let until = Instant::now() + WAIT;
    loop {
        if let Ok(list) = client.call::<ListRows>(&ItemsListParams {
            view: view.into(),
            filter: None,
            query: None,
            cursor: None,
        }) && done(&list.rows)
        {
            return list.rows;
        }
        assert!(
            Instant::now() < until,
            "not read in time: {:?}",
            client.said()
        );
        std::thread::sleep(Duration::from_millis(100));
    }
}

fn act(
    client: &mut Client,
    view: &str,
    action: &str,
    item: Option<&str>,
) -> anyhow::Result<ActionDone> {
    client.call::<RunAction>(&ActionRunParams {
        action: action.into(),
        view: view.into(),
        item: item.map(str::to_owned),
        message: None,
        compose: None,
        form: None,
        items: None,
    })
}

fn details(client: &mut Client, view: &str, id: &str) -> RowDetails {
    client
        .call::<GetRow>(&RowGetParams {
            view: view.into(),
            id: id.to_owned(),
        })
        .expect("details")
}

fn field(details: &RowDetails, label: &str) -> Option<String> {
    details
        .fields
        .iter()
        .find(|field| field.label == label)
        .map(|field| field.value.clone())
}

fn stats(client: &mut Client, view: &str) -> BTreeMap<String, Value> {
    let got = client
        .call::<GetStats>(&StatsGetParams {
            view: view.into(),
            filter: None,
            item: None,
        })
        .expect("numbers");
    serde_json::to_value(&got.stats)
        .expect("JSON")
        .as_array()
        .expect("a list")
        .iter()
        .map(|stat| {
            (
                stat["label"].as_str().unwrap_or_default().to_owned(),
                stat["value"].clone(),
            )
        })
        .collect()
}

fn add_token(client: &mut Client, secret: &str) -> anyhow::Result<String> {
    let added = client.call::<AddSource>(
        &serde_json::from_value(
            json!({"view": "token", "fields": {"name": "mine", "token": {"secret": secret}}}),
        )
        .expect("params"),
    )?;
    Ok(serde_json::to_value(&added).expect("JSON")["note"]
        .as_str()
        .unwrap_or_default()
        .to_owned())
}

/// Started for a window, everything read.
fn started(fixture: &Fixture, more: Value) -> (Client, Host) {
    let (mut client, host) = fixture.start(StartedFor::Window, more);
    rows_when(&mut client, "tunnels", |rows| {
        rows.iter().any(|row| row.id.starts_with('t'))
    });
    (client, host)
}

fn zone_row(account: &str, zone: &str) -> String {
    id(&["z", account, zone])
}

// ---- The tests ----

#[test]
fn the_manifest_s_keys_are_free_and_its_views_are_as_designed() {
    let fixture = Fixture::new(&world());
    for locale in ["en", "zh-CN"] {
        let (client, _) = fixture.start_in(StartedFor::Window, json!({}), locale);
        assert_eq!(
            ut_testkit::taken_in(&client.manifest),
            Vec::<String>::new(),
            "no key taken first"
        );
        let manifest = serde_json::to_value(&client.manifest).expect("JSON");
        let views: Vec<&str> = manifest["views"]
            .as_array()
            .expect("views")
            .iter()
            .filter_map(|view| view["id"].as_str())
            .collect();
        assert_eq!(
            views,
            [
                "zones", "dns", "workers", "storage", "tunnels", "logs", "accounts", "token"
            ]
        );
        for view in &manifest["views"].as_array().expect("views")[..5] {
            assert_eq!(view["agents"], "read", "{}", view["id"]);
        }
        assert_eq!(manifest["tools"], json!([]));
        if locale == "zh-CN" {
            assert_eq!(manifest["views"][0]["title"], "域名");
        }
        client.shutdown();
    }
}

#[test]
fn zones_show_under_their_accounts_and_their_numbers_ask_for_a_token() {
    let fixture = Fixture::new(&world());
    let (mut client, _) = started(&fixture, json!({}));
    let (rows, counts) = list(&mut client, "zones", None);
    assert_eq!(
        ids(&rows),
        [
            id(&["a", LAB]),
            zone_row(LAB, LAB_ZONE),
            id(&["a", SHOP]),
            zone_row(SHOP, SHOP_ZONE),
            zone_row(SHOP, BLOG_ZONE)
        ]
    );
    assert_eq!(word(row(&rows, &id(&["a", SHOP])), "name"), "Made-up Shop");
    let shop = row(&rows, &zone_row(SHOP, SHOP_ZONE));
    assert_eq!(shop.parent.as_deref(), Some(id(&["a", SHOP]).as_str()));
    assert_eq!(word(shop, "status"), "active");
    assert_eq!(word(shop, "plan"), "Free Website");
    assert_eq!(cell(shop, "records"), 4);
    assert_eq!(cell(shop, "requests"), Value::Null, "no token, no numbers");
    let blog = row(&rows, &zone_row(SHOP, BLOG_ZONE));
    assert_eq!(word(blog, "status"), "pending");
    assert_eq!(tone(blog).as_deref(), Some("faint"));
    assert_eq!(counts.get("All"), Some(&3));
    assert_eq!(counts.get("Not active"), Some(&1));
    assert_eq!(counts.get("Errors"), Some(&0));
    let (pending, _) = list(&mut client, "zones", Some("Not active"));
    assert_eq!(ids(&pending), [id(&["a", SHOP]), zone_row(SHOP, BLOG_ZONE)]);
    let numbers = stats(&mut client, "zones");
    assert_eq!(numbers["Zones"], 3);
    assert_eq!(
        numbers["Requests 24 h"],
        "add an analytics token (view Token)"
    );
    let shop = details(&mut client, "zones", &zone_row(SHOP, SHOP_ZONE));
    assert_eq!(
        field(&shop, "Name servers").as_deref(),
        Some("ada.ns.cloudflare.com, bob.ns.cloudflare.com")
    );
    assert_eq!(field(&shop, "Plan").as_deref(), Some("Free Website"));
    assert!(
        shop.text.contains("The numbers need an analytics token"),
        "{}",
        shop.text
    );
    // `d` opens the zone's records.
    let done = act(
        &mut client,
        "zones",
        "dns",
        Some(&zone_row(SHOP, SHOP_ZONE)),
    )
    .expect("opened");
    assert_eq!(
        done.open.map(|open| (open.view, open.item)),
        Some(("dns".into(), zone_row(SHOP, SHOP_ZONE)))
    );
    let account = details(&mut client, "accounts", SHOP);
    assert_eq!(field(&account, "Zones").as_deref(), Some("2"));
    assert_eq!(
        field(&account, "Signed in as").as_deref(),
        Some("made-up-person@example.com")
    );
    client.shutdown();
}

#[test]
fn dns_records_are_under_their_zone_with_proxy_and_mail_filters() {
    let fixture = Fixture::new(&world());
    let (mut client, _) = started(&fixture, json!({}));
    let (rows, counts) = list(&mut client, "dns", None);
    let shop = zone_row(SHOP, SHOP_ZONE);
    let mx = row(&rows, &id(&["r", SHOP, SHOP_ZONE, "r2"]));
    assert_eq!(mx.parent.as_deref(), Some(shop.as_str()));
    assert_eq!(word(mx, "content"), "10 mail.shop.example");
    assert_eq!(word(mx, "ttl"), "300 s");
    assert_eq!(word(mx, "proxied"), "DNS only");
    let www = row(&rows, &id(&["r", SHOP, SHOP_ZONE, "r4"]));
    assert_eq!(word(www, "proxied"), "proxied");
    assert_eq!(word(www, "ttl"), "auto");
    assert_eq!(word(www, "comment"), "made-up comment");
    assert_eq!(counts.get("All"), Some(&5));
    assert_eq!(counts.get("Proxied"), Some(&2));
    assert_eq!(counts.get("DNS only"), Some(&3));
    assert_eq!(counts.get("Mail"), Some(&2));
    let (mail, _) = list(&mut client, "dns", Some("Mail"));
    assert_eq!(
        ids(&mail),
        [
            id(&["a", SHOP]),
            shop.clone(),
            id(&["r", SHOP, SHOP_ZONE, "r2"]),
            id(&["r", SHOP, SHOP_ZONE, "r3"])
        ]
    );
    let www = details(&mut client, "dns", &id(&["r", SHOP, SHOP_ZONE, "r4"]));
    assert_eq!(field(&www, "Tags").as_deref(), Some("team:web"));
    assert_eq!(field(&www, "Zone").as_deref(), Some("shop.example"));
    // A record the API does not say can be proxied (the MX, without "proxiable": true).
    let txt = details(&mut client, "dns", &id(&["r", SHOP, SHOP_ZONE, "r2"]));
    assert_eq!(
        field(&txt, "Proxy").as_deref(),
        Some("DNS only (cannot be proxied)")
    );
    let a = details(&mut client, "dns", &id(&["r", SHOP, SHOP_ZONE, "r1"]));
    assert_eq!(field(&a, "Proxy").as_deref(), Some("proxied"));
    client.shutdown();
}

#[test]
fn workers_pages_storage_and_tunnels_of_each_account() {
    let fixture = Fixture::new(&world());
    let (mut client, _) = started(&fixture, json!({}));
    let (rows, counts) = list(&mut client, "workers", None);
    let api = row(&rows, &id(&["w", SHOP, "api"]));
    assert_eq!(
        api.parent.as_deref(),
        Some(id(&["g", SHOP, "workers"]).as_str())
    );
    assert_eq!(word(api, "source"), "api.shop.example");
    assert_eq!(
        word(row(&rows, &id(&["w", SHOP, "cron"])), "source"),
        "workers.dev"
    );
    let docs = row(&rows, &id(&["p", SHOP, "docs"]));
    assert_eq!(word(docs, "state"), "failed");
    assert_eq!(tone(docs).as_deref(), Some("red"));
    assert_eq!(
        word(row(&rows, &id(&["p", SHOP, "site"])), "state"),
        "deployed"
    );
    assert_eq!(counts.get("Failing"), Some(&1));
    let docs = details(&mut client, "workers", &id(&["p", SHOP, "docs"]));
    assert_eq!(
        field(&docs, "Repository").as_deref(),
        Some("github:made-up/docs")
    );
    assert!(docs.text.contains("made-up change"), "{}", docs.text);
    assert!(
        !format!("{docs:?}").contains("made-up-secret-value"),
        "no environment shown"
    );
    let cron = details(&mut client, "workers", &id(&["w", SHOP, "cron"]));
    assert_eq!(field(&cron, "Workers Logs").as_deref(), Some("off"));
    assert!(cron.text.contains("Workers Logs is off"), "{}", cron.text);

    let (rows, counts) = list(&mut client, "storage", None);
    let orders = row(&rows, &id(&["d", SHOP, "d1-orders"]));
    assert_eq!(
        orders.parent.as_deref(),
        Some(id(&["g", SHOP, "d"]).as_str())
    );
    assert_eq!(cell(orders, "size"), 1_048_576);
    assert_eq!(cell(orders, "tables"), 4);
    assert_eq!(
        word(row(&rows, &id(&["b", SHOP, "images"])), "location"),
        "weur"
    );
    assert_eq!(
        word(row(&rows, &id(&["k", SHOP, "kv-sessions"])), "name"),
        "sessions"
    );
    assert_eq!((counts.get("All"), counts.get("R2")), (Some(&3), Some(&1)));
    let (r2, _) = list(&mut client, "storage", Some("R2"));
    assert_eq!(
        ids(&r2),
        [
            id(&["a", SHOP]),
            id(&["g", SHOP, "b"]),
            id(&["b", SHOP, "images"])
        ]
    );

    let (rows, counts) = list(&mut client, "tunnels", None);
    let home = row(&rows, &id(&["t", SHOP, "t-home"]));
    assert_eq!(word(home, "status"), "healthy");
    assert_eq!(cell(home, "connections"), 3);
    assert_eq!(word(home, "places"), "ams, fra");
    let office = row(&rows, &id(&["t", SHOP, "t-office"]));
    assert_eq!(tone(office).as_deref(), Some("red"));
    assert_eq!(cell(office, "up_since"), Value::Null);
    assert_eq!(counts.get("Trouble"), Some(&1));
    let home = details(&mut client, "tunnels", &id(&["t", SHOP, "t-home"]));
    assert!(
        home.text.contains("not that the services behind it answer"),
        "{}",
        home.text
    );
    assert!(
        home.text.contains("ams · cloudflared 2026.11.0"),
        "{}",
        home.text
    );
    client.shutdown();
}

#[test]
fn signed_out_later_keeps_what_was_read_and_says_why() {
    let mut world = world();
    let fixture = Fixture::new(&world);
    let (mut client, _) = started(&fixture, json!({}));
    let zones = ids(&rows_when(&mut client, "zones", |rows| rows.len() == 5));
    let (tunnels, _) = list(&mut client, "tunnels", None);
    world["signed_out"] = json!(true);
    fixture.set_world(&world);
    act(&mut client, "zones", "refresh", None).expect("read again");
    rows_when(&mut client, "accounts", |rows| {
        rows.iter().any(|row| row.id == "-")
    });
    let (accounts, _) = list(&mut client, "accounts", None);
    assert_eq!(
        word(row(&accounts, "-"), "account"),
        "cf is signed out: press l in Accounts to sign in"
    );
    // Every other view: what was read, under a first row saying why, for people and agents.
    let (now, _) = list(&mut client, "zones", None);
    assert_eq!(ids(&now[1..]), zones, "kept");
    assert_eq!(now[0].id, "!");
    assert_eq!(tone(&now[0]).as_deref(), Some("red"));
    assert_eq!(
        word(&now[0], "name"),
        "cf is signed out: press l in Accounts to sign in"
    );
    let (now, _) = list(&mut client, "tunnels", None);
    assert_eq!(ids(&now[1..]), ids(&tunnels));
    let why = details(&mut client, "tunnels", "!");
    assert!(why.text.contains("cf auth login"), "{}", why.text);
    client.shutdown();
    // Agents, started signed out with nothing read: the views say why, as before.
    let (mut agents, _) = fixture.start(StartedFor::Tools, json!({}));
    let refused = agents
        .call::<ListRows>(&ItemsListParams {
            view: "zones".into(),
            filter: None,
            query: None,
            cursor: None,
        })
        .map(|_| ())
        .expect_err("nothing read");
    assert!(format!("{refused:#}").contains("signed out"), "{refused:#}");
    agents.shutdown();
}

#[test]
fn a_token_replaced_no_longer_says_why_the_one_before_failed() {
    let fixture = Fixture::new(&world());
    // Kept from before: a token Cloudflare refuses.
    std::fs::create_dir_all(fixture.data()).expect("a folder");
    std::fs::write(
        fixture.data().join("token.json"),
        r#"{"name": "mine", "secret": "wrong"}"#,
    )
    .expect("written");
    let (mut client, _) = started(&fixture, json!({}));
    let listed = |client: &mut Client| {
        let listed = client
            .call::<ListSources>(&serde_json::from_value(json!({"view": "token"})).expect("params"))
            .expect("listed");
        serde_json::to_value(&listed).expect("JSON").to_string()
    };
    let until = Instant::now() + WAIT;
    while !listed(&mut client).contains("Authentication error") {
        assert!(Instant::now() < until, "{}", listed(&mut client));
        client.notices(Duration::from_millis(100));
    }
    // Replaced by one that works, while the reads are slow: the next read ends seconds later.
    std::fs::write(fixture.dir().join("slow"), "300").expect("written");
    client
        .call::<UpdateSource>(
            &serde_json::from_value(json!({
                "view": "token", "id": "mine", "fields": {"token": {"secret": "analytics"}}
            }))
            .expect("params"),
        )
        .expect("replaced");
    let now = listed(&mut client);
    assert!(!now.contains("Authentication error"), "{now}");
    std::fs::remove_file(fixture.dir().join("slow")).expect("removed");
    client.shutdown();
}

#[test]
fn a_token_removed_while_a_read_runs_brings_no_numbers_back() {
    let fixture = Fixture::new(&world());
    let (mut client, _) = started(&fixture, json!({}));
    add_token(&mut client, "analytics").expect("added");
    rows_when(&mut client, "zones", |rows| {
        rows.iter()
            .any(|row| row.id == zone_row(SHOP, SHOP_ZONE) && !cell(row, "requests").is_null())
    });
    // A read that took the token (after the zones), still running when it is removed.
    std::fs::write(fixture.dir().join("slow"), "300").expect("written");
    let records = |fixture: &Fixture| {
        fixture
            .call_lines()
            .iter()
            .filter(|call| call.starts_with("dns records list"))
            .count()
    };
    let before = records(&fixture);
    act(&mut client, "zones", "refresh", None).expect("read again");
    let until = Instant::now() + WAIT;
    // The client answers the plugin's asking for the token's secret while it reads.
    while records(&fixture) == before && Instant::now() < until {
        client.notices(Duration::from_millis(20));
    }
    assert!(records(&fixture) > before, "the read reached the records");
    client
        .call::<RemoveSource>(
            &serde_json::from_value(json!({"view": "token", "id": "mine"})).expect("params"),
        )
        .expect("removed");
    std::fs::remove_file(fixture.dir().join("slow")).expect("removed");
    // A read begun after the removal (its first call: who is signed in), which has no token; the
    // next by itself is 300 s away. Then the numbers stay empty, whenever the first read ends.
    let whoami = |fixture: &Fixture| {
        fixture
            .call_lines()
            .iter()
            .filter(|call| call.starts_with("auth whoami"))
            .count()
    };
    let asked = whoami(&fixture);
    while whoami(&fixture) == asked && Instant::now() < until {
        client.notices(Duration::from_millis(50));
    }
    assert!(
        whoami(&fixture) > asked,
        "no read after the token was removed"
    );
    rows_when(&mut client, "zones", |rows| {
        rows.iter()
            .any(|row| row.id == zone_row(SHOP, SHOP_ZONE) && cell(row, "requests").is_null())
    });
    client.shutdown();
}
#[test]
fn unreadable_kept_files_are_set_aside_and_an_unwritable_one_changes_nothing() {
    let fixture = Fixture::new(&world());
    std::fs::create_dir_all(fixture.data()).expect("made");
    for file in ["hidden.json", "token.json"] {
        std::fs::write(fixture.data().join(file), "{not JSON").expect("written");
    }
    let (mut client, _) = started(&fixture, json!({}));
    let (zones, _) = list(&mut client, "zones", None);
    let zone_rows = zones.iter().filter(|row| row.id.starts_with('z')).count();
    assert_eq!(zone_rows, 3, "every account shown: {:?}", ids(&zones));
    let listed = client
        .call::<ListSources>(&serde_json::from_value(json!({"view": "token"})).expect("params"))
        .expect("listed");
    assert!(
        serde_json::to_value(&listed).expect("JSON")["entries"]
            .as_array()
            .is_none_or(Vec::is_empty),
        "no token"
    );
    let names: Vec<String> = std::fs::read_dir(fixture.data())
        .expect("read")
        .filter_map(|entry| entry.ok()?.file_name().into_string().ok())
        .collect();
    for file in ["hidden.json", "token.json"] {
        assert!(
            names
                .iter()
                .any(|name| name.starts_with(&format!("{file}.unreadable-"))),
            "{file} set aside: {names:?}"
        );
    }
    // A place that cannot be written (a folder where the file goes): hiding is refused, and the
    // account stays shown.
    std::fs::create_dir_all(fixture.data().join("hidden.json")).expect("made");
    act(&mut client, "accounts", "show", Some(LAB)).expect_err("not kept");
    let (accounts, counts) = list(&mut client, "accounts", None);
    assert_ne!(word(row(&accounts, LAB), "shown"), "hidden (w shows it)");
    assert_eq!(counts.get("Hidden"), Some(&0));
    client.shutdown();
}
/// Whether `value` is what UnifyTerm takes for a cell (or a number) of `kind`.
fn of_kind(kind: &str, value: &Value) -> bool {
    let words = |value: &Value| value.is_string();
    match kind {
        "text" => words(value),
        "number" => value.as_f64().is_some_and(f64::is_finite),
        "share" => value
            .as_f64()
            .is_some_and(|share| (0.0..=1.0).contains(&share)),
        "bytes" => value.as_f64().is_some_and(|bytes| bytes >= 0.0),
        // Milliseconds since 1970, of this century.
        "time" => value
            .as_i64()
            .is_some_and(|millis| (946_684_800_000..4_102_444_800_000).contains(&millis)),
        "tag" => {
            words(value)
                || (value.get("text").is_some_and(Value::is_string)
                    && value.get("color").is_none_or(|color| {
                        ["red", "green", "yellow", "blue", "magenta", "cyan"]
                            .contains(&color.as_str().unwrap_or_default())
                    }))
        }
        _ => false,
    }
}

#[test]
fn every_cell_and_number_is_of_its_column_s_kind() {
    let fixture = Fixture::new(&world());
    let (mut client, _) = started(&fixture, json!({}));
    add_token(&mut client, "analytics").expect("added");
    rows_when(&mut client, "workers", |rows| {
        rows.iter()
            .any(|row| row.id == id(&["w", SHOP, "api"]) && !cell(row, "requests").is_null())
    });
    rows_when(&mut client, "tunnels", |rows| {
        rows.iter().any(|row| row.id.starts_with('t'))
    });
    let manifest = serde_json::to_value(&client.manifest).expect("JSON");
    let mut checked = 0;
    for view in manifest["views"].as_array().expect("views") {
        if view["kind"] != "table" {
            continue;
        }
        let name = view["id"].as_str().expect("an id");
        let kinds: BTreeMap<&str, &str> = view["columns"]
            .as_array()
            .expect("columns")
            .iter()
            .filter_map(|column| Some((column["id"].as_str()?, column["kind"].as_str()?)))
            .collect();
        let (rows, _) = list(&mut client, name, None);
        assert!(!rows.is_empty(), "{name}: rows");
        for row in &rows {
            for (column, value) in &row.cells {
                let kind = kinds
                    .get(column.as_str())
                    .unwrap_or_else(|| panic!("{name}: no column {column:?}"));
                assert!(
                    of_kind(kind, value),
                    "{name} {:?}: {column} is no {kind}: {value}",
                    row.id
                );
                checked += 1;
            }
            assert!(
                tone(row).is_none_or(|tone| {
                    ["faint", "red", "green", "yellow", "blue", "magenta", "cyan"]
                        .contains(&tone.as_str())
                }),
                "{name} {:?}: tone {:?}",
                row.id,
                tone(row)
            );
        }
        if view["components"]
            .as_array()
            .is_some_and(|parts| parts.iter().any(|part| part["type"] == "stats"))
        {
            let got = client
                .call::<GetStats>(&StatsGetParams {
                    view: name.into(),
                    item: None,
                    filter: None,
                })
                .expect("numbers");
            for stat in serde_json::to_value(&got).expect("JSON")["stats"]
                .as_array()
                .expect("stats")
            {
                let kind = stat["kind"].as_str().unwrap_or("text");
                assert!(
                    stat["value"].is_null() || of_kind(kind, &stat["value"]),
                    "{name}: {stat}"
                );
                checked += 1;
            }
        }
    }
    assert!(checked > 100, "{checked} checked");
    client.shutdown();
}
#[test]
fn a_zone_given_graphql_s_most_groups_says_it_is_counted_short() {
    let fixture = Fixture::new(&world());
    fixture
        .asked
        .full
        .lock()
        .expect("full")
        .push(LAB_ZONE.to_owned());
    let (mut client, _) = started(&fixture, json!({}));
    add_token(&mut client, "analytics").expect("added");
    let rows = rows_when(&mut client, "zones", |rows| {
        rows.iter()
            .any(|row| row.id == zone_row(LAB, LAB_ZONE) && !cell(row, "requests").is_null())
    });
    assert_eq!(
        cell(row(&rows, &zone_row(LAB, LAB_ZONE)), "requests"),
        10000.0
    );
    let lab = details(&mut client, "zones", &zone_row(LAB, LAB_ZONE));
    assert!(
        lab.text
            .contains("Counted short: Cloudflare gave its most, 10000 groups"),
        "{}",
        lab.text
    );
    let shop = details(&mut client, "zones", &zone_row(SHOP, SHOP_ZONE));
    assert!(!shop.text.contains("Counted short"), "{}", shop.text);
    client.shutdown();
}
#[allow(clippy::too_many_lines)] // The token from refused to removed, its numbers between.
#[test]
fn the_token_is_tried_kept_by_its_secret_s_name_and_brings_the_numbers() {
    let fixture = Fixture::new(&world());
    let (mut client, _) = started(&fixture, json!({}));
    let refused = add_token(&mut client, "wrong")
        .expect_err("refused")
        .to_string();
    assert!(
        refused.contains("The token does not work: Authentication error"),
        "{refused}"
    );
    assert!(!refused.contains("made-up-wrong-token"), "{refused}");
    let note = add_token(&mut client, "analytics").expect("added");
    assert!(note.contains("The token works"), "{note}");
    let kept = std::fs::read_to_string(fixture.data().join("token.json")).expect("kept");
    assert!(
        kept.contains("analytics") && !kept.contains(TOKEN),
        "{kept}"
    );
    let rows = rows_when(&mut client, "zones", |rows| {
        rows.iter()
            .any(|row| row.id == zone_row(SHOP, SHOP_ZONE) && !cell(row, "requests").is_null())
    });
    let shop = row(&rows, &zone_row(SHOP, SHOP_ZONE));
    assert_eq!(cell(shop, "requests"), 1000.0);
    assert_eq!(cell(shop, "cached"), 0.7);
    assert_eq!(cell(shop, "errors"), 0.02);
    assert_eq!(tone(shop).as_deref(), Some("red"), "5xx over 1 %");
    assert_eq!(cell(row(&rows, &zone_row(LAB, LAB_ZONE)), "cached"), 0.0);
    let (_, counts) = list(&mut client, "zones", None);
    assert_eq!(counts.get("Errors"), Some(&1));
    let numbers = stats(&mut client, "zones");
    assert_eq!(numbers["Requests 24 h"], 1050.0);
    let series = client
        .call::<ListSeries>(&SeriesListParams {
            view: "zones".into(),
            item: Some(zone_row(SHOP, SHOP_ZONE)),
            filter: None,
            from: None,
            to: None,
        })
        .expect("a chart");
    let series = serde_json::to_value(&series).expect("JSON");
    let requests = &series["series"][0]["points"];
    assert_eq!(requests.as_array().map(Vec::len), Some(24));
    // The hour before the one GraphQL answered in, found by its value, not its place: an hour
    // may have begun between GraphQL's answer and the chart, moving it one place back.
    let points = requests.as_array().expect("points");
    let busy: Vec<usize> = (0..points.len())
        .filter(|at| points[*at][1] != 0.0)
        .collect();
    assert_eq!(busy.len(), 1, "one hour with requests: {requests}");
    let at = busy[0];
    assert_eq!(points[at][1], 1000.0, "{requests}");
    assert_eq!(series["series"][1]["points"][at][1], 700.0);
    let hour_start = point_time(now() - now().rem_euclid(HOUR));
    let when = points[at][0].as_f64().expect("a time");
    // Whole milliseconds, exact as f64.
    assert!(
        [
            hour_start - point_time(HOUR),
            hour_start - point_time(2 * HOUR)
        ]
        .contains(&when),
        "the hour before this one (or the one before, an hour having begun): {requests}"
    );
    // The chart's 6 h: only the hours since then. Counted against the day's own points, not the
    // clock: the world's hours were made when it was, and an hour may have begun since.
    let from = now() - 6 * HOUR;
    let six = client
        .call::<ListSeries>(&SeriesListParams {
            view: "zones".into(),
            item: Some(zone_row(SHOP, SHOP_ZONE)),
            filter: None,
            from: Some(from),
            to: None,
        })
        .expect("a chart");
    let six = serde_json::to_value(&six).expect("JSON");
    let since: Vec<&Value> = requests
        .as_array()
        .expect("points")
        .iter()
        .filter(|point| point[0].as_f64().is_some_and(|at| at >= point_time(from)))
        .collect();
    let hours = six["series"][0]["points"].as_array().map_or(0, Vec::len);
    assert_eq!(hours, since.len(), "{from}: {six}");
    assert!((5..=7).contains(&hours), "{hours} hours: {six}");
    // The Workers' numbers came with the same read.
    let (rows, counts) = list(&mut client, "workers", None);
    let api = row(&rows, &id(&["w", SHOP, "api"]));
    assert_eq!(
        (cell(api, "requests"), cell(api, "errors")),
        (json!(500.0), json!(5.0))
    );
    assert_eq!(cell(api, "error_rate"), 0.01);
    assert_eq!(word(api, "cpu"), "1.2 ms");
    assert_eq!(word(api, "state"), "failing");
    assert_eq!(counts.get("Failing"), Some(&2));
    // Each query asked the 24 hours to now, of the zones read.
    let queries = fixture.asked.queries.lock().expect("asked").clone();
    let zones = queries
        .iter()
        .find(|query| {
            query["variables"]["zones"]
                .as_array()
                .is_some_and(|zones| zones.len() == 3)
        })
        .expect("a zones query");
    assert_eq!(
        zones["variables"]["zones"],
        json!([SHOP_ZONE, BLOG_ZONE, LAB_ZONE])
    );
    let refused = add_token(&mut client, "analytics")
        .expect_err("one only")
        .to_string();
    assert!(refused.contains("There is a token already"), "{refused}");
    let listed = client
        .call::<ListSources>(&serde_json::from_value(json!({"view": "token"})).expect("params"))
        .expect("listed");
    let listed = serde_json::to_value(&listed).expect("JSON").to_string();
    assert!(
        listed.contains("numbers of 2 zones") && !listed.contains(TOKEN),
        "{listed}"
    );
    // Replaced: the new secret is tried first; a refused one leaves the token as it was.
    let update = |secret: &str| {
        serde_json::from_value::<unifyterm_plugin::types::SourceUpdateParams>(json!({
            "view": "token", "id": "mine", "fields": {"token": {"secret": secret}}
        }))
        .expect("params")
    };
    let refused = client
        .call::<UpdateSource>(&update("wrong"))
        .map(|_| ())
        .expect_err("refused")
        .to_string();
    assert!(refused.contains("The token does not work"), "{refused}");
    let kept = std::fs::read_to_string(fixture.data().join("token.json")).expect("kept");
    assert!(
        kept.contains("analytics") && !kept.contains("wrong"),
        "{kept}"
    );
    client
        .call::<UpdateSource>(&update("analytics"))
        .expect("replaced");
    client
        .call::<RemoveSource>(
            &serde_json::from_value(json!({"view": "token", "id": "mine"})).expect("params"),
        )
        .expect("removed");
    let (rows, _) = list(&mut client, "zones", None);
    assert_eq!(
        cell(row(&rows, &zone_row(SHOP, SHOP_ZONE)), "requests"),
        Value::Null
    );
    client.shutdown();
}

#[test]
fn signed_out_says_how_to_sign_in_and_l_signs_in_in_a_tab() {
    let mut world = world();
    world["signed_out"] = json!(true);
    let fixture = Fixture::new(&world);
    let (mut client, _) = fixture.start(StartedFor::Window, json!({"profile": "work"}));
    let rows = rows_when(&mut client, "accounts", |rows| {
        rows.iter().any(|row| row.id == "-")
    });
    assert_eq!(
        word(&rows[0], "account"),
        "cf is signed out: press l in Accounts to sign in"
    );
    let error = client
        .call::<ListRows>(&ItemsListParams {
            view: "zones".into(),
            filter: None,
            query: None,
            cursor: None,
        })
        .map(|_| ())
        .expect_err("signed out");
    assert!(
        format!("{error:#}").contains("cf is signed out"),
        "{error:#}"
    );
    let hint = details(&mut client, "accounts", "-");
    assert!(
        hint.text.contains("cf auth login in a tab"),
        "{}",
        hint.text
    );
    let tab = act(&mut client, "accounts", "login", Some("-"))
        .expect("a tab")
        .tab
        .expect("a tab");
    assert!(
        tab.command
            .ends_with(&["auth".into(), "login".into(), "--profile=work".into()]),
        "{:?}",
        tab.command
    );
    // Every call names the profile.
    assert!(
        fixture
            .call_lines()
            .iter()
            .all(|call| call.contains("--profile=work")),
        "{:?}",
        fixture.call_lines()
    );
    // Signed in in the tab: the views fill without R (signed out, cf is asked every 10 s), after
    // the read the tab's opening woke has asked and found cf still signed out.
    let whoami = |fixture: &Fixture| {
        fixture
            .call_lines()
            .iter()
            .filter(|call| call.starts_with("auth whoami"))
            .count()
    };
    let asked = whoami(&fixture);
    let until = Instant::now() + WAIT;
    while whoami(&fixture) == asked && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(50));
    }
    std::thread::sleep(Duration::from_millis(1500));
    let mut signed_in = world;
    signed_in["signed_out"] = json!(false);
    fixture.set_world(&signed_in);
    let rows = rows_when(&mut client, "zones", |rows| rows.len() == 5);
    assert!(rows.iter().any(|row| row.id == zone_row(SHOP, SHOP_ZONE)));
    client.shutdown();
}

#[test]
fn a_token_cloudflare_no_longer_takes_is_signed_out() {
    let mut world = world();
    world["token_invalid"] = json!(true);
    let fixture = Fixture::new(&world);
    let (mut client, _) = fixture.start(StartedFor::Window, json!({}));
    let rows = rows_when(&mut client, "accounts", |rows| {
        rows.iter().any(|row| row.id == "-")
    });
    assert_eq!(
        word(&rows[0], "account"),
        "cf is signed out: press l in Accounts to sign in"
    );
    // Only asked who it is (again each 10 s): nothing listed.
    let calls = fixture.call_lines();
    assert!(
        !calls.is_empty() && calls.iter().all(|call| call == "auth whoami @"),
        "{calls:?}"
    );
    client.shutdown();
}

#[test]
fn a_hidden_account_is_left_out_everywhere_and_the_last_one_stays() {
    // An account's name is written by people: its notes say it on one line.
    let mut world = world();
    world["accounts"][1]["name"] = json!("Made-up\nLab");
    let fixture = Fixture::new(&world);
    let (mut client, _) = started(&fixture, json!({}));
    let done = act(&mut client, "accounts", "show", Some(LAB)).expect("hidden");
    assert_eq!(done.note.as_deref(), Some("Made-up Lab is hidden"));
    // One account shown: its zones are the top rows.
    let rows = rows_when(&mut client, "zones", |rows| rows.len() == 2);
    assert_eq!(
        ids(&rows),
        [zone_row(SHOP, SHOP_ZONE), zone_row(SHOP, BLOG_ZONE)]
    );
    let refused = act(&mut client, "accounts", "show", Some(SHOP)).expect_err("the last one");
    assert!(
        format!("{refused:#}").contains("the only account shown"),
        "{refused:#}"
    );
    let (accounts, counts) = list(&mut client, "accounts", None);
    assert_eq!(word(row(&accounts, LAB), "shown"), "hidden (w shows it)");
    assert_eq!(counts.get("Hidden"), Some(&1));
    // Read no more.
    let before = fixture.calls().len();
    act(&mut client, "zones", "refresh", None).expect("read again");
    let until = Instant::now() + WAIT;
    while fixture.calls().len() <= before + 3 && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(100));
    }
    std::thread::sleep(Duration::from_millis(500));
    let later: Vec<String> = fixture.call_lines().into_iter().skip(before).collect();
    assert!(
        !later.iter().any(|call| call.ends_with(&format!("@{LAB}"))),
        "{later:?}"
    );
    client.shutdown();
    // Agents see what the window shows.
    let (mut agents, _) = fixture.start(StartedFor::Tools, json!({}));
    let (rows, _) = list(&mut agents, "zones", None);
    assert_eq!(
        ids(&rows),
        [zone_row(SHOP, SHOP_ZONE), zone_row(SHOP, BLOG_ZONE)]
    );
    // Nor the details of a hidden account's zone.
    let gone = agents
        .call::<GetRow>(&RowGetParams {
            view: "zones".into(),
            id: zone_row(LAB, LAB_ZONE),
        })
        .map(|_| ())
        .expect_err("hidden");
    assert!(format!("{gone:#}").contains("no longer there"), "{gone:#}");
    agents.shutdown();
}

#[test]
fn every_account_read_hidden_shows_them_all() {
    // The shop hidden while the lab was shown; the lab gone from the login since.
    let mut world = world();
    world["accounts"] = json!([{"id": SHOP, "name": "Made-up Shop"}]);
    world["zones"] = json!([
        zone(SHOP_ZONE, "shop.example", SHOP, "active", "Free Website"),
        zone(BLOG_ZONE, "blog.example", SHOP, "pending", "Free Website")
    ]);
    let fixture = Fixture::new(&world);
    std::fs::create_dir_all(fixture.data()).expect("made");
    std::fs::write(
        fixture.data().join("hidden.json"),
        json!([SHOP]).to_string(),
    )
    .expect("written");
    let (mut client, _) = started(&fixture, json!({}));
    let (rows, _) = list(&mut client, "zones", None);
    assert_eq!(
        ids(&rows),
        [zone_row(SHOP, SHOP_ZONE), zone_row(SHOP, BLOG_ZONE)]
    );
    let (accounts, counts) = list(&mut client, "accounts", None);
    assert_ne!(word(row(&accounts, SHOP), "shown"), "hidden (w shows it)");
    assert_eq!(counts.get("Hidden"), Some(&0));
    client.shutdown();
}

#[test]
fn a_failing_list_keeps_what_was_read_and_says_why_without_a_token_in_its_words() {
    let fixture = Fixture::new(&world());
    let (mut client, _) = started(&fixture, json!({}));
    let mut world = world();
    world["failing"] = json!({
        "a1 workers list": "Authentication error: cfut_made-up-secret-token-0123 is not valid",
        "- zones list": "Rate limited"
    });
    fixture.set_world(&world);
    act(&mut client, "workers", "refresh", None).expect("read again");
    let rows = rows_when(&mut client, "workers", |rows| {
        rows.iter()
            .any(|row| row.id == id(&["g", SHOP, "workers"]) && !word(row, "state").is_empty())
    });
    let group = row(&rows, &id(&["g", SHOP, "workers"]));
    assert_eq!(
        word(group, "state"),
        "not read: Authentication error: cfut… is not valid (10000)"
    );
    assert!(
        rows.iter().any(|row| row.id == id(&["w", SHOP, "api"])),
        "kept: {rows:?}"
    );
    let (zones, _) = list(&mut client, "zones", None);
    assert_eq!(word(&zones[0], "status"), "not read: Rate limited (10000)");
    assert!(
        zones.iter().any(|row| row.id == zone_row(SHOP, SHOP_ZONE)),
        "kept: {zones:?}"
    );
    client.shutdown();
}

#[test]
fn lists_are_read_page_by_page_and_cut_at_their_bound() {
    let mut world = world();
    let many: Vec<Value> = (0..2001)
        .map(|n| {
            record(
                &format!("m{n}"),
                &format!("h{n}.shop.example"),
                "A",
                "192.0.2.1",
                false,
            )
        })
        .collect();
    world["records"][SHOP_ZONE] = json!(many);
    let projects: Vec<Value> = (0..12)
        .map(|n| project(&format!("site{n:02}"), "success"))
        .collect();
    world["pages"][SHOP] = json!(projects);
    let fixture = Fixture::new(&world);
    let (mut client, _) = started(&fixture, json!({}));
    let (rows, _) = list(&mut client, "dns", None);
    let shop = row(&rows, &zone_row(SHOP, SHOP_ZONE));
    assert_eq!(word(shop, "type"), "the first 2000 only");
    assert_eq!(
        rows.iter().filter(|row| row.id.starts_with('r')).count(),
        2001,
        "2000 and the lab's"
    );
    let (rows, _) = list(&mut client, "workers", None);
    assert_eq!(
        rows.iter().filter(|row| row.id.starts_with('p')).count(),
        12,
        "two pages of 10"
    );
    let calls = fixture.call_lines();
    assert!(
        calls
            .iter()
            .any(|call| call.starts_with("pages list --per-page 10 --page 2 ")),
        "{calls:?}"
    );
    assert!(calls.iter().any(|call| {
        call.starts_with("dns records list --zone=zone-shop --per-page 500 --page 4 ")
    }));
    assert!(
        !calls.iter().any(|call| call.contains("--page 5 ")),
        "no page past the bound"
    );
    client.shutdown();
}

#[test]
fn at_most_four_cf_at_once_each_call_in_its_account_without_telemetry() {
    let fixture = Fixture::new(&world());
    std::fs::write(fixture.dir().join("slow"), "150").expect("written");
    let (client, _) = started(&fixture, json!({}));
    let at_once: Vec<usize> = std::fs::read_to_string(fixture.dir().join("at-once.log"))
        .expect("logged")
        .lines()
        .filter_map(|line| line.parse().ok())
        .collect();
    let most = at_once.iter().max().copied().unwrap_or_default();
    assert!(
        (2..=4).contains(&most),
        "side by side, 4 at most: {at_once:?}"
    );
    for call in fixture.calls() {
        assert_eq!(call["telemetry"], "false", "{call}");
        assert_eq!(
            call["delegation"], "1",
            "the cf found, not a project's: {call}"
        );
    }
    let lines = fixture.call_lines();
    assert!(
        lines
            .iter()
            .any(|call| call.starts_with("workers list ") && call.ends_with(&format!("@{SHOP}"))),
        "{lines:?}"
    );
    assert!(
        lines
            .iter()
            .any(|call| call.starts_with("zones list ") && call.ends_with('@')),
        "{lines:?}"
    );
    client.shutdown();
}

#[test]
fn an_http_proxy_is_given_to_cf_and_a_socks_one_is_not() {
    let fixture = Fixture::new(&world());
    let (client, _) = fixture.start_with(
        StartedFor::Window,
        json!({}),
        "en",
        Some("http://127.0.0.1:9"),
    );
    rows_until_read(&fixture);
    client.shutdown();
    let calls = fixture.calls();
    assert!(
        calls
            .iter()
            .all(|call| call["proxy"] == "http://127.0.0.1:9"),
        "{calls:?}"
    );
    let fixture = Fixture::new(&world());
    let (client, _) = fixture.start_with(
        StartedFor::Window,
        json!({}),
        "en",
        Some("socks5://127.0.0.1:9"),
    );
    rows_until_read(&fixture);
    client.shutdown();
    let calls = fixture.calls();
    assert!(calls.iter().all(|call| call["proxy"] == ""), "{calls:?}");
    // A proxy the numbers cannot go through: its address is said without its user and password.
    let fixture = Fixture::new(&world());
    let (mut client, _) = fixture.start_with(
        StartedFor::Window,
        json!({}),
        "en",
        Some("ftp://made-up-user:made-up-secret@proxy.example:21"),
    );
    let refused = add_token(&mut client, "analytics")
        .expect_err("no way to Cloudflare")
        .to_string();
    assert!(
        refused.contains("the proxy ftp://proxy.example:21"),
        "{refused}"
    );
    assert!(!refused.contains("made-up-secret"), "{refused}");
    client.shutdown();
}

/// Waits until the fake was asked for the tunnels (the last list of a read's accounts).
fn rows_until_read(fixture: &Fixture) {
    let until = Instant::now() + WAIT;
    while !fixture
        .call_lines()
        .iter()
        .any(|call| call.starts_with("tunnels list"))
    {
        assert!(Instant::now() < until, "not read in time");
        std::thread::sleep(Duration::from_millis(100));
    }
}

#[allow(clippy::too_many_lines)] // One log, followed from its first line to its end.
#[test]
fn a_worker_s_logs_come_as_they_are_written_until_closed() {
    let fixture = Fixture::new(&world());
    let (mut client, _) = started(&fixture, json!({}));
    let api = id(&["w", SHOP, "api"]);
    let done = act(&mut client, "workers", "logs", Some(&api)).expect("opened");
    assert_eq!(
        done.open.map(|open| (open.view, open.item)),
        Some(("logs".into(), api.clone()))
    );
    let opened = client
        .call::<OpenLog>(&LogOpenParams {
            view: "logs".into(),
            item: Some(api.clone()),
            filter: None,
            since: None,
        })
        .expect("opened");
    assert_eq!(opened.title, "api");
    std::fs::write(
        fixture.dir().join("tail-more"),
        format!(
            "{}\n{}\n",
            event("warn", "slow made-up call"),
            json!({"timestamp": now(), "big": "x".repeat(5000)})
        ),
    )
    .expect("written");
    let mut lines = Vec::new();
    let until = Instant::now() + WAIT;
    while lines.len() < 5 && Instant::now() < until {
        for notice in client.notices(Duration::from_millis(200)) {
            if let Notice::LogLines(told) = notice {
                assert_eq!(told.stream, opened.stream);
                lines.extend(told.lines);
            }
        }
    }
    let texts: Vec<&str> = lines.iter().map(|line| line.text.as_str()).collect();
    assert!(
        texts.contains(&"Connected. Press Ctrl-C to stop."),
        "{texts:?}"
    );
    let events: Vec<&str> = texts
        .iter()
        .copied()
        .filter(|text| text.contains("made"))
        .collect();
    assert_eq!(
        events,
        [
            "order made · https://api.shop.example/orders 200",
            "slow made-up call · https://api.shop.example/orders 200"
        ]
    );
    let failed = lines
        .iter()
        .find(|line| line.text.starts_with("payment failed"))
        .expect("its error");
    assert!(
        format!("{:?}", failed.level).contains("Error"),
        "{failed:?}"
    );
    let big = lines
        .iter()
        .find(|line| line.text.contains("xxxx"))
        .expect("the event without a message");
    assert!(big.text.chars().count() <= 2001, "cut: {}", big.text.len());
    client
        .call::<CloseLog>(&LogCloseParams {
            stream: opened.stream,
        })
        .expect("closed");
    let refused = act(
        &mut client,
        "workers",
        "logs",
        Some(&id(&["p", SHOP, "site"])),
    )
    .expect_err("a project");
    assert!(format!("{refused:#}").contains("Put the cursor on a Worker"));
    // A Worker the tail does not know: the log ends, saying so in Cloudflare's words.
    let opened = client
        .call::<OpenLog>(&LogOpenParams {
            view: "logs".into(),
            item: Some(id(&["w", SHOP, "cron"])),
            filter: None,
            since: None,
        })
        .expect("opened");
    let until = Instant::now() + WAIT;
    let why = loop {
        let ended = client
            .notices(Duration::from_millis(200))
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
    assert_eq!(
        why,
        "The log ended: This Worker does not exist on your account. (cron) (10007)"
    );
    // The Worker is named to cf bound to its option: `--worker=api`, never a word cf reads alone.
    let tails: Vec<Value> = fixture
        .calls()
        .into_iter()
        .filter(|call| call["args"][0] == "observability")
        .collect();
    assert_eq!(
        tails[0]["args"],
        json!(["observability", "tail", "--worker=api"]),
        "{tails:?}"
    );
    // Only a Worker read, of an account shown: not one never read, nor one named like an option,
    // nor one of an account hidden; no cf is run for them.
    let open = |client: &mut Client, item: String| {
        client
            .call::<OpenLog>(&LogOpenParams {
                view: "logs".into(),
                item: Some(item),
                filter: None,
                since: None,
            })
            .map(|_| ())
            .expect_err("refused")
            .to_string()
    };
    for name in ["nobody", "--help"] {
        let refused = open(&mut client, id(&["w", SHOP, name]));
        assert!(
            refused.contains("It is no longer there"),
            "{name}: {refused}"
        );
    }
    act(&mut client, "accounts", "show", Some(SHOP)).expect("hidden");
    let refused = open(&mut client, api);
    assert!(refused.contains("It is no longer there"), "{refused}");
    let tails_after = fixture
        .calls()
        .into_iter()
        .filter(|call| call["args"][0] == "observability")
        .count();
    assert_eq!(tails_after, tails.len(), "no cf run for a refused one");
    client.shutdown();
}

/// Two Workers' logs followed at once (`ut plugin serve` opens one for each web page): each stream
/// has its own Worker's lines, and closing one leaves the other followed.
/// Started for the web page beside the window: it says so, shares the hidden accounts with
/// the window (the window's change made on what the web page hid), reads again on refresh,
/// follows a log from after `since`, and tells nothing but the log.
#[test]
#[allow(clippy::too_many_lines)]
fn a_run_for_the_web_page_shares_the_hidden_accounts_and_reads_when_asked() {
    use ut_testkit::web::{WebRun, methods};
    let fixture = Fixture::new(&world());
    let (mut window, _) = started(&fixture, json!({}));
    let settings = json!({"cf": [fake_cf().to_string_lossy(), "--fake-dir",
                                 fixture.dir().to_string_lossy()],
                          "refresh_seconds": 600});
    let command = [plugin(), "--pretend-api".to_owned(), fixture.api.clone()];
    let mut web = WebRun::start_command(&command, "web", &fixture.data(), &settings);
    assert_eq!(web.manifest["startedFor"], "web");
    let web_ids = |web: &mut WebRun, view: &str| -> Vec<String> {
        web.call("rows/list", &json!({"view": view}))
            .expect("listed")["rows"]
            .as_array()
            .expect("rows")
            .iter()
            .filter_map(|row| row["id"].as_str().map(str::to_owned))
            .collect()
    };
    assert!(
        web_ids(&mut web, "zones").contains(&zone_row(LAB, LAB_ZONE)),
        "read when asked"
    );

    // Hidden from the web page, shown again from the window: the window toggles the newest file.
    let done = web
        .call(
            "action/run",
            &json!({"action": "show", "view": "accounts", "item": LAB}),
        )
        .expect("hidden from the web page");
    assert_eq!(done["note"], "Made-up Lab is hidden");
    let shown = act(&mut window, "accounts", "show", Some(LAB)).expect("shown");
    assert_eq!(shown.note.as_deref(), Some("Made-up Lab is shown"));
    let hidden: Vec<String> = serde_json::from_str(
        &std::fs::read_to_string(fixture.data().join("hidden.json")).expect("kept"),
    )
    .expect("JSON");
    assert_eq!(hidden, Vec::<String>::new());

    // A token the window added: the web page reads again with it at once (its secret is not
    // given here, which the token's entry says).
    add_token(&mut window, "analytics").expect("added");
    web_ids(&mut web, "zones");
    let entries = web
        .call("sources/list", &json!({"view": "token"}))
        .expect("listed");
    assert!(
        entries
            .to_string()
            .contains("UnifyTerm did not give the token"),
        "read with the token: {entries}"
    );

    // A zone added meanwhile: kept within the refresh, read on refresh.
    let mut later = world();
    later["zones"].as_array_mut().expect("zones").push(zone(
        "zone-later",
        "later.example",
        LAB,
        "active",
        "Free Website",
    ));
    fixture.set_world(&later);
    assert!(
        !web_ids(&mut web, "zones").contains(&zone_row(LAB, "zone-later")),
        "kept within the refresh"
    );
    web.call("action/run", &json!({"action": "refresh", "view": "zones"}))
        .expect("refreshed");
    assert!(
        web_ids(&mut web, "zones").contains(&zone_row(LAB, "zone-later")),
        "read again on refresh"
    );

    // A log opened again after the lines shown: only those after it.
    let since = now() + 1;
    std::thread::sleep(Duration::from_millis(20));
    let opened = web
        .call(
            "log/open",
            &json!({"view": "logs", "item": id(&["w", SHOP, "api"]), "since": since}),
        )
        .expect("opened");
    let stream = opened["stream"].clone();
    std::fs::write(
        fixture.dir().join("tail-more"),
        format!("{}\n", event("info", "a made-up later line")),
    )
    .expect("written");
    let mut texts: Vec<String> = Vec::new();
    let until = Instant::now() + WAIT;
    while !texts.iter().any(|text| text.contains("later line")) {
        assert!(Instant::now() < until, "the later line not told: {texts:?}");
        for notice in web.notices(Duration::from_millis(200)) {
            assert_eq!(notice["method"], "log/lines", "only the log is told");
            if notice["params"]["stream"] == stream {
                for line in notice["params"]["lines"].as_array().expect("lines") {
                    texts.push(line["text"].as_str().unwrap_or_default().to_owned());
                }
            }
        }
    }
    assert!(
        !texts
            .iter()
            .any(|text| text.contains("order made") || text.contains("payment failed")),
        "nothing from before since: {texts:?}"
    );
    web.call("log/close", &json!({"stream": stream}))
        .expect("closed");
    assert_eq!(
        methods(&web.notices(Duration::from_secs(1))),
        Vec::<String>::new()
    );
    window.shutdown();
}

#[test]
fn two_logs_followed_at_once_keep_their_own_lines_and_close_apart() {
    let mut world = world();
    world["tail"]["cron"] = json!([event("info", "cron ran")]);
    let fixture = Fixture::new(&world);
    let (mut client, _) = started(&fixture, json!({}));
    let open = |client: &mut Client, name: &str| {
        client
            .call::<OpenLog>(&LogOpenParams {
                view: "logs".into(),
                item: Some(id(&["w", SHOP, name])),
                filter: None,
                since: None,
            })
            .expect("opened")
            .stream
    };
    let api = open(&mut client, "api");
    let cron = open(&mut client, "cron");
    assert_ne!(api, cron, "two streams");
    let mut told: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let take = |client: &mut Client, told: &mut BTreeMap<String, Vec<String>>| {
        for notice in client.notices(Duration::from_millis(200)) {
            if let Notice::LogLines(lines) = notice {
                told.entry(lines.stream)
                    .or_default()
                    .extend(lines.lines.into_iter().map(|line| line.text));
            }
        }
    };
    let has = |told: &BTreeMap<String, Vec<String>>, stream: &str, start: &str| {
        told.get(stream)
            .is_some_and(|texts| texts.iter().any(|text| text.starts_with(start)))
    };
    let until = Instant::now() + WAIT;
    while !(has(&told, &api, "payment failed") && has(&told, &cron, "cron ran")) {
        assert!(Instant::now() < until, "both read in time: {told:?}");
        take(&mut client, &mut told);
    }
    assert!(!has(&told, &api, "cron ran"), "{told:?}");
    assert!(!has(&told, &cron, "order made"), "{told:?}");

    // A line both tails print later comes to each stream once.
    std::fs::write(
        fixture.dir().join("tail-more"),
        format!("{}\n", event("info", "both later")),
    )
    .expect("written");
    let until = Instant::now() + WAIT;
    while !(has(&told, &api, "both later") && has(&told, &cron, "both later")) {
        assert!(Instant::now() < until, "both told in time: {told:?}");
        take(&mut client, &mut told);
    }

    // One closed: the other is still followed, the closed one told nothing more.
    client
        .call::<CloseLog>(&LogCloseParams {
            stream: api.clone(),
        })
        .expect("closed");
    take(&mut client, &mut told);
    let api_before = told.get(&api).map_or(0, Vec::len);
    std::fs::write(
        fixture.dir().join("tail-more"),
        format!(
            "{}\n{}\n",
            event("info", "both later"),
            event("info", "after close")
        ),
    )
    .expect("written");
    let until = Instant::now() + WAIT;
    while !has(&told, &cron, "after close") {
        assert!(Instant::now() < until, "the open one still told: {told:?}");
        take(&mut client, &mut told);
    }
    std::thread::sleep(Duration::from_millis(500));
    take(&mut client, &mut told);
    assert_eq!(
        told.get(&api).map_or(0, Vec::len),
        api_before,
        "the closed stream told nothing more: {told:?}"
    );
    client
        .call::<CloseLog>(&LogCloseParams { stream: cron })
        .expect("closed");
    client.shutdown();
}

#[test]
fn a_log_closed_says_nothing_more() {
    let mut world = world();
    world["tail_flood"] = json!("api");
    let fixture = Fixture::new(&world);
    let (mut client, _) = started(&fixture, json!({}));
    let opened = client
        .call::<OpenLog>(&LogOpenParams {
            view: "logs".into(),
            item: Some(id(&["w", SHOP, "api"])),
            filter: None,
            since: None,
        })
        .expect("opened");
    // Never quiet: its lines come 1,000 at a time, and only the end could say fewer.
    let mut chunks: Vec<usize> = Vec::new();
    let take = |client: &mut Client, chunks: &mut Vec<usize>, wait: Duration| {
        for notice in client.notices(wait) {
            if let Notice::LogLines(told) = notice {
                assert_eq!(told.stream, opened.stream);
                chunks.push(told.lines.len());
            }
        }
    };
    let until = Instant::now() + WAIT;
    while chunks.len() < 2 && Instant::now() < until {
        take(&mut client, &mut chunks, Duration::from_millis(100));
    }
    assert!(chunks.len() >= 2, "flooded: {chunks:?}");
    client
        .call::<CloseLog>(&LogCloseParams {
            stream: opened.stream.clone(),
        })
        .expect("closed");
    let until = Instant::now() + Duration::from_millis(800);
    while Instant::now() < until {
        take(&mut client, &mut chunks, Duration::from_millis(100));
    }
    // Only the end could tell fewer than 1,000 lines, as the last: a stall of the machine in the
    // flood (100 ms without a line) may tell fewer in between, which says nothing of the close.
    assert_eq!(
        chunks.last(),
        Some(&1000),
        "lines told after the close: {chunks:?}"
    );
    client.shutdown();
}

#[test]
fn a_tunnel_going_down_and_coming_back_is_told() {
    let fixture = Fixture::new(&world());
    let (mut client, _) = started(&fixture, json!({}));
    let mut world = world();
    world["tunnels"][SHOP] = json!([
        tunnel("t-home", "home", "down", &[]),
        tunnel("t-office", "office", "healthy", &["lhr"])
    ]);
    fixture.set_world(&world);
    act(&mut client, "tunnels", "refresh", None).expect("read again");
    let mut told = Vec::new();
    let mut badges = Vec::new();
    let until = Instant::now() + WAIT;
    while told.len() < 2 && Instant::now() < until {
        for notice in client.notices(Duration::from_millis(200)) {
            match notice {
                Notice::Notify(notify) => told.push(notify.title),
                Notice::Badge(badge) if badge.view == "tunnels" => badges.push(badge.count),
                _ => {}
            }
        }
    }
    told.sort();
    assert_eq!(
        told,
        ["Tunnel home is down", "Tunnel office is healthy again"]
    );
    assert_eq!(badges.last(), Some(&1));
    client.shutdown();
}

#[test]
fn t_opens_each_row_s_page_in_the_dashboard() {
    let fixture = Fixture::new(&world());
    let (mut client, host) = started(&fixture, json!({}));
    for (view, item) in [
        ("zones", zone_row(SHOP, SHOP_ZONE)),
        ("dns", id(&["r", SHOP, SHOP_ZONE, "r1"])),
        ("workers", id(&["w", SHOP, "api"])),
        ("storage", id(&["d", SHOP, "d1-orders"])),
        ("tunnels", id(&["t", SHOP, "t-home"])),
    ] {
        host.acted();
        act(&mut client, view, "dashboard", Some(&item)).expect("opened");
    }
    let opened: Vec<String> = host
        .opens()
        .into_iter()
        .filter_map(|open| match open {
            Open::Url(url) => Some(url),
            Open::Path(_) => None,
        })
        .collect();
    assert_eq!(
        opened,
        [
            "https://dash.cloudflare.com/a1/shop.example",
            "https://dash.cloudflare.com/a1/shop.example/dns/records",
            "https://dash.cloudflare.com/a1/workers/services/view/api/production",
            "https://dash.cloudflare.com/a1/workers/d1/databases/d1-orders",
            "https://one.dash.cloudflare.com/a1/networks/tunnels/cfd_tunnel/t-home/edit",
        ]
    );
    client.shutdown();
}

#[test]
fn agents_read_everything_and_change_nothing() {
    let fixture = Fixture::new(&world());
    let (mut agents, _) = fixture.start(StartedFor::Tools, json!({}));
    // Numbers asked first: read for them as for rows.
    assert_eq!(stats(&mut agents, "zones")["Zones"], 3);
    let (rows, _) = list(&mut agents, "zones", None);
    assert_eq!(
        rows.iter().filter(|row| row.id.starts_with('z')).count(),
        3,
        "read when asked: {rows:?}"
    );
    let (rows, _) = list(&mut agents, "tunnels", None);
    assert!(rows.iter().any(|row| row.id == id(&["t", SHOP, "t-home"])));
    let refused = act(&mut agents, "accounts", "show", Some(LAB)).expect_err("agents");
    assert!(format!("{refused:#}").contains("Agents only read here"));
    let refused = add_token(&mut agents, "analytics")
        .expect_err("agents")
        .to_string();
    assert!(refused.contains("Agents only read here"), "{refused}");
    let refused = agents
        .call::<OpenLog>(&LogOpenParams {
            view: "logs".into(),
            item: Some(id(&["w", SHOP, "api"])),
            filter: None,
            since: None,
        })
        .map(|_| ())
        .expect_err("agents");
    assert!(format!("{refused:#}").contains("Agents only read here"));
    assert!(
        !fixture.data().join("hidden.json").exists() && !fixture.data().join("token.json").exists()
    );
    agents.shutdown();
}

/// Every view's rows under each filter, its numbers, and each row's details, as one text.
fn everything_said(client: &mut Client) -> String {
    let manifest = serde_json::to_value(&client.manifest).expect("JSON");
    let mut said = Vec::new();
    for view in ["zones", "dns", "workers", "storage", "tunnels", "accounts"] {
        let filters: Vec<String> = manifest["views"]
            .as_array()
            .expect("views")
            .iter()
            .find(|one| one["id"] == view)
            .and_then(|one| one["filters"].as_array())
            .into_iter()
            .flatten()
            .filter_map(|filter| filter.as_str().map(str::to_owned))
            .collect();
        for filter in &filters {
            let (rows, counts) = list(client, view, Some(filter));
            said.push(json!({"view": view, "filter": filter, "rows": rows, "counts": counts}));
        }
        if view != "accounts" {
            said.push(json!({"view": view, "stats": stats(client, view)}));
        }
        let (rows, _) = list(client, view, None);
        for row in rows {
            let mut details = serde_json::to_value(details(client, view, &row.id)).expect("JSON");
            // When the account was read: each run reads it anew.
            for field in details["fields"].as_array_mut().into_iter().flatten() {
                if field["label"] == "Read at" {
                    field["value"] = json!("(the read's time)");
                }
            }
            said.push(json!({"view": view, "row": row.id, "details": details}));
        }
    }
    serde_json::to_string(&said).expect("JSON")
}

#[test]
fn the_same_world_is_said_the_same_each_time() {
    let fixture = Fixture::new(&world());
    let mut runs = Vec::new();
    for _ in 0..2 {
        let (mut client, _) = started(&fixture, json!({}));
        runs.push(everything_said(&mut client));
        client.shutdown();
        // The next read in another second: its time must not count.
        std::thread::sleep(Duration::from_millis(1100));
    }
    assert!(runs[0].len() > 10_000, "{} characters", runs[0].len());
    assert!(runs[0] == runs[1], "two runs differ");
}

#[test]
fn a_cf_that_is_not_there_or_a_wrong_setting_is_said() {
    let fixture = Fixture::new(&world());
    let missing = fixture.folder.path().join("no-such-cf");
    let mut cases = vec![
        (json!(missing.to_string_lossy()), "starting"),
        (json!(42), "neither a path nor a list of words"),
    ];
    // No setting and no cf on PATH (as on this project's test machines): how to install it.
    let on_path =
        std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default()).any(|folder| {
            ["cf", "cf.cmd", "cf.exe"]
                .iter()
                .any(|name| folder.join(name).is_file())
        });
    if !on_path {
        cases.push((Value::Null, "npm install --global cf"));
    }
    for (setting, said) in cases {
        let (mut client, _) = fixture.start(StartedFor::Window, json!({"cf": setting}));
        let rows = rows_when(&mut client, "accounts", |rows| {
            rows.iter().any(|row| row.id == "-")
        });
        let text = word(&rows[0], "account");
        assert!(text.contains(said), "{text}");
        assert!(!text.contains('\n'), "one line: {text:?}");
        let error = client
            .call::<ListRows>(&ItemsListParams {
                view: "zones".into(),
                filter: None,
                query: None,
                cursor: None,
            })
            .map(|_| ())
            .expect_err("no cf");
        assert!(format!("{error:#}").contains(said), "{error:#}");
        client.shutdown();
    }
}

#[test]
fn an_empty_account_and_odd_names_are_shown_plainly() {
    let mut world = world();
    world["accounts"] = json!([{"id": SHOP, "name": "Made-up\nShop 商店"}]);
    world["zones"] = json!([]);
    world["workers"] = json!({});
    world["pages"] = json!({});
    world["d1"] = json!({});
    world["kv"] = json!({});
    world["r2"] = json!({});
    world["tunnels"] = json!({SHOP: [tunnel("t-odd", "line\nbreak 隧道", "healthy", &["ams"])]});
    let fixture = Fixture::new(&world);
    let (mut client, _) = started(&fixture, json!({}));
    let (zones, counts) = list(&mut client, "zones", None);
    assert_eq!(ids(&zones), Vec::<String>::new());
    assert_eq!(counts.get("All"), Some(&0));
    assert_eq!(stats(&mut client, "zones")["Zones"], 0);
    let (storage, _) = list(&mut client, "storage", None);
    assert_eq!(ids(&storage), Vec::<String>::new(), "no empty groups");
    let (tunnels, _) = list(&mut client, "tunnels", None);
    assert_eq!(
        word(row(&tunnels, &id(&["t", SHOP, "t-odd"])), "name"),
        "line break 隧道"
    );
    let (accounts, _) = list(&mut client, "accounts", None);
    assert_eq!(word(row(&accounts, SHOP), "account"), "Made-up Shop 商店");
    let odd = details(&mut client, "tunnels", &id(&["t", SHOP, "t-odd"]));
    assert_eq!(odd.title, "line break 隧道");
    let account = details(&mut client, "accounts", SHOP);
    assert_eq!(account.title, "Made-up Shop 商店");
    client.shutdown();
}

#[test]
fn accounts_come_in_one_order_in_every_view_a_nameless_one_by_its_id() {
    // A zone of an account cf does not list, and an account listed without a name: both are
    // known by their ids alone.
    let mut world = world();
    world["accounts"]
        .as_array_mut()
        .expect("accounts")
        .push(json!({"id": "a0"}));
    world["zones"].as_array_mut().expect("zones").push(zone(
        "zone-other",
        "other.example",
        "zz9",
        "active",
        "Free Website",
    ));
    let fixture = Fixture::new(&world);
    let (mut client, _) = started(&fixture, json!({}));
    let rows = rows_when(&mut client, "zones", |rows| {
        rows.iter()
            .any(|row| row.id == zone_row("zz9", "zone-other"))
    });
    let in_zones: Vec<String> = rows
        .iter()
        .filter(|row| row.parent.is_none())
        .map(|row| row.id.clone())
        .collect();
    assert_eq!(
        in_zones,
        [id(&["a", LAB]), id(&["a", SHOP]), id(&["a", "zz9"])]
    );
    let (accounts, _) = list(&mut client, "accounts", None);
    // a0 has nothing to show in Zones; it comes first by its id here.
    assert_eq!(ids(&accounts), ["a0", LAB, SHOP, "zz9"]);
    assert_eq!(word(row(&accounts, "zz9"), "account"), "zz9");
    assert_eq!(word(row(&accounts, "a0"), "account"), "a0");
    assert_eq!(details(&mut client, "accounts", "a0").title, "a0");
    let done = act(&mut client, "accounts", "show", Some("a0")).expect("hidden");
    assert_eq!(done.note.as_deref(), Some("a0 is hidden"));
    client.shutdown();
}

#[test]
fn words_in_chinese() {
    let mut world = world();
    world["not_json"] = json!({"a1 workers list": true});
    let fixture = Fixture::new(&world);
    let (mut client, _) = fixture.start_in(StartedFor::Window, json!({}), "zh-CN");
    rows_when(&mut client, "tunnels", |rows| {
        rows.iter().any(|row| row.id.starts_with('t'))
    });
    let (rows, counts) = list(&mut client, "zones", None);
    assert_eq!(
        word(row(&rows, &zone_row(SHOP, BLOG_ZONE)), "status"),
        "等待中"
    );
    assert_eq!(counts.get("未生效"), Some(&1));
    let (rows, _) = list(&mut client, "tunnels", None);
    assert_eq!(
        word(row(&rows, &id(&["t", SHOP, "t-office"])), "status"),
        "断开"
    );
    // The plugin's own words of the numbers, too: GraphQL gives nothing of the blog's zone.
    add_token(&mut client, "analytics").expect("added");
    rows_when(&mut client, "zones", |rows| {
        rows.iter()
            .any(|row| row.id == zone_row(SHOP, SHOP_ZONE) && !cell(row, "requests").is_null())
    });
    let blog = details(&mut client, "zones", &zone_row(SHOP, BLOG_ZONE));
    assert!(
        blog.text.contains("没有数字：这个域名没有流量数据"),
        "{}",
        blog.text
    );
    // The plugin's own words of cf: an answer that is not JSON.
    let (rows, _) = list(&mut client, "workers", None);
    let group = word(row(&rows, &id(&["g", SHOP, "workers"])), "state");
    assert!(group.ends_with("cf workers list：回答不是 JSON"), "{group}");
    client.shutdown();
}
