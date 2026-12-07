//! The plugin as UnifyTerm runs it: started and spoken to by UnifyTerm's own client
//! (`unifyterm-plugin`), with UnifyTerm's own sealed secrets, reading pretend Nacos servers (a
//! small HTTP server in this file, speaking 3.x's admin API or 2.x's console API) and probing
//! through a pretend `grpcurl` (`examples/fake_grpcurl.rs`). Every name, address and password
//! here is made up.

use std::collections::BTreeMap;
use std::io::{BufRead as _, BufReader, Read as _, Write as _};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use unifyterm_plugin::client::{Client, Refused};
use unifyterm_plugin::host::Host;
use unifyterm_plugin::types::{
    ActionRunParams, HostInfo, InitializeParams, ItemsListParams, Row, RowGetParams,
    SourceAddParams, SourceRemoveParams, SourceUpdateParams, SourceValue, SourcesListParams,
    StartedFor, StatsGetParams, ToolCallParams,
};
use unifyterm_plugin::wire::{
    AddSource, CallTool, GetRow, GetStats, ListRows, ListSources, Notice, RemoveSource, RunAction,
    UpdateSource,
};
use unifyterm_secrets::{FILE, Keeper, Key};

/// The longest a test waits for what the plugin does in the background.
const WAIT: Duration = Duration::from_secs(30);
const NEW: &str = "0.30.0";
const SEP: char = '\u{1f}';
const PASSWORD: &str = "made-up-pass-42";

fn plugin() -> String {
    env!("CARGO_BIN_EXE_unifyterm-discovery").to_owned()
}

fn fake_grpcurl() -> String {
    Path::new(env!("CARGO_BIN_EXE_unifyterm-discovery"))
        .parent()
        .expect("its folder")
        .join("examples")
        .join(format!("fake_grpcurl{}", std::env::consts::EXE_SUFFIX))
        .to_string_lossy()
        .into_owned()
}

// ---- A pretend Nacos ----

/// What a pretend Nacos holds and has been asked.
#[derive(Default)]
struct State {
    /// 3 or 2.
    version: u8,
    /// The account it asks for; none: it asks for no login.
    account: Option<(String, String)>,
    /// Services by namespace, as `ServiceDetailInfo`.
    namespaces: BTreeMap<String, Vec<Value>>,
    /// Tokens it takes.
    tokens: Vec<String>,
    logins: usize,
    /// Each request: method, path and query, and the token it carried (header or query).
    asked: Vec<String>,
    /// Answers 404 to everything.
    nothing: bool,
    /// How long it takes to answer a list.
    slow: Duration,
    /// Namespaces it refuses to list (403).
    denied: Vec<String>,
}

struct Nacos {
    port: u16,
    state: Arc<Mutex<State>>,
}

impl Nacos {
    fn start(version: u8) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("a port");
        let port = listener.local_addr().expect("its address").port();
        let state = Arc::new(Mutex::new(State {
            version,
            ..State::default()
        }));
        let shared = Arc::clone(&state);
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let shared = Arc::clone(&shared);
                std::thread::spawn(move || serve(stream, &shared));
            }
        });
        Self { port, state }
    }

    fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn address(&self) -> String {
        format!("http://127.0.0.1:{}", self.port)
    }

    fn put(&self, namespace: &str, services: Vec<Value>) {
        self.state()
            .namespaces
            .insert(namespace.to_owned(), services);
    }

    fn asked(&self) -> Vec<String> {
        self.state().asked.clone()
    }
}

fn serve(mut stream: TcpStream, state: &Mutex<State>) {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
    let mut reader = BufReader::new(stream.try_clone().expect("a copy"));
    let mut first = String::new();
    if reader.read_line(&mut first).is_err() {
        return;
    }
    let mut headers = BTreeMap::new();
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).is_err() || line.trim().is_empty() {
            break;
        }
        if let Some((name, value)) = line.split_once(':') {
            headers.insert(name.trim().to_ascii_lowercase(), value.trim().to_owned());
        }
    }
    let length: usize = headers
        .get("content-length")
        .and_then(|length| length.parse().ok())
        .unwrap_or(0);
    let mut body = vec![0; length];
    let _ = reader.read_exact(&mut body);
    let mut parts = first.split_whitespace();
    let method = parts.next().unwrap_or_default().to_owned();
    let target = parts.next().unwrap_or_default().to_owned();
    let (status, answer) = {
        let mut state = state.lock().unwrap_or_else(PoisonError::into_inner);
        answer(
            &mut state,
            &method,
            &target,
            &headers,
            &String::from_utf8_lossy(&body),
        )
    };
    let slow = state.lock().unwrap_or_else(PoisonError::into_inner).slow;
    if target.contains("/service") {
        std::thread::sleep(slow);
    }
    let text = answer.to_string();
    let _ = write!(
        stream,
        "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{text}",
        text.len()
    );
}

fn query_of(target: &str) -> (String, BTreeMap<String, String>) {
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    let pairs = query
        .split('&')
        .filter_map(|pair| pair.split_once('='))
        .map(|(key, value)| (key.to_owned(), decoded(value)))
        .collect();
    (path.to_owned(), pairs)
}

fn decoded(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::new();
    let mut at = 0;
    while at < bytes.len() {
        if bytes[at] == b'%'
            && at + 2 < bytes.len()
            && let Ok(byte) = u8::from_str_radix(&text[at + 1..at + 3], 16)
        {
            out.push(byte);
            at += 3;
            continue;
        }
        out.push(if bytes[at] == b'+' { b' ' } else { bytes[at] });
        at += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn answer(
    state: &mut State,
    method: &str,
    target: &str,
    headers: &BTreeMap<String, String>,
    body: &str,
) -> (u16, Value) {
    let (path, query) = query_of(target);
    let token = headers
        .get("accesstoken")
        .cloned()
        .or_else(|| query.get("accessToken").cloned())
        .unwrap_or_default();
    state.asked.push(format!("{method} {target} token={token}"));
    let not_found = json!({"timestamp": "2026-01-01T00:00:00.000+00:00", "status": 404, "error": "Not Found", "path": path});
    if state.nothing {
        return (404, not_found);
    }
    let (login, list) = match state.version {
        3 => (
            "/nacos/v3/auth/user/login",
            "/nacos/v3/admin/ns/service/list",
        ),
        _ => ("/nacos/v1/auth/login", "/nacos/v1/ns/catalog/services"),
    };
    if method == "POST" && path == login {
        let (_, form) = query_of(&format!("?{body}"));
        let given = (
            form.get("username").cloned().unwrap_or_default(),
            form.get("password").cloned().unwrap_or_default(),
        );
        if state.account.as_ref() != Some(&given) {
            return (403, json!("user not found!"));
        }
        state.logins += 1;
        let token = format!("token-{}", state.logins);
        state.tokens.push(token.clone());
        return (
            200,
            json!({"accessToken": token, "tokenTtl": 18000, "globalAdmin": false, "username": given.0}),
        );
    }
    if method == "GET" && path == list {
        if state.account.is_some() && !state.tokens.contains(&token) {
            return (
                403,
                json!({"code": 403, "message": "token invalid!", "data": null}),
            );
        }
        let namespace = query.get("namespaceId").cloned().unwrap_or_default();
        if state.denied.contains(&namespace) {
            return (
                403,
                json!({"code": 403, "message": "no right to read this namespace", "data": null}),
            );
        }
        let services = state
            .namespaces
            .get(&namespace)
            .cloned()
            .unwrap_or_default();
        let page: usize = query
            .get("pageNo")
            .and_then(|n| n.parse().ok())
            .unwrap_or(1);
        let size: usize = query
            .get("pageSize")
            .and_then(|n| n.parse().ok())
            .unwrap_or(100);
        let items: Vec<Value> = services
            .iter()
            .skip((page - 1) * size)
            .take(size)
            .cloned()
            .collect();
        return match state.version {
            3 => (
                200,
                json!({"code": 0, "message": "success", "data": {
                    "totalCount": services.len(), "pageNumber": page,
                    "pagesAvailable": services.len().div_ceil(size), "pageItems": items}}),
            ),
            _ => (200, json!(items)),
        };
    }
    (404, not_found)
}

/// A service as Nacos details it, its instances in the cluster `DEFAULT`.
fn service(name: &str, group: &str, instances: &[Value]) -> Value {
    json!({"namespace": "public", "serviceName": name, "groupName": group, "protectThreshold": 0.0,
           "metadata": {}, "ephemeral": true,
           "clusterMap": {"DEFAULT": {"clusterName": "DEFAULT", "metadata": {}, "hosts": instances}}})
}

fn instance(ip: &str, port: u16, healthy: bool, enabled: bool, metadata: &Value) -> Value {
    json!({"ip": ip, "port": port, "valid": healthy, "enabled": enabled, "weight": 1.0,
           "metadata": metadata})
}

fn grpc() -> Value {
    json!({"protocol": "grpc"})
}

/// The made-up shop of most tests: `orders` (gRPC, three instances: one serving, one not, one
/// that nothing answers), `payments` (gRPC on a TLS-only port, one instance disabled), `web`
/// (HTTP), `ghost` (no instances).
fn shop() -> Vec<Value> {
    vec![
        service(
            "orders",
            "SHOP",
            &[
                instance("127.0.0.1", 50051, true, true, &grpc()),
                instance("127.0.0.1", 50052, true, true, &grpc()),
                instance("127.0.0.1", 50053, false, true, &grpc()),
            ],
        ),
        service(
            "payments",
            "SHOP",
            &[
                instance(
                    "127.0.0.1",
                    8080,
                    true,
                    true,
                    &json!({"gRPC_port": "50055", "tls": "true"}),
                ),
                instance(
                    "127.0.0.2",
                    8080,
                    true,
                    false,
                    &json!({"gRPC_port": "50055", "tls": "true"}),
                ),
            ],
        ),
        service(
            "web",
            "DEFAULT_GROUP",
            &[instance(
                "127.0.0.1",
                8081,
                true,
                true,
                &json!({"version": "1.4"}),
            )],
        ),
        service("ghost", "DEFAULT_GROUP", &[]),
    ]
}

// ---- UnifyTerm ----

struct Fixture {
    folder: tempfile::TempDir,
    host: Host,
}

impl Fixture {
    fn new() -> Self {
        let folder = tempfile::tempdir().expect("a folder");
        std::fs::create_dir_all(folder.path().join("logs")).expect("a folder");
        let keeper = Self::keeper_in(folder.path());
        Self {
            host: Host::new("discovery", Some(keeper)),
            folder,
        }
    }

    fn keeper_in(folder: &Path) -> Keeper {
        Keeper::given(
            folder.join(FILE),
            Key::from_text("a long enough key for the tests").expect("a key"),
        )
    }

    fn set_secret(&self, name: &str, value: &str) {
        Self::keeper_in(self.folder.path())
            .open()
            .expect("open")
            .set("plugin:discovery", name, value)
            .expect("kept");
    }

    fn path(&self, rel: &str) -> PathBuf {
        self.folder.path().join(rel)
    }

    fn log(&self) -> Vec<String> {
        std::fs::read_to_string(self.path("logs").join("grpcurl.log"))
            .unwrap_or_default()
            .lines()
            .map(str::to_owned)
            .collect()
    }

    fn grpcurl(&self) -> Value {
        json!([
            fake_grpcurl(),
            "--log",
            self.path("logs").join("grpcurl.log").to_string_lossy()
        ])
    }

    fn start(
        &self,
        settings: &Value,
        started_for: StartedFor,
        version: &str,
        locale: &str,
    ) -> Client {
        let params = InitializeParams {
            protocol: unifyterm_plugin::PROTOCOL,
            host: HostInfo {
                name: "UnifyTerm".into(),
                version: version.into(),
                os: std::env::consts::OS.into(),
            },
            data_dir: self.path("data"),
            settings: settings.clone(),
            proxy: None,
            locale: locale.into(),
            started_for,
        };
        let (client, left_out) =
            Client::start(&[plugin()], &params, self.host.clone()).expect("started and greeted");
        assert!(
            left_out.is_empty(),
            "UnifyTerm leaves nothing out: {left_out:?}"
        );
        client
    }

    /// A window's run with the registries named in the settings and the pretend grpcurl.
    fn window(&self, registries: &Value) -> Client {
        self.start(
            &json!({"registries": registries, "grpcurl": self.grpcurl()}),
            StartedFor::Window,
            NEW,
            "en",
        )
    }

    fn agents(&self, registries: &Value) -> Client {
        self.start(
            &json!({"registries": registries}),
            StartedFor::Tools,
            NEW,
            "en",
        )
    }
}

fn rows(client: &mut Client, filter: Option<&str>, query: Option<&str>) -> Vec<Row> {
    client
        .call::<ListRows>(&ItemsListParams {
            view: "services".into(),
            filter: filter.map(str::to_owned),
            query: query.map(str::to_owned),
            cursor: None,
        })
        .expect("rows")
        .rows
}

fn cell(row: &Row, id: &str) -> String {
    match row.cells.get(id) {
        Some(Value::String(text)) => text.clone(),
        Some(Value::Object(tag)) => tag
            .get("text")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned(),
        Some(other) => other.to_string(),
        None => String::new(),
    }
}

fn color(row: &Row, id: &str) -> String {
    row.cells
        .get(id)
        .and_then(|tag| tag.get("color"))
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned()
}

/// Rows by a short name: `registry`, `service`, or `service/address`.
fn named(rows: &[Row]) -> BTreeMap<String, Row> {
    let mut services: BTreeMap<String, String> = BTreeMap::new();
    let mut out = BTreeMap::new();
    for row in rows {
        let name = cell(row, "name");
        let key = match row.id.chars().next() {
            Some('s') => {
                services.insert(row.id.clone(), name.clone());
                name
            }
            Some('i') => {
                let parent = row.parent.clone().unwrap_or_default();
                format!(
                    "{}/{name}",
                    services.get(&parent).cloned().unwrap_or_default()
                )
            }
            _ => format!("[{name}]"),
        };
        out.insert(key, row.clone());
    }
    out
}

/// Waits until `done` holds for the table's rows.
fn until(
    client: &mut Client,
    what: &str,
    done: impl Fn(&BTreeMap<String, Row>) -> bool,
) -> BTreeMap<String, Row> {
    let deadline = Instant::now() + WAIT;
    loop {
        let now = named(&rows(client, None, None));
        if done(&now) {
            return now;
        }
        assert!(
            Instant::now() < deadline,
            "{what}: {:?}",
            now.keys().collect::<Vec<_>>()
        );
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// Waits until every registry was read once.
fn read(client: &mut Client) -> BTreeMap<String, Row> {
    until(client, "never read", |rows| {
        rows.values()
            .filter(|row| row.id.starts_with('r'))
            .all(|row| {
                let state = cell(row, "nacos");
                state != "Reading" && state != "Not read yet"
            })
            && !rows.is_empty()
    })
}

fn details(client: &mut Client, id: &str) -> (BTreeMap<String, String>, String) {
    let row = client
        .call::<GetRow>(&RowGetParams {
            view: "services".into(),
            id: id.into(),
        })
        .expect("details");
    (
        row.fields
            .into_iter()
            .map(|field| (field.label, field.value))
            .collect(),
        row.text,
    )
}

fn act(client: &mut Client, action: &str, item: Option<&str>) -> anyhow::Result<String> {
    client
        .call_waiting::<RunAction>(
            &ActionRunParams {
                action: action.into(),
                view: "services".into(),
                item: item.map(str::to_owned),
                message: None,
                compose: None,
                form: None,
                items: None,
            },
            Duration::from_mins(1),
        )
        .map(|done| done.note.unwrap_or_default())
}

fn reason(error: &anyhow::Error) -> String {
    error
        .downcast_ref::<Refused>()
        .map_or_else(|| format!("{error:#}"), |refused| refused.message.clone())
}

fn tool(client: &mut Client, name: &str, arguments: Value) -> (bool, String) {
    let done = client
        .call::<CallTool>(&ToolCallParams {
            name: name.into(),
            arguments,
        })
        .expect("answered");
    let text = done
        .content
        .iter()
        .map(|part| part.text.clone())
        .collect::<Vec<_>>()
        .join("\n");
    (done.is_error, text)
}

fn statuses(client: &mut Client) -> Vec<String> {
    client
        .notices(Duration::from_millis(200))
        .into_iter()
        .filter_map(|notice| match notice {
            Notice::Status(status) => Some(status.text),
            _ => None,
        })
        .collect()
}

fn one(nacos: &Nacos) -> Value {
    json!([{"name": "dev", "address": nacos.address()}])
}

// ---- Tests ----

#[test]
fn the_manifest_offers_the_tree_the_registries_and_two_tools_that_only_read() {
    let fixture = Fixture::new();
    let mut client = fixture.window(&json!([]));
    let manifest = serde_json::to_value(&client.manifest).expect("JSON");
    assert_eq!(manifest["views"][0]["id"], "services");
    assert_eq!(manifest["views"][1]["id"], "registries");
    assert_eq!(
        manifest["views"][0]["components"][1],
        json!({"type": "table", "tree": true})
    );
    let tools: Vec<&str> = manifest["tools"]
        .as_array()
        .expect("tools")
        .iter()
        .map(|tool| tool["name"].as_str().expect("a name"))
        .collect();
    assert_eq!(tools, ["services", "methods"]);
    assert!(
        manifest["tools"]
            .as_array()
            .expect("tools")
            .iter()
            .all(|tool| tool["readOnly"] == true)
    );
    let clashes = unifyterm_plugin::keys::taken_in(&client.manifest);
    assert!(clashes.is_empty(), "{clashes:?}");
    // No registry: one says so in the details of nothing; the table is empty.
    assert_eq!(
        rows(&mut client, None, None),
        [] as [unifyterm_plugin::types::Row; 0]
    );
    client.shutdown();

    // 0.21 to 0.24: the registries, and a flat table (the tree and the numbers are 0.25's).
    let flat = fixture.start(&json!({}), StartedFor::Window, "0.24.0", "en");
    assert_eq!(flat.manifest.views.len(), 2);
    let manifest = serde_json::to_value(&flat.manifest).expect("JSON");
    assert_eq!(manifest["views"][0].get("components"), None, "{manifest}");
    flat.shutdown();

    // Before 0.21 there is no registries view, and its requests are not answered.
    let mut old = fixture.start(&json!({}), StartedFor::Window, "0.20.0", "en");
    assert_eq!(old.manifest.views.len(), 1);
    let refused = old
        .call::<ListSources>(&SourcesListParams {
            view: "registries".into(),
        })
        .expect_err("no sources before 0.21");
    assert!(
        reason(&refused).contains("sources/list"),
        "{}",
        reason(&refused)
    );
    old.shutdown();
}

#[test]
fn one_registry_s_services_are_the_top_rows_with_their_instances_under_them() {
    let fixture = Fixture::new();
    let nacos = Nacos::start(3);
    nacos.put("public", shop());
    let mut client = fixture.window(&one(&nacos));
    let rows = until(&mut client, "not read", |rows| rows.contains_key("orders"));
    assert!(
        !rows.keys().any(|key| key.starts_with('[')),
        "no registry row: {:?}",
        rows.keys()
    );
    let orders = &rows["orders"];
    assert_eq!(orders.parent, None);
    assert_eq!(
        (
            cell(orders, "nacos").as_str(),
            color(orders, "nacos").as_str()
        ),
        ("2/3", "yellow")
    );
    assert_eq!(cell(orders, "group"), "SHOP");
    assert_eq!(cell(orders, "grpc"), "Not probed");
    let down = &rows["orders/127.0.0.1:50053"];
    assert_eq!(down.parent.as_deref(), Some(orders.id.as_str()));
    assert_eq!(
        (cell(down, "nacos").as_str(), color(down, "nacos").as_str()),
        ("Unhealthy", "red")
    );
    assert_eq!(cell(&rows["payments/127.0.0.2:8080"], "nacos"), "Disabled");
    assert_eq!(
        serde_json::to_value(rows["payments/127.0.0.2:8080"].tone).expect("JSON"),
        json!("faint")
    );
    assert_eq!(
        cell(&rows["web"], "grpc"),
        "",
        "HTTP only: nothing to probe"
    );
    assert_eq!(cell(&rows["web/127.0.0.1:8081"], "metadata"), "version=1.4");
    assert_eq!(cell(&rows["ghost"], "nacos"), "No instances");
    // By name, not as the registry gave them.
    let order: Vec<String> = rows_of(&mut client)
        .iter()
        .filter(|row| row.id.starts_with('s'))
        .map(|row| cell(row, "name"))
        .collect();
    assert_eq!(order, ["ghost", "orders", "payments", "web"]);

    let services = |client: &mut Client, filter: &str| -> Vec<String> {
        let mut names: Vec<String> = rows_named(client, Some(filter), None)
            .into_iter()
            .filter(|name| !name.contains('/'))
            .collect();
        names.sort();
        names
    };
    assert_eq!(services(&mut client, "Trouble"), ["orders", "payments"]);
    assert_eq!(services(&mut client, "gRPC"), ["orders", "payments"]);
    assert_eq!(services(&mut client, "No instances"), ["ghost"]);
    assert_eq!(
        services(&mut client, "All"),
        ["ghost", "orders", "payments", "web"]
    );
    // A search finds a service by an instance's metadata, and keeps its instances.
    assert_eq!(
        rows_named(&mut client, None, Some("VERSION=1")),
        ["web", "web/127.0.0.1:8081"]
    );

    let numbers = client
        .call::<GetStats>(&StatsGetParams {
            view: "services".into(),
            ..StatsGetParams::default()
        })
        .expect("numbers");
    let numbers = serde_json::to_value(numbers).expect("JSON");
    let values: Vec<i64> = numbers["stats"]
        .as_array()
        .expect("stats")
        .iter()
        .map(|stat| stat["value"].as_i64().expect("a number"))
        .collect();
    // Services, instances, unhealthy, disabled, gRPC not probed.
    assert_eq!(values, [4, 6, 1, 1, 5], "{numbers}");
    assert!(nacos.asked().iter().all(|asked| asked.starts_with(
        "GET /nacos/v3/admin/ns/service/list?namespaceId=public&withInstances=true&pageNo=1&pageSize=100"
    )));
    client.shutdown();
}

fn rows_named(client: &mut Client, filter: Option<&str>, query: Option<&str>) -> Vec<String> {
    named(&rows(client, filter, query)).into_keys().collect()
}

#[test]
fn a_2x_registry_with_a_login_and_a_3x_one_are_read_side_by_side() {
    let fixture = Fixture::new();
    let three = Nacos::start(3);
    three.put("public", shop());
    let two = Nacos::start(2);
    two.state().account = Some(("reader".into(), PASSWORD.into()));
    two.put(
        "team-b",
        vec![service(
            "billing",
            "B",
            &[instance("10.1.0.1", 9000, true, true, &json!({}))],
        )],
    );
    let mut client = fixture.window(&json!([{"name": "dev", "address": three.address()}]));
    read(&mut client);
    fixture.set_secret("source:registries:old:password", PASSWORD);
    let mut fields = BTreeMap::new();
    fields.insert("name".to_owned(), SourceValue::Text("old".into()));
    fields.insert(
        "address".to_owned(),
        SourceValue::Text(format!("{}/", two.address())),
    );
    fields.insert("namespace".to_owned(), SourceValue::Text("team-b".into()));
    fields.insert("username".to_owned(), SourceValue::Text("reader".into()));
    fields.insert(
        "password".to_owned(),
        SourceValue::Secret {
            secret: "source:registries:old:password".into(),
        },
    );
    let added = client
        .call_waiting::<AddSource>(
            &SourceAddParams {
                view: "registries".into(),
                fields,
                proposal: None,
            },
            Duration::from_mins(1),
        )
        .expect("added");
    assert_eq!(added.note.as_deref(), Some("Added: reading it now"));
    let rows = until(&mut client, "old not read", |rows| {
        rows.contains_key("billing")
    });
    let old = &rows["[old]"];
    assert_eq!(cell(old, "nacos"), "Nacos 2.x · 1 services");
    assert_eq!(rows["billing"].parent.as_deref(), Some(old.id.as_str()));
    assert_eq!(cell(&rows["[dev]"], "nacos"), "Nacos 3.x · 4 services");
    assert_eq!(
        rows["orders"].parent.as_deref(),
        Some(rows["[dev]"].id.as_str())
    );
    let asked = two.asked();
    // 3.x's path first, then 2.x's login and its catalog, the token in the query.
    assert!(
        asked[0].starts_with("POST /nacos/v3/auth/user/login"),
        "{asked:?}"
    );
    assert!(
        asked
            .iter()
            .any(|line| line.starts_with("POST /nacos/v1/auth/login")),
        "{asked:?}"
    );
    assert!(
        asked.iter().any(|line| line.starts_with(
            "GET /nacos/v1/ns/catalog/services?namespaceId=team-b&withInstances=true&pageNo=1&pageSize=100&accessToken=token-1 token=token-1"
        )),
        "{asked:?}"
    );
    // The version found is kept: the next read goes to 2.x's paths at once, with the same token.
    let before = two.asked().len();
    act(&mut client, "refresh", None).expect("read again");
    until(&mut client, "not read again", |_| {
        two.asked().len() > before
    });
    std::thread::sleep(Duration::from_millis(300));
    let again: Vec<String> = two.asked()[before..].to_vec();
    assert!(
        again
            .iter()
            .all(|line| line.starts_with("GET /nacos/v1/ns/catalog/services")),
        "{again:?}"
    );
    assert_eq!(two.state().logins, 1);
    let shown = format!(
        "{:?}{:?}",
        details(&mut client, &old.id),
        statuses(&mut client)
    );
    assert!(!shown.contains(PASSWORD), "a password shown: {shown}");
    client.shutdown();
}

#[test]
fn a_refused_login_a_token_no_longer_taken_and_no_nacos_at_all_are_told_apart() {
    let fixture = Fixture::new();
    let nacos = Nacos::start(3);
    nacos.state().account = Some(("reader".into(), PASSWORD.into()));
    nacos.put("public", shop());
    let nowhere = Nacos::start(3);
    nowhere.state().nothing = true;
    let registries = json!([
        {"name": "dev", "address": nacos.address(), "username": "reader"},
        {"name": "nowhere", "address": nowhere.address()}
    ]);
    let mut client = fixture.window(&registries);
    let rows = read(&mut client);
    // No password kept for a registry of the settings: refused.
    assert_eq!(cell(&rows["[dev]"], "nacos"), "Read failed");
    let (_, text) = details(&mut client, &rows["[dev]"].id);
    assert!(
        text.starts_with("Refused: check the username and password"),
        "{text}"
    );
    assert_eq!(cell(&rows["[nowhere]"], "nacos"), "Read failed");
    let (_, text) = details(&mut client, &rows["[nowhere]"].id);
    assert!(text.starts_with("Not a Nacos at this address"), "{text}");
    let said = statuses(&mut client).join("\n");
    assert!(said.contains("dev: Refused"), "{said}");
    client.shutdown();

    // A login taken; then the server forgets its tokens: one new login, and the read goes on.
    let added = fixture.path("data").join("added.json");
    std::fs::write(
        &added,
        json!([{"name": "mine", "address": nacos.address(), "username": "reader",
                "password_secret": "source:registries:mine:password"}])
        .to_string(),
    )
    .expect("written");
    fixture.set_secret("source:registries:mine:password", PASSWORD);
    let mut client = fixture.window(&json!([]));
    until(&mut client, "mine not read", |rows| {
        rows.contains_key("orders")
    });
    nacos.state().tokens.clear();
    act(&mut client, "refresh", None).expect("read again");
    let deadline = Instant::now() + WAIT;
    while nacos.state().logins < 2 {
        assert!(
            Instant::now() < deadline,
            "no new login: {:?}",
            nacos.asked()
        );
        // A call lets the client answer the plugin's asks (the password) meanwhile.
        rows_of(&mut client);
        std::thread::sleep(Duration::from_millis(50));
    }
    let rows = read(&mut client);
    assert!(rows.contains_key("orders"));
    assert_eq!(nacos.state().logins, 2);
    client.shutdown();
}

#[test]
fn more_services_than_a_page_are_read_page_by_page() {
    let fixture = Fixture::new();
    let nacos = Nacos::start(3);
    let many: Vec<Value> = (0..250)
        .map(|n| {
            service(
                &format!("svc-{n:03}"),
                "BULK",
                &[instance("10.2.0.1", 7000, true, true, &json!({}))],
            )
        })
        .collect();
    nacos.put("public", many);
    let mut client = fixture.window(&one(&nacos));
    let rows = until(&mut client, "not all pages", |rows| {
        rows.contains_key("svc-249")
    });
    assert_eq!(rows.keys().filter(|key| !key.contains('/')).count(), 250);
    let pages: Vec<String> = nacos
        .asked()
        .iter()
        .filter_map(|line| {
            line.split("pageNo=")
                .nth(1)
                .and_then(|rest| rest.split('&').next())
                .map(str::to_owned)
        })
        .collect();
    assert_eq!(pages[..3], ["1", "2", "3"]);
    client.shutdown();
}

#[test]
fn probing_tells_serving_not_serving_unreachable_and_tls_apart_and_keeps_it() {
    let fixture = Fixture::new();
    let nacos = Nacos::start(3);
    nacos.put("public", shop());
    let mut client = fixture.window(&one(&nacos));
    let rows = until(&mut client, "not read", |rows| rows.contains_key("orders"));
    let note = act(&mut client, "probe", Some(&rows["orders"].id)).expect("probing");
    assert_eq!(note, "Probing 3 instances");
    let rows = until(&mut client, "still probing", |rows| {
        [
            "orders/127.0.0.1:50051",
            "orders/127.0.0.1:50052",
            "orders/127.0.0.1:50053",
        ]
        .iter()
        .all(|key| {
            rows.get(*key)
                .is_some_and(|row| !cell(row, "probed").is_empty())
        })
    });
    assert_eq!(cell(&rows["orders/127.0.0.1:50051"], "grpc"), "SERVING");
    assert_eq!(cell(&rows["orders/127.0.0.1:50052"], "grpc"), "NOT_SERVING");
    assert_eq!(cell(&rows["orders/127.0.0.1:50053"], "grpc"), "Unreachable");
    assert_eq!(cell(&rows["orders"], "grpc"), "2 not serving");
    let (fields, text) = details(&mut client, &rows["orders/127.0.0.1:50051"].id);
    assert_eq!(fields["gRPC"], "SERVING");
    assert_eq!(
        text,
        "grpc.health.v1.Health\n  rpc Check(grpc.health.v1.HealthCheckRequest) returns (grpc.health.v1.HealthCheckResponse)\n  rpc Watch(grpc.health.v1.HealthCheckRequest) returns (stream grpc.health.v1.HealthCheckResponse)\n\nshop.v1.Orders\n  rpc Create(shop.v1.CreateRequest) returns (shop.v1.Order)\n  rpc Watch(shop.v1.WatchRequest) returns (stream shop.v1.Event)"
    );
    let (_, text) = details(&mut client, &rows["orders/127.0.0.1:50053"].id);
    assert_eq!(text, "Not asked: the instance could not be reached.");
    let (_, text) = details(&mut client, &rows["orders"].id);
    assert!(
        text.starts_with("Methods as 127.0.0.1:50051 answered at "),
        "{text}"
    );
    // Nothing more is asked of an instance nothing answers: one call, not three.
    let log = fixture.log();
    assert_eq!(
        log.iter()
            .filter(|line| line.contains("127.0.0.1:50053"))
            .count(),
        1,
        "{log:?}"
    );
    assert!(
        log.iter()
            .all(|line| line.starts_with("-plaintext -max-time 5 ")),
        "{log:?}"
    );

    // The gRPC port and TLS from the metadata: no -plaintext, port 50055.
    let note = act(
        &mut client,
        "probe",
        Some(&rows["payments/127.0.0.1:8080"].id),
    )
    .expect("probing");
    assert_eq!(note, "Probing 1 instances");
    let rows = until(&mut client, "payments not probed", |rows| {
        !cell(&rows["payments/127.0.0.1:8080"], "probed").is_empty()
    });
    assert_eq!(cell(&rows["payments/127.0.0.1:8080"], "grpc"), "SERVING");
    let (fields, _) = details(&mut client, &rows["payments/127.0.0.1:8080"].id);
    assert_eq!(fields["Probed at"], "127.0.0.1:50055 (TLS)");
    assert!(
        fixture
            .log()
            .iter()
            .any(|line| line.starts_with("-max-time 5 -import-path "))
    );

    // A probe of a registry's row, or of a service with no instances, is refused.
    let refused = act(&mut client, "probe", Some(&rows["ghost"].id)).expect_err("nothing to probe");
    assert_eq!(reason(&refused), "Nacos lists no instance of this service.");
    let kept = std::fs::read_to_string(fixture.path("data").join("probes.json")).expect("kept");
    assert!(
        kept.contains("not_serving") && kept.contains("50055"),
        "{kept}"
    );
    client.shutdown();

    // Kept over a restart.
    let mut client = fixture.window(&one(&nacos));
    let rows = until(&mut client, "not read", |rows| rows.contains_key("orders"));
    assert_eq!(cell(&rows["orders/127.0.0.1:50051"], "grpc"), "SERVING");
    client.shutdown();
}

#[test]
fn no_health_service_no_reflection_and_a_service_that_does_not_describe_are_said() {
    let fixture = Fixture::new();
    let nacos = Nacos::start(3);
    nacos.put(
        "public",
        vec![service(
            "legacy",
            "OLD",
            &[
                instance("127.0.0.1", 50054, true, true, &grpc()),
                instance("127.0.0.1", 50056, true, true, &grpc()),
            ],
        )],
    );
    let mut client = fixture.window(&one(&nacos));
    let rows = until(&mut client, "not read", |rows| rows.contains_key("legacy"));
    act(&mut client, "probe", Some(&rows["legacy"].id)).expect("probing");
    let rows = until(&mut client, "still probing", |rows| {
        rows.iter()
            .filter(|(key, _)| key.contains('/'))
            .all(|(_, row)| !cell(row, "probed").is_empty())
    });
    assert_eq!(
        cell(&rows["legacy/127.0.0.1:50054"], "grpc"),
        "No health service"
    );
    let (_, text) = details(&mut client, &rows["legacy/127.0.0.1:50054"].id);
    assert_eq!(
        text,
        "It does not serve reflection: its methods cannot be listed."
    );
    let (_, text) = details(&mut client, &rows["legacy/127.0.0.1:50056"].id);
    assert!(
        text.contains("shop.v1.Orders\n  (it gave no methods)"),
        "{text}"
    );
    client.shutdown();
}

#[test]
fn without_grpcurl_a_probe_says_what_to_install() {
    let fixture = Fixture::new();
    let nacos = Nacos::start(3);
    nacos.put("public", shop());
    let mut client = fixture.start(
        &json!({"registries": one(&nacos), "grpcurl": fixture.path("nowhere/grpcurl").to_string_lossy()}),
        StartedFor::Window,
        NEW,
        "en",
    );
    let rows = until(&mut client, "not read", |rows| rows.contains_key("orders"));
    act(
        &mut client,
        "probe",
        Some(&rows["orders/127.0.0.1:50051"].id),
    )
    .expect("probing");
    // grpcurl did not start: nothing is known of the instance, and nothing is kept.
    let rows = until(&mut client, "still probing", |rows| {
        cell(&rows["orders/127.0.0.1:50051"], "grpc") != "Probing"
    });
    assert_eq!(cell(&rows["orders/127.0.0.1:50051"], "grpc"), "Not probed");
    assert_eq!(cell(&rows["orders/127.0.0.1:50051"], "probed"), "");
    let said = statuses(&mut client).join("\n");
    assert!(said.contains("Probing needs grpcurl"), "{said}");
    assert!(!fixture.path("data").join("probes.json").exists());
    // None named and none on PATH (where this machine has none): refused at once, saying what to do.
    let mut client = fixture.start(
        &json!({"registries": one(&nacos), "grpcurl": null}),
        StartedFor::Window,
        NEW,
        "en",
    );
    let rows = until(&mut client, "not read", |rows| rows.contains_key("orders"));
    let (_, text) = details(&mut client, &rows["orders/127.0.0.1:50051"].id);
    if text.starts_with("Probing needs grpcurl") {
        let refused = act(&mut client, "probe", Some(&rows["orders"].id)).expect_err("no grpcurl");
        assert!(
            reason(&refused).starts_with("Probing needs grpcurl"),
            "{}",
            reason(&refused)
        );
    }
    client.shutdown();
}

#[test]
#[allow(clippy::too_many_lines)]
fn agents_read_what_the_window_kept_and_change_nothing() {
    let fixture = Fixture::new();
    let nacos = Nacos::start(3);
    nacos.put("public", shop());
    let mut window = fixture.window(&one(&nacos));
    let rows = until(&mut window, "not read", |rows| rows.contains_key("orders"));
    act(
        &mut window,
        "probe",
        Some(&rows["orders/127.0.0.1:50051"].id),
    )
    .expect("probing");
    until(&mut window, "still probing", |rows| {
        !cell(&rows["orders/127.0.0.1:50051"], "probed").is_empty()
    });
    let asked_before = nacos.asked().len();

    let mut agents = fixture.agents(&one(&nacos));
    let (error, text) = tool(&mut agents, "services", json!({}));
    assert!(!error, "{text}");
    assert!(
        text.starts_with("registry dev (http://127.0.0.1:"),
        "{text}"
    );
    assert!(text.contains("- SHOP@@orders: 2/3 healthy\n"), "{text}");
    assert!(
        text.contains(
            "  - 127.0.0.1:50051 healthy weight 1 cluster DEFAULT; gRPC SERVING (probed "
        ),
        "{text}"
    );
    assert!(
        text.contains("  - 127.0.0.1:50052 healthy weight 1 cluster DEFAULT; gRPC not probed"),
        "{text}"
    );
    assert!(
        text.contains("- DEFAULT_GROUP@@ghost: 0/0 healthy"),
        "{text}"
    );
    let (_, text) = tool(&mut agents, "services", json!({"filter": "empty"}));
    assert!(text.contains("ghost") && !text.contains("orders"), "{text}");
    let (_, text) = tool(&mut agents, "services", json!({"limit": 1}));
    assert!(
        text.contains("(3 more services; raise limit or narrow with query)"),
        "{text}"
    );
    let (error, text) = tool(&mut agents, "services", json!({"registry": "prod"}));
    assert!(
        error && text.starts_with("No registry by that name"),
        "{text}"
    );

    let (error, text) = tool(&mut agents, "methods", json!({"service": "SHOP@@orders"}));
    assert!(!error, "{text}");
    assert!(text.contains("  service shop.v1.Orders\n    rpc Create(shop.v1.CreateRequest) returns (shop.v1.Order)"), "{text}");
    let (_, text) = tool(&mut agents, "methods", json!({"service": "web"}));
    assert!(text.ends_with("Nacos's view is above"), "{text}");
    let (error, text) = tool(
        &mut agents,
        "methods",
        json!({"service": "orders", "instance": "10.9.9.9:1"}),
    );
    assert!(
        error && text.starts_with("No instance at that address"),
        "{text}"
    );
    // The window's run kept the registry lately: the run for agents asked Nacos nothing.
    assert_eq!(nacos.asked().len(), asked_before);

    let refused = agents
        .call::<RunAction>(&ActionRunParams {
            action: "probe".into(),
            view: "services".into(),
            item: Some(rows["orders"].id.clone()),
            message: None,
            compose: None,
            form: None,
            items: None,
        })
        .expect_err("agents only read");
    assert!(
        reason(&refused).starts_with("Agents only read here"),
        "{}",
        reason(&refused)
    );
    let refused = agents
        .call::<RemoveSource>(&SourceRemoveParams {
            view: "registries".into(),
            id: "dev".into(),
        })
        .expect_err("agents only read");
    assert!(reason(&refused).starts_with("Agents only read here"));
    agents.shutdown();
    window.shutdown();

    // No window's run keeps it (the file is old): the run for agents reads the registry itself,
    // and does not take the old file for its own read.
    let file = fixture.path("data").join("registry.json");
    let stale = json!({"dev": {"version": "3", "read_at": 1, "services": [
        {"name": "stale-svc", "group": "OLD", "protect": 0.0, "metadata": {}, "instances": []}]}})
    .to_string();
    std::fs::write(&file, &stale).expect("written");
    let old = std::time::SystemTime::now() - Duration::from_secs(3600);
    std::fs::File::options()
        .write(true)
        .open(&file)
        .expect("open")
        .set_modified(old)
        .expect("aged");
    let mut agents = fixture.agents(&one(&nacos));
    for _ in 0..2 {
        let (error, text) = tool(&mut agents, "services", json!({}));
        assert!(
            !error && text.contains("SHOP@@payments: 1/2 healthy") && !text.contains("stale-svc"),
            "{text}"
        );
    }
    assert_eq!(
        std::fs::read_to_string(&file).expect("kept"),
        stale,
        "agents write nothing"
    );
    agents.shutdown();

    // No registry at all: what the person does.
    let empty = Fixture::new();
    let mut agents = empty.agents(&json!([]));
    let (error, text) = tool(&mut agents, "services", json!({}));
    assert!(error && text.starts_with("No registry is set up"), "{text}");
    agents.shutdown();
}

#[test]
#[allow(clippy::too_many_lines)]
fn registries_added_here_are_checked_changed_and_removed_with_their_probes() {
    let fixture = Fixture::new();
    let nacos = Nacos::start(3);
    nacos.put("public", shop());
    nacos.put(
        "staging",
        vec![service(
            "orders",
            "SHOP",
            &[instance("127.0.0.1", 50051, true, true, &grpc())],
        )],
    );
    let mut client = fixture.window(&json!([{"name": "dev", "address": nacos.address()}]));
    read(&mut client);
    let add = |client: &mut Client, name: &str, address: &str| {
        let mut fields = BTreeMap::new();
        fields.insert("name".to_owned(), SourceValue::Text(name.into()));
        fields.insert("address".to_owned(), SourceValue::Text(address.into()));
        client.call_waiting::<AddSource>(
            &SourceAddParams {
                view: "registries".into(),
                fields,
                proposal: None,
            },
            Duration::from_mins(1),
        )
    };
    assert_eq!(
        reason(&add(&mut client, "dev", &nacos.address()).expect_err("taken")),
        "Another registry has this name"
    );
    assert_eq!(
        reason(&add(&mut client, "x", "192.0.2.1:8848").expect_err("no scheme")),
        "The address must begin with http:// or https://"
    );
    assert_eq!(
        reason(&add(&mut client, " ", &nacos.address()).expect_err("no name")),
        "Give it a name"
    );
    add(&mut client, "stage", &nacos.address()).expect("added");
    let rows = until(&mut client, "stage not read", |rows| {
        rows.get("[stage]")
            .is_some_and(|row| cell(row, "nacos").starts_with("Nacos 3.x"))
    });
    let stage_orders = rows
        .values()
        .find(|row| row.id.starts_with(&format!("i{SEP}stage{SEP}")))
        .expect("an instance of stage")
        .id
        .clone();
    act(&mut client, "probe", Some(&stage_orders)).expect("probing");
    until(&mut client, "still probing", |rows| {
        rows.values()
            .any(|row| row.id == stage_orders && !cell(row, "probed").is_empty())
    });

    // The settings' registry cannot be changed or removed here.
    let refused = client
        .call::<RemoveSource>(&SourceRemoveParams {
            view: "registries".into(),
            id: "dev".into(),
        })
        .expect_err("in the settings");
    assert_eq!(
        reason(&refused),
        "This registry is named in the settings: change it there"
    );

    // Another namespace: what was read and probed of it before is gone, and it is read again.
    let mut fields = BTreeMap::new();
    fields.insert("namespace".to_owned(), SourceValue::Text("staging".into()));
    client
        .call::<UpdateSource>(&SourceUpdateParams {
            view: "registries".into(),
            id: "stage".into(),
            fields,
        })
        .expect("changed");
    let rows = until(&mut client, "stage not read again", |rows| {
        rows.get("[stage]")
            .is_some_and(|row| cell(row, "nacos") == "Nacos 3.x · 1 services")
    });
    assert!(
        rows.values()
            .all(|row| !row.id.starts_with(&format!("i{SEP}stage"))
                || cell(row, "probed").is_empty())
    );
    assert!(
        nacos
            .asked()
            .iter()
            .any(|line| line.contains("namespaceId=staging"))
    );
    let listed = client
        .call::<ListSources>(&SourcesListParams {
            view: "registries".into(),
        })
        .expect("listed");
    let stage = listed
        .sources
        .iter()
        .find(|source| source.id == "stage")
        .expect("stage");
    assert_eq!(stage.count, Some(1));

    client
        .call::<RemoveSource>(&SourceRemoveParams {
            view: "registries".into(),
            id: "stage".into(),
        })
        .expect("removed");
    let rows = named(&rows_of(&mut client));
    assert!(!rows.contains_key("[stage]"));
    let added = std::fs::read_to_string(fixture.path("data").join("added.json")).expect("kept");
    assert_eq!(added, "[]");
    let probes = std::fs::read_to_string(fixture.path("data").join("probes.json")).expect("kept");
    assert!(
        !probes.contains("stage\u{1f}") && !probes.contains("stage\\u001f"),
        "{probes}"
    );
    client.shutdown();
}

fn rows_of(client: &mut Client) -> Vec<Row> {
    rows(client, None, None)
}

#[test]
fn an_instance_gone_from_the_registry_takes_its_probe_with_it() {
    let fixture = Fixture::new();
    let nacos = Nacos::start(3);
    nacos.put("public", shop());
    let mut client = fixture.window(&one(&nacos));
    let rows = until(&mut client, "not read", |rows| rows.contains_key("orders"));
    act(
        &mut client,
        "probe",
        Some(&rows["orders/127.0.0.1:50052"].id),
    )
    .expect("probing");
    until(&mut client, "still probing", |rows| {
        !cell(&rows["orders/127.0.0.1:50052"], "probed").is_empty()
    });
    let mut fewer = shop();
    fewer[0]["clusterMap"]["DEFAULT"]["hosts"]
        .as_array_mut()
        .expect("hosts")
        .remove(1);
    nacos.put("public", fewer);
    act(&mut client, "refresh", None).expect("read again");
    until(&mut client, "still there", |rows| {
        !rows.contains_key("orders/127.0.0.1:50052")
    });
    let probes = std::fs::read_to_string(fixture.path("data").join("probes.json")).expect("kept");
    assert!(!probes.contains("50052"), "{probes}");
    client.shutdown();
}

#[test]
fn bad_entries_of_the_setting_are_said_and_left_out_and_chinese_is_spoken() {
    let fixture = Fixture::new();
    let nacos = Nacos::start(3);
    nacos.put("public", shop());
    let registries = json!([
        {"name": "dev", "address": nacos.address()},
        {"name": "dev", "address": nacos.address()},
        {"name": "bad", "address": "ftp://192.0.2.1"}
    ]);
    let mut client = fixture.start(
        &json!({"registries": registries, "grpcurl": fixture.grpcurl()}),
        StartedFor::Window,
        NEW,
        "zh-CN",
    );
    assert_eq!(client.manifest.title, "服务发现");
    let said = statuses(&mut client).join("\n");
    assert!(said.contains("dev 出现了两次"), "{said}");
    assert!(said.contains("第 3 项"), "{said}");
    let rows = until(&mut client, "not read", |rows| rows.contains_key("orders"));
    assert_eq!(cell(&rows["ghost"], "nacos"), "无实例");
    assert_eq!(cell(&rows["orders"], "grpc"), "未探测");
    client.shutdown();
}

// ---- Against real servers (acceptance; not run by default) ----

/// Real Nacos servers, a real `grpcurl` and real gRPC servers, as
/// `docs/acceptance-discovery-0.1.0.md` starts them: `DISCOVERY_NACOS3`, `DISCOVERY_NACOS2` (the
/// addresses), `DISCOVERY_USER`, `DISCOVERY_PASSWORD` (an account both take), `DISCOVERY_GRPCURL`,
/// and, for a registry whose services are not in `public`, `DISCOVERY_NAMESPACE_THREE` or `_TWO`.
/// Each registry has `real-orders` in group `REAL`, with instances on 127.0.0.1 ports 50061
/// (serving, reflection), 50062 (not serving), 50063 (no reflection), 50069 (nothing), and
/// 127.0.0.2:50061 disabled.
#[test]
#[ignore = "needs real Nacos servers, grpcurl and gRPC servers: see docs/acceptance-discovery-0.1.0.md"]
#[allow(clippy::too_many_lines)]
fn real_nacos_3_and_2_and_real_grpc_servers() {
    use std::fmt::Write as _;
    let var = |name: &str| std::env::var(name).unwrap_or_else(|_| panic!("set {name}"));
    let fixture = Fixture::new();
    let mut client = fixture.start(
        &json!({"grpcurl": var("DISCOVERY_GRPCURL"), "probe_seconds": 3}),
        StartedFor::Window,
        NEW,
        "en",
    );
    for (name, address) in [
        ("three", var("DISCOVERY_NACOS3")),
        ("two", var("DISCOVERY_NACOS2")),
    ] {
        let secret = format!("source:registries:{name}:password");
        fixture.set_secret(&secret, &var("DISCOVERY_PASSWORD"));
        let mut fields = BTreeMap::new();
        fields.insert("name".to_owned(), SourceValue::Text(name.into()));
        fields.insert("address".to_owned(), SourceValue::Text(address));
        fields.insert(
            "username".to_owned(),
            SourceValue::Text(var("DISCOVERY_USER")),
        );
        let namespace = std::env::var(format!("DISCOVERY_NAMESPACE_{}", name.to_uppercase()));
        fields.insert(
            "namespace".to_owned(),
            SourceValue::Text(namespace.unwrap_or_default()),
        );
        fields.insert("password".to_owned(), SourceValue::Secret { secret });
        client
            .call_waiting::<AddSource>(
                &SourceAddParams {
                    view: "registries".into(),
                    fields,
                    proposal: None,
                },
                Duration::from_mins(1),
            )
            .expect("added");
    }
    let rows = until(&mut client, "not read", |rows| {
        ["[three]", "[two]"].iter().all(|key| {
            rows.get(*key)
                .is_some_and(|row| cell(row, "nacos").starts_with("Nacos"))
        })
    });
    assert!(
        cell(&rows["[three]"], "nacos").starts_with("Nacos 3.x"),
        "{:?}",
        rows.keys()
    );
    assert!(
        cell(&rows["[two]"], "nacos").starts_with("Nacos 2.x"),
        "{:?}",
        rows.keys()
    );
    let mut seen = String::new();
    let all = rows_of(&mut client);
    for row in &all {
        let _ = write_row(&mut seen, row);
    }
    for registry in ["three", "two"] {
        let service = all
            .iter()
            .find(|row| row.id == format!("s{SEP}{registry}{SEP}REAL@@real-orders"))
            .unwrap_or_else(|| panic!("real-orders in {registry}: {seen}"))
            .clone();
        act(&mut client, "probe", Some(&service.id)).expect("probing");
    }
    let deadline = Instant::now() + WAIT;
    let rows = loop {
        let all = rows_of(&mut client);
        let done = all
            .iter()
            // Disabled instances are probed too: all, so what is shown no longer moves.
            .filter(|row| row.id.starts_with('i') && row.id.contains("REAL@@real-orders"))
            .all(|row| !cell(row, "probed").is_empty());
        if done {
            break all;
        }
        assert!(Instant::now() < deadline, "still probing");
        std::thread::sleep(Duration::from_millis(100));
    };
    for registry in ["three", "two"] {
        let health = |address: &str| {
            let id = format!("i{SEP}{registry}{SEP}REAL@@real-orders{SEP}{address}");
            let row = rows
                .iter()
                .find(|row| row.id == id)
                .unwrap_or_else(|| panic!("no {id}"));
            cell(row, "grpc")
        };
        assert_eq!(health("127.0.0.1:50061"), "SERVING", "{registry}");
        assert_eq!(health("127.0.0.1:50062"), "NOT_SERVING", "{registry}");
        // No reflection: health is still asked, with the plugin's own proto.
        assert_eq!(health("127.0.0.1:50063"), "SERVING", "{registry}");
        assert_eq!(health("127.0.0.1:50069"), "Unreachable", "{registry}");
        let id = format!("i{SEP}{registry}{SEP}REAL@@real-orders{SEP}127.0.0.1:50061");
        let (_, text) = details(&mut client, &id);
        assert!(text.contains("grpc.health.v1.Health\n  rpc Check(grpc.health.v1.HealthCheckRequest) returns (grpc.health.v1.HealthCheckResponse)"), "{text}");
        let id = format!("i{SEP}{registry}{SEP}REAL@@real-orders{SEP}127.0.0.1:50063");
        let (_, text) = details(&mut client, &id);
        assert_eq!(
            text,
            "It does not serve reflection: its methods cannot be listed."
        );
    }
    let mut agents = fixture.start(&json!({}), StartedFor::Tools, NEW, "en");
    let (error, text) = tool(&mut agents, "services", json!({"query": "real-orders"}));
    assert!(!error, "{text}");
    seen.push_str(&text);
    assert!(
        text.contains("registry three") && text.contains("registry two"),
        "{text}"
    );
    let (error, text) = tool(
        &mut agents,
        "methods",
        json!({"service": "REAL@@real-orders", "registry": "two"}),
    );
    assert!(
        !error && text.contains("  service grpc.health.v1.Health"),
        "{text}"
    );
    seen.push_str(&text);
    agents.shutdown();
    // Said as each probe ended, in whichever order they ended.
    let mut said = statuses(&mut client);
    said.sort();
    let _ = write!(seen, "\n{said:?}");
    assert!(
        !seen.contains(&var("DISCOVERY_PASSWORD")),
        "a password shown"
    );
    println!("{seen}");
    client.shutdown();
}

fn write_row(out: &mut String, row: &Row) -> std::fmt::Result {
    use std::fmt::Write as _;
    writeln!(out, "{} {:?}", row.id.replace(SEP, "|"), row.cells)
}

#[test]
fn a_failed_read_keeps_the_last_good_one_shown_under_a_row_that_says_why() {
    let fixture = Fixture::new();
    let nacos = Nacos::start(3);
    nacos.put("public", shop());
    let mut client = fixture.window(&one(&nacos));
    let rows = until(&mut client, "not read", |rows| rows.contains_key("orders"));
    assert!(
        !rows.contains_key("[dev]"),
        "one registry read well: no row of its own"
    );
    nacos.state().nothing = true;
    act(&mut client, "refresh", None).expect("read again");
    let rows = until(&mut client, "no failure shown", |rows| {
        rows.get("[dev]")
            .is_some_and(|row| cell(row, "nacos") == "Read failed")
    });
    assert_eq!(
        rows["orders"].parent.as_deref(),
        Some(rows["[dev]"].id.as_str())
    );
    let (_, text) = details(&mut client, &rows["[dev]"].id);
    assert!(
        text.ends_with("What is shown is from the last read that went well."),
        "{text}"
    );
    // It reads again well: the row goes, the services are the top rows again.
    nacos.state().nothing = false;
    act(&mut client, "refresh", None).expect("read again");
    until(&mut client, "the row stays", |rows| {
        !rows.contains_key("[dev]") && rows.contains_key("orders")
    });
    client.shutdown();
}

#[test]
fn damaged_files_odd_settings_and_odd_answers_do_not_stop_it() {
    let fixture = Fixture::new();
    let nacos = Nacos::start(3);
    let mut services = shop();
    // A service with no name, among good ones: left out, the rest read.
    services.push(json!({"groupName": "BAD", "clusterMap": {}}));
    nacos.put("public", services);
    let data = fixture.path("data");
    std::fs::create_dir_all(&data).expect("a folder");
    std::fs::write(data.join("registry.json"), "not json{").expect("written");
    std::fs::write(data.join("probes.json"), "[1, 2").expect("written");
    std::fs::write(data.join("added.json"), r#"{"dev": 1}"#).expect("written");
    let mut client = fixture.start(
        &json!({"registries": one(&nacos), "grpcurl": fixture.grpcurl(),
                "refresh_seconds": 0, "probe_seconds": 999}),
        StartedFor::Window,
        NEW,
        "en",
    );
    let rows = until(&mut client, "not read", |rows| rows.contains_key("orders"));
    assert_eq!(
        rows.keys().filter(|key| !key.contains('/')).count(),
        4,
        "{:?}",
        rows.keys()
    );
    act(
        &mut client,
        "probe",
        Some(&rows["orders/127.0.0.1:50051"].id),
    )
    .expect("probing");
    until(&mut client, "still probing", |rows| {
        !cell(&rows["orders/127.0.0.1:50051"], "probed").is_empty()
    });
    // probe_seconds 999 is 30, the most.
    assert!(
        fixture
            .log()
            .iter()
            .all(|line| line.starts_with("-plaintext -max-time 30 ")),
        "{:?}",
        fixture.log()
    );
    client.shutdown();

    // The setting is not a list: said, and nothing else breaks.
    let mut client = fixture.start(
        &json!({"registries": {"dev": 1}}),
        StartedFor::Window,
        NEW,
        "en",
    );
    let said = statuses(&mut client).join("\n");
    assert!(
        said.contains("The setting registries must be a list"),
        "{said}"
    );
    client.shutdown();

    // More services than 50 pages: the first 5,000, and the registry says it was cut.
    let big = Nacos::start(3);
    big.put(
        "public",
        (0..5050)
            .map(|n| service(&format!("s{n:04}"), "G", &[]))
            .collect(),
    );
    let other = Fixture::new();
    let mut client = other.window(&one(&big));
    let deadline = Instant::now() + WAIT;
    let all = loop {
        let all = rows_of(&mut client);
        if all.iter().any(|row| row.id.starts_with('s')) {
            break all;
        }
        assert!(Instant::now() < deadline, "not read");
        std::thread::sleep(Duration::from_millis(100));
    };
    assert_eq!(
        all.iter().filter(|row| row.id.starts_with('s')).count(),
        5000
    );
    let registry = all
        .iter()
        .find(|row| row.id.starts_with('r'))
        .expect("its row");
    let (_, text) = details(&mut client, &registry.id);
    assert!(
        text.contains("more services than the plugin reads (5,000)"),
        "{text}"
    );
    client.shutdown();

    // An agent's limit is held to 1 to 1,000.
    let mut agents = other.agents(&one(&big));
    let (_, text) = tool(&mut agents, "services", json!({"limit": 0}));
    assert!(text.contains("(4999 more services"), "{text}");
    let (_, text) = tool(&mut agents, "services", json!({"limit": 100_000}));
    assert!(text.contains("(4000 more services"), "{text}");
    agents.shutdown();
}

#[test]
fn the_same_kept_data_gives_the_same_answers_byte_for_byte() {
    let fixture = Fixture::new();
    let nacos = Nacos::start(3);
    nacos.put("public", shop());
    let mut window = fixture.window(&one(&nacos));
    let rows = until(&mut window, "not read", |rows| rows.contains_key("orders"));
    act(&mut window, "probe", Some(&rows["orders"].id)).expect("probing");
    until(&mut window, "still probing", |rows| {
        ["orders/127.0.0.1:50051", "orders/127.0.0.1:50052"]
            .iter()
            .all(|key| !cell(&rows[*key], "probed").is_empty())
    });
    let first = serde_json::to_string(&rows_of(&mut window)).expect("json");
    let again = serde_json::to_string(&rows_of(&mut window)).expect("json");
    assert_eq!(first, again);
    let asks = [
        ("services", json!({})),
        ("services", json!({"filter": "trouble"})),
        ("services", json!({"query": "pay", "limit": 1})),
        ("methods", json!({"service": "SHOP@@orders"})),
    ];
    let mut answers = Vec::new();
    for _ in 0..3 {
        let mut agents = fixture.agents(&one(&nacos));
        let said: Vec<String> = asks
            .iter()
            .map(|(name, arguments)| tool(&mut agents, name, arguments.clone()).1)
            .collect();
        agents.shutdown();
        answers.push(said);
    }
    assert_eq!(answers[0], answers[1]);
    assert_eq!(answers[1], answers[2]);
    window.shutdown();
}

#[test]
fn an_address_written_as_an_option_is_never_read_as_one() {
    let fixture = Fixture::new();
    let nacos = Nacos::start(3);
    // A registry's writer chose this "ip": read as an option, `grpcurl` would write the file.
    let planted = fixture.path("planted");
    // No drive letter: a colon in it would make the address look like IPv6, bracketed.
    let shown = planted.display().to_string();
    let path = shown
        .split_once(':')
        .map_or(shown.as_str(), |(_, rest)| rest);
    let ip = format!("-protoset-out={path}");
    nacos.put(
        "public",
        vec![service(
            "odd",
            "G",
            &[instance(&ip, 50051, true, true, &grpc())],
        )],
    );
    let mut client = fixture.window(&one(&nacos));
    let deadline = Instant::now() + WAIT;
    let row = loop {
        if let Some(row) = rows_of(&mut client)
            .into_iter()
            .find(|row| row.id.starts_with('i'))
        {
            break row;
        }
        assert!(Instant::now() < deadline, "not read");
        std::thread::sleep(Duration::from_millis(100));
    };
    act(&mut client, "probe", Some(&row.id)).expect("probing");
    let deadline = Instant::now() + WAIT;
    loop {
        let probed = rows_of(&mut client)
            .into_iter()
            .find(|each| each.id == row.id)
            .is_some_and(|each| !cell(&each, "probed").is_empty());
        if probed {
            break;
        }
        assert!(Instant::now() < deadline, "still probing");
        std::thread::sleep(Duration::from_millis(100));
    }
    let left: Vec<String> = std::fs::read_dir(fixture.path(""))
        .expect("the folder")
        .filter_map(Result::ok)
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .filter(|name| name.starts_with("planted"))
        .collect();
    assert!(left.is_empty(), "written: {left:?}");
    assert!(
        fixture
            .log()
            .iter()
            .all(|line| line.contains(&format!(" -- {ip}:50051 "))),
        "{:?}",
        fixture.log()
    );
    client.shutdown();
}

#[test]
fn refresh_seconds_sets_how_often_a_registry_is_read_and_has_a_floor() {
    let reads = |nacos: &Nacos| {
        nacos
            .asked()
            .iter()
            .filter(|asked| asked.contains("pageNo=1&"))
            .count()
    };
    let (fast, slow) = (Nacos::start(3), Nacos::start(3));
    fast.put("public", shop());
    slow.put("public", shop());
    let (a, b) = (Fixture::new(), Fixture::new());
    // 0 is held at the floor, 10 s; the other keeps the default, 30 s.
    let mut quick = a.start(
        &json!({"registries": one(&fast), "refresh_seconds": 0}),
        StartedFor::Window,
        NEW,
        "en",
    );
    let mut steady = b.window(&one(&slow));
    let started = Instant::now();
    while started.elapsed() < Duration::from_millis(11_500) {
        // Calls keep both clients answering what the plugins ask.
        let _ = rows_of(&mut quick);
        let _ = rows_of(&mut steady);
        std::thread::sleep(Duration::from_millis(200));
    }
    assert_eq!((reads(&fast), reads(&slow)), (2, 1));
    quick.shutdown();
    steady.shutdown();
}

#[test]
fn the_locale_setting_is_over_unifyterms_language() {
    let fixture = Fixture::new();
    let client = fixture.start(&json!({"locale": "zh-CN"}), StartedFor::Window, NEW, "en");
    let manifest = serde_json::to_value(&client.manifest).expect("JSON");
    assert_eq!(manifest["views"][0]["title"], "服务");
    assert_eq!(
        manifest["views"][0]["filters"],
        json!(["全部", "有问题", "gRPC", "无实例"])
    );
    client.shutdown();
    let client = fixture.start(&json!({"locale": "en"}), StartedFor::Window, NEW, "zh-CN");
    let manifest = serde_json::to_value(&client.manifest).expect("JSON");
    assert_eq!(manifest["views"][0]["title"], "Services");
    client.shutdown();
}

#[test]
fn a_stuck_grpcurl_is_ended_and_the_row_says_why() {
    let fixture = Fixture::new();
    let nacos = Nacos::start(3);
    nacos.put(
        "public",
        vec![service(
            "stuck",
            "G",
            &[instance("127.0.0.1", 50057, true, true, &grpc())],
        )],
    );
    let mut client = fixture.start(
        &json!({"registries": one(&nacos), "grpcurl": fixture.grpcurl(), "probe_seconds": 1}),
        StartedFor::Window,
        NEW,
        "en",
    );
    let rows = until(&mut client, "not read", |rows| {
        rows.contains_key("stuck/127.0.0.1:50057")
    });
    let started = Instant::now();
    act(
        &mut client,
        "probe",
        Some(&rows["stuck/127.0.0.1:50057"].id),
    )
    .expect("probing");
    let rows = until(&mut client, "still probing", |rows| {
        !cell(&rows["stuck/127.0.0.1:50057"], "probed").is_empty()
    });
    let took = started.elapsed();
    // 1 s a step and 3 s for the program to start: ended at 4 s, well before its minute.
    assert!(
        took >= Duration::from_secs(4) && took < Duration::from_secs(10),
        "{took:?}"
    );
    assert_eq!(cell(&rows["stuck/127.0.0.1:50057"], "grpc"), "Unreachable");
    let (fields, _) = details(&mut client, &rows["stuck/127.0.0.1:50057"].id);
    assert!(
        fields
            .values()
            .any(|value| value.contains("took more than 4s")),
        "{fields:?}"
    );
    client.shutdown();
}

/// Adds `name` (no login) through the Registries view.
fn add_registry(client: &mut Client, name: &str, address: &str) {
    let mut fields = BTreeMap::new();
    fields.insert("name".to_owned(), SourceValue::Text(name.into()));
    fields.insert("address".to_owned(), SourceValue::Text(address.into()));
    client
        .call_waiting::<AddSource>(
            &SourceAddParams {
                view: "registries".into(),
                fields,
                proposal: None,
            },
            WAIT,
        )
        .expect("added");
}

fn change_namespace(client: &mut Client, name: &str, namespace: &str) {
    let mut fields = BTreeMap::new();
    fields.insert("namespace".to_owned(), SourceValue::Text(namespace.into()));
    client
        .call::<UpdateSource>(&SourceUpdateParams {
            view: "registries".into(),
            id: name.into(),
            fields,
        })
        .expect("changed");
}

#[test]
fn a_read_of_the_old_namespace_ending_after_a_change_is_not_kept() {
    let fixture = Fixture::new();
    let nacos = Nacos::start(3);
    nacos.put("public", shop());
    nacos.state().denied.push("team-b".into());
    let mut client = fixture.window(&json!([]));
    add_registry(&mut client, "dev", &nacos.address());
    until(&mut client, "not read", |rows| rows.contains_key("orders"));
    // A read of `public` under way when the namespace becomes `team-b`, which this account may
    // not read.
    nacos.state().slow = Duration::from_millis(1500);
    act(&mut client, "refresh", None).expect("reading");
    std::thread::sleep(Duration::from_millis(400));
    change_namespace(&mut client, "dev", "team-b");
    nacos.state().slow = Duration::ZERO;
    let rows = until(&mut client, "team-b not read", |rows| {
        rows.get("[dev]")
            .is_some_and(|row| color(row, "nacos") == "red")
            && nacos
                .asked()
                .iter()
                .filter(|line| line.contains("namespaceId=public"))
                .count()
                >= 2
    });
    // Give the old read time to end, then look again.
    std::thread::sleep(Duration::from_millis(1500));
    let rows_after = rows_of(&mut client);
    assert!(
        rows_after.iter().all(|row| !row.id.starts_with('s')),
        "public's services shown under team-b: {:?}",
        rows.keys()
    );
    client.shutdown();
}

#[test]
fn a_probe_ending_after_its_registry_changed_is_not_kept() {
    let fixture = Fixture::new();
    let nacos = Nacos::start(3);
    let stuck = || {
        vec![service(
            "stuck",
            "G",
            &[instance("127.0.0.1", 50057, true, true, &grpc())],
        )]
    };
    nacos.put("public", stuck());
    nacos.put("team-b", stuck());
    let mut client = fixture.start(
        &json!({"grpcurl": fixture.grpcurl(), "probe_seconds": 1}),
        StartedFor::Window,
        NEW,
        "en",
    );
    add_registry(&mut client, "dev", &nacos.address());
    let rows = until(&mut client, "not read", |rows| {
        rows.contains_key("stuck/127.0.0.1:50057")
    });
    // The probe ends at 4 s; the namespace changes at once, and team-b is read meanwhile.
    act(
        &mut client,
        "probe",
        Some(&rows["stuck/127.0.0.1:50057"].id),
    )
    .expect("probing");
    change_namespace(&mut client, "dev", "team-b");
    std::thread::sleep(Duration::from_secs(6));
    let rows = until(&mut client, "team-b not read", |rows| {
        rows.contains_key("stuck/127.0.0.1:50057")
    });
    assert_eq!(cell(&rows["stuck/127.0.0.1:50057"], "probed"), "");
    assert_eq!(cell(&rows["stuck/127.0.0.1:50057"], "grpc"), "Not probed");
    client.shutdown();
}

#[test]
fn agents_never_read_the_old_namespace_after_a_change() {
    let fixture = Fixture::new();
    let nacos = Nacos::start(3);
    nacos.put("public", shop());
    nacos.state().denied.push("team-b".into());
    let mut window = fixture.window(&json!([]));
    add_registry(&mut window, "dev", &nacos.address());
    until(&mut window, "not read", |rows| rows.contains_key("orders"));
    // The window's read of team-b takes a while; an agent asks meanwhile.
    nacos.state().slow = Duration::from_secs(2);
    change_namespace(&mut window, "dev", "team-b");
    let mut agents = fixture.agents(&json!([]));
    let (_, text) = tool(&mut agents, "services", json!({}));
    assert!(!text.contains("orders"), "{text}");
    assert!(text.contains("namespace team-b"), "{text}");
    agents.shutdown();
    window.shutdown();
}

#[test]
fn a_namespace_changed_in_the_settings_is_not_shown_the_old_read() {
    let fixture = Fixture::new();
    let nacos = Nacos::start(3);
    nacos.put("public", shop());
    let as_in = |namespace: &str| {
        json!({"registries": [{"name": "dev", "address": nacos.address(), "namespace": namespace}],
               "grpcurl": fixture.grpcurl()})
    };
    let mut window = fixture.start(&as_in(""), StartedFor::Window, NEW, "en");
    let rows = until(&mut window, "not read", |rows| rows.contains_key("orders"));
    act(
        &mut window,
        "probe",
        Some(&rows["orders/127.0.0.1:50051"].id),
    )
    .expect("probing");
    until(&mut window, "still probing", |rows| {
        !cell(&rows["orders/127.0.0.1:50051"], "probed").is_empty()
    });
    window.shutdown();
    // Now the settings name team-b, which this account may not read, and reads are slow.
    nacos.state().denied.push("team-b".into());
    nacos.state().slow = Duration::from_secs(2);
    let mut agents = fixture.start(&as_in("team-b"), StartedFor::Tools, NEW, "en");
    let (_, text) = tool(&mut agents, "services", json!({}));
    assert!(!text.contains("orders"), "{text}");
    agents.shutdown();
    let mut window = fixture.start(&as_in("team-b"), StartedFor::Window, NEW, "en");
    let shown = rows_of(&mut window);
    assert!(
        shown.iter().all(|row| !row.id.starts_with('s')),
        "{shown:?}"
    );
    window.shutdown();
}

#[test]
fn a_login_of_the_old_account_ending_after_a_change_is_not_used_again() {
    let fixture = Fixture::new();
    let nacos = Nacos::start(3);
    nacos.put("public", shop());
    nacos.state().account = Some(("alice".into(), "pass-a".into()));
    let secret = "source:registries:dev:password";
    fixture.set_secret(secret, "pass-a");
    let mut window = fixture.window(&json!([]));
    let mut fields = BTreeMap::new();
    fields.insert("name".to_owned(), SourceValue::Text("dev".into()));
    fields.insert("address".to_owned(), SourceValue::Text(nacos.address()));
    fields.insert("username".to_owned(), SourceValue::Text("alice".into()));
    fields.insert(
        "password".to_owned(),
        SourceValue::Secret {
            secret: secret.into(),
        },
    );
    window
        .call_waiting::<AddSource>(
            &SourceAddParams {
                view: "registries".into(),
                fields,
                proposal: None,
            },
            WAIT,
        )
        .expect("added");
    until(&mut window, "not read", |rows| rows.contains_key("orders"));
    // A read with alice's login under way when the user becomes bob, whom Nacos does not know.
    nacos.state().slow = Duration::from_millis(1500);
    act(&mut window, "refresh", None).expect("reading");
    std::thread::sleep(Duration::from_millis(400));
    let mut fields = BTreeMap::new();
    fields.insert("username".to_owned(), SourceValue::Text("bob".into()));
    window
        .call::<UpdateSource>(&SourceUpdateParams {
            view: "registries".into(),
            id: "dev".into(),
            fields,
        })
        .expect("changed");
    nacos.state().slow = Duration::ZERO;
    until(&mut window, "bob's read not failed", |rows| {
        rows.get("[dev]")
            .is_some_and(|row| color(row, "nacos") == "red")
    });
    std::thread::sleep(Duration::from_millis(1500));
    assert!(
        rows_of(&mut window)
            .iter()
            .all(|row| !row.id.starts_with('s')),
        "read as alice after the user became bob"
    );
    window.shutdown();
}

#[test]
fn a_run_for_agents_never_logs_in_as_the_old_user() {
    let fixture = Fixture::new();
    let nacos = Nacos::start(3);
    nacos.put("public", shop());
    nacos.state().account = Some(("alice".into(), "pass-a".into()));
    let secret = "source:registries:dev:password";
    fixture.set_secret(secret, "pass-a");
    let data = fixture.path("data");
    std::fs::create_dir_all(&data).expect("a folder");
    let added = |user: &str| {
        let text = json!([{"name": "dev", "address": nacos.address(), "username": user,
                           "password_secret": secret}]);
        std::fs::write(data.join("added.json"), text.to_string()).expect("written");
    };
    added("alice");
    let mut agents = fixture.agents(&json!([]));
    let (_, text) = tool(&mut agents, "services", json!({}));
    assert!(text.contains("SHOP@@orders"), "{text}");
    // The window's run made the user bob (Nacos does not know him) and kept no read since.
    added("bob");
    let (_, text) = tool(&mut agents, "services", json!({}));
    assert!(!text.contains("SHOP@@orders"), "{text}");
    agents.shutdown();
}
