//! The plugin as UnifyTerm runs it: started and spoken to by UnifyTerm's own client
//! (`unifyterm-plugin`), checking servers made here: HTTP, TLS with certificates of a made-up CA
//! (one ending soon, one ended, one for another name, one of an unknown issuer), a port that
//! refuses, a pretend RDAP registry and a pretend WHOIS. Every name here is made up.

use std::collections::BTreeMap;
use std::io::{BufRead as _, BufReader, Read as _, Write as _};
use std::net::TcpListener;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use rcgen::{BasicConstraints, CertificateParams, DnType, IsCa, Issuer, KeyPair};
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
use serde_json::{Value, json};
use unifyterm_plugin::client::Client;
use unifyterm_plugin::host::Host;
use unifyterm_plugin::types::{
    ActionDone, HostInfo, InitializeParams, Row, RowDetails, StartedFor,
};
use unifyterm_plugin::wire::{
    AddSource, GetRow, GetStats, ListRows, ListSeries, ListSources, Notice, RemoveSource, RunAction,
};
use unifyterm_secrets::{FILE, Keeper, Key};

const WAIT: Duration = Duration::from_secs(20);
const SEP: char = '\u{1f}';
const OWNER: &str = "plugin:checks";
const DAY_MS: i64 = 24 * 60 * 60 * 1000;

fn plugin() -> String {
    env!("CARGO_BIN_EXE_unifyterm-checks").to_owned()
}

fn id(parts: &[&str]) -> String {
    parts.join(&SEP.to_string())
}

fn params<T: serde::de::DeserializeOwned>(value: Value) -> T {
    serde_json::from_value(value).expect("params")
}

fn now() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

// ---- The servers ----

/// What the HTTP server was asked, and whether its failing page fails.
struct Asked {
    lines: Mutex<Vec<(String, String)>>,
    /// Each request's method and path.
    methods: Mutex<Vec<String>>,
    failing: AtomicBool,
}

fn listener() -> (TcpListener, u16) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("a port");
    let port = listener.local_addr().expect("its address").port();
    (listener, port)
}

/// An HTTP server: `/ok`, `/fails` (503 while failing), `/moved` (to `/ok`), `/slow`, `/secret`
/// (200 only with the made-up token), `/dns.json` (IANA's bootstrap, naming `/rdap/` for .com)
/// and `/rdap/domain/<name>`.
fn http_server(asked: Arc<Asked>) -> u16 {
    let (listener, port) = listener();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { return };
            let asked = Arc::clone(&asked);
            std::thread::spawn(move || {
                let mut reader = BufReader::new(stream.try_clone().expect("a stream"));
                let mut first = String::new();
                if reader.read_line(&mut first).is_err() {
                    return;
                }
                let mut authorization = String::new();
                loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line).is_err() || line.trim_end().is_empty() {
                        break;
                    }
                    if let Some((name, value)) = line.trim_end().split_once(": ")
                        && name.eq_ignore_ascii_case("authorization")
                    {
                        value.clone_into(&mut authorization);
                    }
                }
                let path = first
                    .split_whitespace()
                    .nth(1)
                    .unwrap_or_default()
                    .to_owned();
                asked.methods.lock().expect("asked").push(
                    first
                        .split_whitespace()
                        .take(2)
                        .collect::<Vec<_>>()
                        .join(" "),
                );
                asked
                    .lines
                    .lock()
                    .expect("asked")
                    .push((path.clone(), authorization.clone()));
                let ends = chrono::DateTime::from_timestamp_millis(now() + 20 * DAY_MS)
                    .expect("a time")
                    .format("%Y-%m-%dT%H:%M:%SZ")
                    .to_string();
                let (status, extra, body) = match path.as_str() {
                    "/ok" => ("200 OK", String::new(), "all good".to_owned()),
                    "/fails" if asked.failing.load(Ordering::SeqCst) => {
                        ("503 Service Unavailable", String::new(), "down for a made-up reason".to_owned())
                    }
                    "/fails" => ("200 OK", String::new(), "fine again".to_owned()),
                    "/moved" => ("301 Moved Permanently", format!("location: http://127.0.0.1:{port}/ok\r\n"), String::new()),
                    "/slow" => {
                        std::thread::sleep(Duration::from_millis(1500));
                        ("200 OK", String::new(), "slowly".to_owned())
                    }
                    "/secret" if authorization == "Bearer made-up-token" => ("200 OK", String::new(), "in".to_owned()),
                    "/secret" => ("401 Unauthorized", String::new(), String::new()),
                    "/dns.json" => ("200 OK", String::new(), json!({"version": "1.0", "services": [
                        [["com", "net"], [format!("http://127.0.0.1:{port}/rdap/")]]]}).to_string()),
                    "/rdap/domain/made-up-shop.com" => ("200 OK", String::new(), json!({
                        "objectClassName": "domain", "ldhName": "MADE-UP-SHOP.COM",
                        "status": ["client transfer prohibited"],
                        "events": [{"eventAction": "registration", "eventDate": "2019-08-13T04:00:00Z"},
                                   {"eventAction": "expiration", "eventDate": ends}],
                        "nameservers": [{"ldhName": "NS1.MADE-UP-DNS.NET"}],
                        "entities": [{"roles": ["registrar"], "vcardArray": ["vcard", [["fn", {}, "text", "Made Up Registrar, Inc."]]]}]
                    }).to_string()),
                    _ => ("404 Not Found", String::new(), String::new()),
                };
                let _ = write!(
                    stream,
                    "HTTP/1.1 {status}\r\ncontent-type: text/plain\r\ncontent-length: {}\r\n{extra}connection: close\r\n\r\n{body}",
                    body.len()
                );
            });
        }
    });
    port
}

/// A pretend WHOIS: the root names itself for .cn; it knows made-up-shop.cn.
fn whois_server() -> u16 {
    let (listener, port) = listener();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { return };
            let mut query = String::new();
            let _ = BufReader::new(stream.try_clone().expect("a stream")).read_line(&mut query);
            let answer = match query.trim() {
                "cn" => format!("% IANA WHOIS server\n\ndomain:       CN\norganisation: Made Up Network Information Center\nwhois:        127.0.0.1:{port}\n"),
                "made-up-shop.cn" => "Domain Name: made-up-shop.cn\nROID: 20190317s10001s00000000-cn\nDomain Status: ok\nRegistrant: Made Up\nSponsoring Registrar: Made Up Registrar Co., Ltd.\nName Server: ns1.made-up-dns.cn\nRegistration Time: 2019-03-17 12:48:36\nExpiration Time: 2031-03-17 12:48:36\nDNSSEC: unsigned\n".to_owned(),
                _ => "No matching record.\n".to_owned(),
            };
            let _ = stream.write_all(answer.as_bytes());
        }
    });
    port
}

/// The made-up CA and its certificates.
struct Pki {
    ca_pem: String,
    ca_der: CertificateDer<'static>,
    issuer: Issuer<'static, KeyPair>,
}

impl Pki {
    fn new() -> Self {
        let key = KeyPair::generate_for(&rcgen::PKCS_ECDSA_P256_SHA256).expect("a key");
        let mut params = CertificateParams::new(Vec::<String>::new()).expect("params");
        params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
        params
            .distinguished_name
            .push(DnType::CommonName, "Made Up Test CA");
        let ca = params.self_signed(&key).expect("the CA");
        Self {
            ca_pem: ca.pem(),
            ca_der: ca.der().clone(),
            issuer: Issuer::new(params, key),
        }
    }

    /// A certificate for `name`, from `days_from` to `days_to` days from now; `own`: signed by
    /// itself (an issuer no one knows).
    fn certificate(
        &self,
        name: &str,
        days_from: i64,
        days_to: i64,
        own: bool,
    ) -> (Vec<CertificateDer<'static>>, PrivateKeyDer<'static>) {
        let key = KeyPair::generate_for(&rcgen::PKCS_ECDSA_P256_SHA256).expect("a key");
        let mut params = CertificateParams::new(vec![name.to_owned()]).expect("params");
        params.distinguished_name.push(DnType::CommonName, name);
        params.not_before = time::OffsetDateTime::now_utc() + time::Duration::days(days_from);
        params.not_after = time::OffsetDateTime::now_utc() + time::Duration::days(days_to);
        let (cert, chain) = if own {
            let cert = params.self_signed(&key).expect("signed");
            (cert, Vec::new())
        } else {
            let cert = params.signed_by(&key, &self.issuer).expect("signed");
            (cert, vec![self.ca_der.clone()])
        };
        let mut all = vec![cert.der().clone()];
        all.extend(chain);
        (
            all,
            PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(key.serialize_der())),
        )
    }
}

/// The tests' servers listen on 127.0.0.1 alone, and name it so: `localhost` may be tried at
/// `::1` first, which Windows takes two seconds to refuse.
///
/// A TLS server with `chain`; after the handshake it answers an HTTP request with 200.
fn tls_server(chain: Vec<CertificateDer<'static>>, key: PrivateKeyDer<'static>) -> u16 {
    let config = rustls::ServerConfig::builder_with_provider(Arc::new(
        rustls::crypto::ring::default_provider(),
    ))
    .with_safe_default_protocol_versions()
    .expect("versions")
    .with_no_client_auth()
    .with_single_cert(chain, key)
    .expect("a server config");
    let config = Arc::new(config);
    let (listener, port) = listener();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { return };
            let config = Arc::clone(&config);
            std::thread::spawn(move || {
                let _ = stream.set_read_timeout(Some(Duration::from_secs(3)));
                let Ok(mut connection) = rustls::ServerConnection::new(config) else {
                    return;
                };
                let mut tls = rustls::Stream::new(&mut connection, &mut stream);
                let mut buffer = [0u8; 1024];
                if matches!(tls.read(&mut buffer), Ok(read) if read > 0) {
                    let _ = tls.write_all(
                        b"HTTP/1.1 200 OK\r\ncontent-length: 2\r\nconnection: close\r\n\r\nok",
                    );
                    let _ = tls.flush();
                }
            });
        }
    });
    port
}

struct Fixture {
    folder: tempfile::TempDir,
    asked: Arc<Asked>,
    http: u16,
    whois: u16,
    tls: BTreeMap<&'static str, u16>,
    refused: u16,
    open: TcpListener,
}

impl Fixture {
    fn new() -> Self {
        let folder = tempfile::tempdir().expect("a folder");
        let asked = Arc::new(Asked {
            lines: Mutex::new(Vec::new()),
            methods: Mutex::new(Vec::new()),
            failing: AtomicBool::new(true),
        });
        let http = http_server(Arc::clone(&asked));
        let pki = Pki::new();
        std::fs::write(folder.path().join("ca.pem"), &pki.ca_pem).expect("the CA written");
        let mut tls = BTreeMap::new();
        for (name, host, from, to, own) in [
            ("soon", "127.0.0.1", -10, 20, false),
            ("ended", "127.0.0.1", -40, -3, false),
            ("other", "other.test", -10, 200, false),
            ("own", "127.0.0.1", -10, 200, true),
        ] {
            let (chain, key) = pki.certificate(host, from, to, own);
            tls.insert(name, tls_server(chain, key));
        }
        let (refused, port) = listener();
        drop(refused);
        let (open, _) = listener();
        Self {
            folder,
            asked,
            http,
            whois: whois_server(),
            tls,
            refused: port,
            open,
        }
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

    fn url(&self, path: &str) -> String {
        format!("http://127.0.0.1:{}{path}", self.http)
    }

    fn tls(&self, name: &str) -> String {
        format!("127.0.0.1:{}", self.tls[name])
    }

    fn settings(&self, checks: &Value) -> Value {
        json!({"checks": checks,
               "ca_file": self.folder.path().join("ca.pem"),
               "rdap_bootstrap": self.url("/dns.json"),
               "whois_server": format!("127.0.0.1:{}", self.whois),
               "slow_ms": 1000})
    }

    fn start(&self, started_for: StartedFor, settings: Value, locale: &str) -> Client {
        self.start_as(&[plugin()], started_for, settings, locale)
    }

    fn start_as(
        &self,
        command: &[String],
        started_for: StartedFor,
        settings: Value,
        locale: &str,
    ) -> Client {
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
            proxy: None,
            locale: locale.into(),
            started_for,
        };
        let host = Host::new("checks", Some(self.keeper()));
        let (client, left_out) = Client::start(command, &params, host).expect("started");
        assert!(
            left_out.is_empty(),
            "UnifyTerm leaves nothing out: {left_out:?}"
        );
        client
    }
}

fn list(
    client: &mut Client,
    view: &str,
    filter: Option<&str>,
) -> (Vec<Row>, BTreeMap<String, u64>) {
    let listed = client
        .call::<ListRows>(&params(json!({"view": view, "filter": filter})))
        .expect("rows");
    (listed.rows, listed.counts)
}

/// The view's rows once `done` holds of them (the checks run in the background).
fn rows_when(client: &mut Client, view: &str, done: impl Fn(&[Row]) -> bool) -> Vec<Row> {
    let until = Instant::now() + WAIT;
    loop {
        let (rows, _) = list(client, view, None);
        if done(&rows) {
            return rows;
        }
        assert!(
            Instant::now() < until,
            "{view}: never so: {:#?}",
            rows.iter()
                .map(|row| (&row.id, &row.cells))
                .collect::<Vec<_>>()
        );
        std::thread::sleep(Duration::from_millis(100));
    }
}

fn cell(rows: &[Row], id: &str, column: &str) -> Value {
    rows.iter()
        .find(|row| row.id == id)
        .unwrap_or_else(|| panic!("no row {id:?}"))
        .cells
        .get(column)
        .cloned()
        .unwrap_or(Value::Null)
}

fn state(rows: &[Row], name: &str) -> String {
    let state = cell(rows, &id(&["c", name]), "state");
    state["text"]
        .as_str()
        .or_else(|| state.as_str())
        .unwrap_or_default()
        .to_owned()
}

fn checked(rows: &[Row], names: &[&str]) -> bool {
    names.iter().all(|name| {
        rows.iter()
            .find(|row| row.id == id(&["c", name]))
            .is_some_and(|row| row.cells.contains_key("checked"))
    })
}

#[allow(clippy::needless_pass_by_value)]
fn act(
    client: &mut Client,
    view: &str,
    action: &str,
    item: Option<&str>,
    items: Option<Vec<String>>,
) -> anyhow::Result<ActionDone> {
    client.call::<RunAction>(&params(
        json!({"action": action, "view": view, "item": item, "items": items, "form": {}}),
    ))
}

fn details(client: &mut Client, view: &str, id: &str) -> RowDetails {
    client
        .call::<GetRow>(&params(json!({"view": view, "id": id})))
        .expect("details")
}

fn field(details: &RowDetails, label: &str) -> String {
    let value = serde_json::to_value(details).expect("JSON");
    value["fields"]
        .as_array()
        .and_then(|fields| fields.iter().find(|field| field["label"] == label))
        .and_then(|field| field["value"].as_str())
        .unwrap_or_default()
        .to_owned()
}

/// The notices given until `count` came, or the wait ended.
fn notices(client: &mut Client, count: usize) -> (Vec<String>, Vec<u32>) {
    let mut told = Vec::new();
    let mut badges = Vec::new();
    let until = Instant::now() + WAIT;
    while told.len() < count && Instant::now() < until {
        for notice in client.notices(Duration::from_millis(100)) {
            match notice {
                Notice::Notify(notify) => told.push(format!("{} | {}", notify.title, notify.body)),
                Notice::Badge(badge) if badge.view == "checks" => badges.push(badge.count),
                _ => {}
            }
        }
    }
    (told, badges)
}

#[test]
fn the_manifest_s_keys_are_free_and_its_views_are_as_designed() {
    let fixture = Fixture::new();
    let client = fixture.start(StartedFor::Window, fixture.settings(&json!([])), "en");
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
    assert_eq!(views, ["list", "checks", "certificates", "domains"]);
    for view in &manifest["views"].as_array().expect("views")[1..] {
        assert_eq!(view["agents"], "read", "{}", view["id"]);
    }
    client.shutdown();
}

#[test]
#[allow(clippy::too_many_lines)]
fn http_and_tcp_checks_say_up_down_and_slow() {
    let fixture = Fixture::new();
    fixture
        .keeper()
        .open()
        .expect("open")
        .set(OWNER, "token", "Authorization: Bearer made-up-token")
        .expect("kept");
    let checks = json!([
        {"name": "home", "group": "shop", "target": fixture.url("/ok"), "contains": "good"},
        {"name": "wrong text", "group": "shop", "target": fixture.url("/ok"), "contains": "bad"},
        {"name": "moved", "target": fixture.url("/moved")},
        {"name": "slow", "target": fixture.url("/slow")},
        {"name": "api", "target": fixture.url("/fails"), "every": 10},
        {"name": "port", "kind": "tcp", "target": format!("127.0.0.1:{}", fixture.open.local_addr().expect("open").port())},
        {"name": "closed port", "kind": "tcp", "target": format!("127.0.0.1:{}", fixture.refused)}
    ]);
    let mut client = fixture.start(StartedFor::Window, fixture.settings(&checks), "en");
    let rows = rows_when(&mut client, "checks", |rows| {
        checked(
            rows,
            &[
                "home",
                "wrong text",
                "moved",
                "slow",
                "api",
                "port",
                "closed port",
            ],
        )
    });
    assert_eq!(rows[0].id, id(&["g", "shop"]), "the group first");
    assert_eq!(rows[0].cells["state"], "1/2 up");
    assert_eq!(rows[1].parent.as_deref(), Some(rows[0].id.as_str()));
    assert_eq!(state(&rows, "home"), "up");
    assert_eq!(cell(&rows, &id(&["c", "home"]), "code"), 200);
    assert_eq!(state(&rows, "wrong text"), "down");
    assert_eq!(state(&rows, "moved"), "up");
    assert_eq!(state(&rows, "slow"), "slow");
    assert_eq!(state(&rows, "api"), "down");
    assert_eq!(state(&rows, "port"), "up");
    assert_eq!(state(&rows, "closed port"), "down");
    let (_, counts) = list(&mut client, "checks", None);
    assert_eq!(
        (
            counts["All"],
            counts["Trouble"],
            counts["Down"],
            counts["Expiring"]
        ),
        (7, 4, 3, 0)
    );
    let (down, _) = list(&mut client, "checks", Some("Down"));
    let ids: Vec<&str> = down.iter().map(|row| row.id.as_str()).collect();
    assert_eq!(
        ids,
        [
            id(&["g", "shop"]),
            id(&["c", "wrong text"]),
            id(&["c", "api"]),
            id(&["c", "closed port"])
        ],
        "a group above the checks it keeps; the checks in none after"
    );

    let moved = details(&mut client, "checks", &id(&["c", "moved"]));
    assert_eq!(field(&moved, "Redirects"), "1");
    assert_eq!(field(&moved, "Final URL"), fixture.url("/ok"));
    let wrong = details(&mut client, "checks", &id(&["c", "wrong text"]));
    assert_eq!(field(&wrong, "Error"), "the body does not hold \"bad\"");
    let api = details(&mut client, "checks", &id(&["c", "api"]));
    assert_eq!(field(&api, "Error"), "status 503 is not 200-399");
    assert_eq!(field(&api, "Answer"), "503 Service Unavailable");

    // Down a second time: told; up again: told; the tab's count follows.
    act(
        &mut client,
        "checks",
        "check_now",
        Some(&id(&["c", "api"])),
        None,
    )
    .expect("checked");
    let (told, badges) = notices(&mut client, 1);
    assert_eq!(told, ["api is down | status 503 is not 200-399"]);
    assert!(badges.contains(&3), "{badges:?}");
    fixture.asked.failing.store(false, Ordering::SeqCst);
    let done = act(
        &mut client,
        "checks",
        "check_now",
        None,
        Some(vec![id(&["c", "api"]), id(&["g", "shop"])]),
    )
    .expect("checked");
    assert_eq!(done.note.as_deref(), Some("Checking 3"));
    let (mut told, _) = notices(&mut client, 2);
    told.sort();
    assert_eq!(told.len(), 2, "{told:?}");
    assert!(told[0].starts_with("api is up again | after "), "{told:?}");
    assert_eq!(
        told[1], "wrong text is down | the body does not hold \"bad\"",
        "its group's second run"
    );
    let api = details(&mut client, "checks", &id(&["c", "api"]));
    assert!(
        api.text.contains("Changes\n")
            && api.text.contains("down at ")
            && api.text.contains("up at "),
        "{}",
        api.text
    );

    let stats = client
        .call::<GetStats>(&params(json!({"view": "checks"})))
        .expect("stats");
    let stats = serde_json::to_value(&stats).expect("JSON");
    let values: Vec<i64> = stats["stats"]
        .as_array()
        .expect("stats")
        .iter()
        .map(|stat| stat["value"].as_i64().unwrap_or(-1))
        .collect();
    assert_eq!(values, [7, 4, 2, 0], "checks, up, down, expiring");

    // The chart of the cursor's check: its times, and where it went down and up.
    let series = client
        .call::<ListSeries>(&params(
            json!({"view": "checks", "item": id(&["c", "api"])}),
        ))
        .expect("series");
    let series = serde_json::to_value(&series).expect("JSON");
    assert_eq!(
        series["series"][0]["points"].as_array().map(Vec::len),
        Some(1),
        "one up run: {series}"
    );
    let marks: Vec<&str> = series["marks"]
        .as_array()
        .expect("marks")
        .iter()
        .filter_map(|mark| mark["text"].as_str())
        .collect();
    assert_eq!(marks, ["down", "up"], "down at its first run, then up");
    client.shutdown();
}

#[test]
fn certificates_are_read_and_judged_with_their_chain() {
    let fixture = Fixture::new();
    let checks = json!([
        {"name": "soon", "kind": "tls", "target": fixture.tls("soon")},
        {"name": "ended", "kind": "tls", "target": fixture.tls("ended")},
        {"name": "other name", "kind": "tls", "target": fixture.tls("other")},
        {"name": "own", "kind": "tls", "target": fixture.tls("own")},
        {"name": "own but fine", "kind": "tls", "target": fixture.tls("own"), "insecure": true},
        {"name": "web", "target": format!("https://127.0.0.1:{}/", fixture.tls["soon"])}
    ]);
    let mut client = fixture.start(StartedFor::Window, fixture.settings(&checks), "en");
    let rows = rows_when(&mut client, "checks", |rows| {
        checked(
            rows,
            &["soon", "ended", "other name", "own", "own but fine", "web"],
        )
    });
    assert_eq!(state(&rows, "soon"), "up");
    assert_eq!(
        cell(&rows, &id(&["c", "soon"]), "cert"),
        json!({"text": "19", "color": "yellow"})
    );
    assert_eq!(
        state(&rows, "web"),
        "up",
        "an https check trusts the same CA"
    );
    assert_eq!(state(&rows, "ended"), "down");
    assert_eq!(state(&rows, "other name"), "down");
    assert_eq!(state(&rows, "own"), "down");
    assert_eq!(state(&rows, "own but fine"), "up");
    assert_eq!(
        cell(&rows, &id(&["c", "own but fine"]), "cert")["color"],
        "red",
        "up, but not trusted"
    );
    let ended = details(&mut client, "checks", &id(&["c", "ended"]));
    assert_eq!(field(&ended, "Error"), "certificate not trusted: expired");
    let other = details(&mut client, "checks", &id(&["c", "other name"]));
    assert_eq!(
        field(&other, "Error"),
        "certificate not trusted: it does not cover this name"
    );
    let own = details(&mut client, "checks", &id(&["c", "own"]));
    assert_eq!(
        field(&own, "Error"),
        "certificate not trusted: unknown issuer"
    );

    let (certificates, counts) = list(&mut client, "certificates", None);
    assert_eq!(
        (counts["All"], counts["Expiring"], counts["Not trusted"]),
        (4, 2, 3)
    );
    let soon = id(&["h", &fixture.tls("soon")]);
    let chain: Vec<&Row> = certificates
        .iter()
        .filter(|row| row.parent.as_deref() == Some(soon.as_str()))
        .collect();
    assert_eq!(chain.len(), 2, "the leaf and the CA, as served");
    assert_eq!(chain[0].cells["name"], "127.0.0.1");
    assert_eq!(chain[1].cells["name"], "Made Up Test CA");
    assert_eq!(chain[0].cells["key"], "EC 256");
    let leaf = details(&mut client, "certificates", &chain[0].id);
    assert_eq!(field(&leaf, "Names it covers"), "127.0.0.1");
    assert_eq!(field(&leaf, "Issuer"), "Made Up Test CA");
    assert_eq!(field(&leaf, "SHA-256").len(), 95);

    // The certificate's days left: told once.
    // Sorted on both sides: the ports, picked by the system, order the two lines.
    let (mut told, _) = notices(&mut client, 2);
    told.sort();
    let mut expected = [
        format!(
            "The certificate of {} ends in 19 days | ",
            fixture.tls("soon")
        ),
        format!("The certificate of {} has ended | ", fixture.tls("ended")),
    ];
    expected.sort();
    assert_eq!(told, expected);
    act(&mut client, "checks", "check_all", None, None).expect("checked");
    let (mut again, _) = notices(&mut client, 3);
    again.sort();
    assert_eq!(
        again,
        [
            "ended is down | certificate not trusted: expired",
            "other name is down | certificate not trusted: it does not cover this name",
            "own is down | certificate not trusted: unknown issuer"
        ],
        "down twice in a row; the certificates' days not told again"
    );
    client.shutdown();
}

#[test]
fn domains_are_read_from_rdap_and_whois() {
    let fixture = Fixture::new();
    let checks = json!([
        {"name": "shop domain", "kind": "domain", "target": "www.made-up-shop.com"},
        {"name": "cn domain", "kind": "domain", "target": "made-up-shop.cn"}
    ]);
    let mut client = fixture.start(StartedFor::Window, fixture.settings(&checks), "en");
    let rows = rows_when(&mut client, "domains", |rows| {
        rows.len() == 2 && rows.iter().all(|row| row.cells.contains_key("days"))
    });
    let com = id(&["d", "made-up-shop.com"]);
    let cn = id(&["d", "made-up-shop.cn"]);
    assert_eq!(cell(&rows, &com, "from"), "RDAP");
    assert_eq!(cell(&rows, &com, "registrar"), "Made Up Registrar, Inc.");
    assert_eq!(cell(&rows, &com, "days")["color"], "yellow");
    assert_eq!(cell(&rows, &cn, "from"), "WHOIS");
    assert_eq!(cell(&rows, &cn, "ends"), "2031-03-17");
    let (_, counts) = list(&mut client, "domains", None);
    assert_eq!(
        (counts["All"], counts["Expiring"], counts["Unknown"]),
        (2, 1, 0)
    );
    let shown = details(&mut client, "domains", &cn);
    assert_eq!(field(&shown, "Registrar"), "Made Up Registrar Co., Ltd.");
    assert!(
        shown.text.contains("Expiration Time: 2031-03-17 12:48:36"),
        "{}",
        shown.text
    );
    let checks = rows_when(&mut client, "checks", |rows| {
        checked(rows, &["shop domain", "cn domain"])
    });
    assert_eq!(state(&checks, "shop domain"), "up");
    assert_eq!(
        cell(&checks, &id(&["c", "shop domain"]), "domain")["color"],
        "yellow"
    );
    let (told, _) = notices(&mut client, 1);
    assert_eq!(told.len(), 1);
    assert!(
        told[0].starts_with("made-up-shop.com ends in 19 days")
            || told[0].starts_with("made-up-shop.com ends in 20 days"),
        "{told:?}"
    );
    let done = act(&mut client, "domains", "read_domains", None, None).expect("read");
    assert_eq!(done.note.as_deref(), Some("Reading 2 domains"));
    client.shutdown();
}

#[test]
#[allow(clippy::too_many_lines)]
fn a_check_added_is_checked_once_and_keeps_only_its_secret_s_name() {
    let fixture = Fixture::new();
    fixture
        .keeper()
        .open()
        .expect("open")
        .set(OWNER, "token", "Authorization: Bearer made-up-token")
        .expect("kept");
    let settings = fixture.settings(&json!([{"name": "named", "target": fixture.url("/ok")}]));
    let mut client = fixture.start(StartedFor::Window, settings.clone(), "en");
    for (fields, said) in [
        (
            json!({"name": "x", "kind": "http", "target": "example.com"}),
            "An http check's target is a URL",
        ),
        (
            json!({"name": "x", "kind": "tcp", "target": "example.com"}),
            "The target is host:port",
        ),
        (
            json!({"name": "x", "kind": "http", "target": fixture.url("/ok"), "expect": "2xx"}),
            "The expected status 2xx",
        ),
        (
            json!({"name": "x", "kind": "http", "target": fixture.url("/ok"), "every": "often"}),
            "Every (seconds) is a number",
        ),
        (
            json!({"name": "named", "kind": "http", "target": fixture.url("/ok")}),
            "A check of that name is there already",
        ),
    ] {
        let refused = client
            .call::<AddSource>(&params(json!({"view": "list", "fields": fields})))
            .expect_err("refused");
        assert!(refused.to_string().contains(said), "{refused}");
    }
    let added = client
        .call::<AddSource>(&params(json!({"view": "list", "fields": {
            "name": "private", "kind": "http", "target": fixture.url("/secret"), "header": {"secret": "token"}}})))
        .expect("added");
    assert_eq!(added.id, "private");
    let note = serde_json::to_value(&added).expect("JSON")["note"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    assert_eq!(note, "Added: up");
    let sent = fixture
        .asked
        .lines
        .lock()
        .expect("asked")
        .iter()
        .any(|(path, auth)| path == "/secret" && auth == "Bearer made-up-token");
    assert!(sent, "the header was sent");
    let kept = std::fs::read_to_string(fixture.data().join("checks.json")).expect("kept");
    assert!(
        kept.contains("\"token\"") && !kept.contains("made-up-token"),
        "{kept}"
    );
    let down = client
        .call::<AddSource>(&params(json!({"view": "list", "fields": {
            "name": "no token", "kind": "http", "target": fixture.url("/secret")}})))
        .expect("added though down");
    assert_eq!(
        serde_json::to_value(&down).expect("JSON")["note"],
        "Added: down"
    );
    let listed = client
        .call::<ListSources>(&params(json!({"view": "list"})))
        .expect("listed");
    assert_eq!(listed.sources.len(), 3);
    let refused = client
        .call::<RemoveSource>(&params(json!({"view": "list", "id": "named"})))
        .expect_err("in the settings");
    assert!(refused.to_string().contains("in the settings"), "{refused}");
    client
        .call::<RemoveSource>(&params(json!({"view": "list", "id": "no token"})))
        .expect("removed");
    client.shutdown();

    // Again: what was kept is shown at once, to the window and to agents.
    let history =
        std::fs::read_to_string(fixture.data().join("history.json")).expect("history kept");
    assert!(
        history.contains("\"private\"") && !history.contains("\"no token\""),
        "{history}"
    );
    let asked_before = fixture.asked.lines.lock().expect("asked").len();
    let mut agents = fixture.start(StartedFor::Tools, settings, "en");
    let (rows, _) = list(&mut agents, "checks", None);
    assert_eq!(state(&rows, "private"), "up");
    std::thread::sleep(Duration::from_millis(1500));
    assert_eq!(
        fixture.asked.lines.lock().expect("asked").len(),
        asked_before,
        "a run for agents checks nothing itself"
    );
    let refused =
        act(&mut agents, "checks", "check_all", None, None).expect_err("agents only read");
    assert!(
        refused.to_string().contains("Agents only read here"),
        "{refused}"
    );
    agents.shutdown();
}

#[test]
fn the_window_speaks_chinese_when_the_person_does() {
    let fixture = Fixture::new();
    let checks = json!([{"name": "首页", "target": fixture.url("/ok")}]);
    let mut client = fixture.start(StartedFor::Window, fixture.settings(&checks), "zh-CN");
    let manifest = serde_json::to_value(&client.manifest).expect("JSON");
    assert_eq!(manifest["title"], "健康检查");
    let rows = rows_when(&mut client, "checks", |rows| checked(rows, &["首页"]));
    assert_eq!(state(&rows, "首页"), "在线");
    let (_, counts) = list(&mut client, "checks", None);
    assert_eq!(counts.get("全部"), Some(&1));
    client.shutdown();
}

/// A check's method, expected statuses and timeout reach what it does: HEAD is sent as HEAD; a
/// 404 expected is up and one not expected is down; a 1 s timeout against a 1.5 s answer is down,
/// and 10 s is up (slow under `slow_ms` 100).
#[test]
fn method_expect_and_timeout_change_the_outcome() {
    let fixture = Fixture::new();
    let checks = json!([
        {"name": "head", "target": fixture.url("/ok"), "method": "HEAD"},
        {"name": "gone wanted", "target": fixture.url("/missing"), "expect": "404"},
        {"name": "gone", "target": fixture.url("/missing")},
        {"name": "short", "target": fixture.url("/slow"), "timeout": 1},
        {"name": "long", "target": fixture.url("/slow"), "timeout": 10}
    ]);
    let mut settings = fixture.settings(&checks);
    settings["slow_ms"] = json!(100);
    let mut client = fixture.start(StartedFor::Window, settings, "en");
    let rows = rows_when(&mut client, "checks", |rows| {
        checked(rows, &["head", "gone wanted", "gone", "short", "long"])
    });
    assert_eq!(state(&rows, "head"), "up");
    assert_eq!(state(&rows, "gone wanted"), "up", "404 expected");
    assert_eq!(state(&rows, "gone"), "down", "404 not expected");
    assert_eq!(state(&rows, "short"), "down", "1 s is too short");
    assert_eq!(state(&rows, "long"), "slow", "in time, slower than 100 ms");
    let gone = details(&mut client, "checks", &id(&["c", "gone"]));
    assert_eq!(field(&gone, "Error"), "status 404 is not 200-399");
    let methods = fixture.asked.methods.lock().expect("asked").clone();
    assert!(methods.iter().any(|one| one == "HEAD /ok"), "{methods:?}");
    assert!(
        methods.iter().all(|one| one != "GET /ok"),
        "HEAD only: {methods:?}"
    );
    client.shutdown();
}

/// The plugin with `ALL_PROXY` in its environment: what a shell with a proxy hands it.
fn plugin_with_proxy(proxy: &str) -> Vec<String> {
    plugin_with_env("ALL_PROXY", proxy)
}

/// The plugin started with `name` set to `value` in its environment.
fn plugin_with_env(name: &str, value: &str) -> Vec<String> {
    if cfg!(windows) {
        // `set NAME=…&& plugin`: no space before `&&`, or the value would end in one. Each word
        // its own argument (cmd joins them with spaces), so none is quoted around the `&&`.
        let mut command: Vec<String> = ["cmd", "/d", "/c", "set"].map(String::from).into();
        let mut words: Vec<String> = format!("{name}={value}")
            .split(' ')
            .map(str::to_owned)
            .collect();
        if let Some(last) = words.last_mut() {
            last.push_str("&&");
        }
        command.extend(words);
        command.push(plugin());
        command
    } else {
        // By its path: a PATH can hold an `env` that cannot be run (WSL adds Windows' folders).
        vec!["/usr/bin/env".into(), format!("{name}={value}"), plugin()]
    }
}

/// A proxy named by the environment (ureq's default takes it) is not used for this machine: a
/// check of 127.0.0.1 and a domain read through a bootstrap on 127.0.0.1 still answer, with a
/// proxy there that refuses.
#[test]
fn this_machine_is_reached_without_the_environment_s_proxy() {
    let fixture = Fixture::new();
    let checks = json!([
        {"name": "home", "target": fixture.url("/ok")},
        {"name": "shop", "kind": "domain", "target": "made-up-shop.com"}
    ]);
    let refusing = format!("http://127.0.0.1:{}", fixture.refused);
    let mut client = fixture.start_as(
        &plugin_with_proxy(&refusing),
        StartedFor::Window,
        fixture.settings(&checks),
        "en",
    );
    let rows = rows_when(&mut client, "checks", |rows| checked(rows, &["home"]));
    assert_eq!(state(&rows, "home"), "up");
    let domains = rows_when(&mut client, "domains", |rows| {
        rows.iter().any(|row| row.cells.contains_key("from"))
    });
    let com = id(&["d", "made-up-shop.com"]);
    assert_eq!(
        cell(&domains, &com, "registrar"),
        "Made Up Registrar, Inc.",
        "read through the bootstrap on this machine"
    );
    client.shutdown();
}

/// A check's time is the server's: not the roots made ready before (the system's store, read
/// slowly the first time on macOS; here, a `ca_file` of many roots). With 20,000 copies of the
/// CA, an answer from this machine still comes under `slow_ms` 100, plain and through TLS.
#[test]
fn a_check_s_time_leaves_out_the_roots_made_ready_before() {
    let fixture = Fixture::new();
    let many = fixture.folder.path().join("many.pem");
    let ca = std::fs::read_to_string(fixture.folder.path().join("ca.pem")).expect("the CA");
    std::fs::write(&many, ca.repeat(20_000)).expect("written");
    let checks = json!([
        {"name": "home", "target": fixture.url("/ok")},
        {"name": "tls", "kind": "tls", "target": fixture.tls("soon")}
    ]);
    let mut settings = fixture.settings(&checks);
    settings["ca_file"] = json!(many);
    settings["slow_ms"] = json!(100);
    let mut client = fixture.start(StartedFor::Window, settings, "en");
    let rows = rows_when(&mut client, "checks", |rows| {
        checked(rows, &["home", "tls"])
    });
    assert_eq!(state(&rows, "home"), "up");
    assert_eq!(state(&rows, "tls"), "up");
    client.shutdown();
}

/// A check removed while it runs leaves nothing behind: its run's end tells nothing and keeps no
/// history, so a check added again under its name starts clean.
#[test]
fn a_check_removed_while_it_runs_leaves_nothing_behind() {
    let fixture = Fixture::new();
    let mut client = fixture.start(StartedFor::Window, fixture.settings(&json!([])), "en");
    let add = |client: &mut Client, target: String| {
        let added = client
            .call::<AddSource>(&params(json!({"view": "list", "fields": {
                "name": "x", "kind": "http", "target": target, "timeout": "1"}})))
            .expect("added");
        serde_json::to_value(&added).expect("JSON")["note"]
            .as_str()
            .unwrap_or_default()
            .to_owned()
    };
    // Down at its first run (1.5 s against a 1 s timeout); a second down would be told.
    assert_eq!(add(&mut client, fixture.url("/slow")), "Added: down");
    act(
        &mut client,
        "checks",
        "check_now",
        Some(&id(&["c", "x"])),
        None,
    )
    .expect("checking");
    client
        .call::<RemoveSource>(&params(json!({"view": "list", "id": "x"})))
        .expect("removed while it runs");
    // What is told within `long`: none is waited for.
    let told_within = |client: &mut Client, long: Duration| {
        let mut told = Vec::new();
        let until = Instant::now() + long;
        while Instant::now() < until {
            for notice in client.notices(Duration::from_millis(100)) {
                if let Notice::Notify(notify) = notice {
                    told.push(notify.title);
                }
            }
        }
        told
    };
    let told = told_within(&mut client, Duration::from_millis(1800));
    assert_eq!(
        told,
        Vec::<String>::new(),
        "nothing told of a removed check"
    );
    assert_eq!(add(&mut client, fixture.url("/ok")), "Added: up");
    let again = details(&mut client, "checks", &id(&["c", "x"]));
    assert!(!again.text.contains("down at"), "{}", again.text);
    let told = told_within(&mut client, Duration::from_millis(500));
    assert_eq!(
        told,
        Vec::<String>::new(),
        "not \"up again\": it was never down"
    );
    client.shutdown();
}

/// A check taken out of the settings leaves no history behind: started again without it, the
/// plugin keeps only the listed checks' history.
#[test]
fn a_check_taken_out_of_the_settings_leaves_no_history() {
    let fixture = Fixture::new();
    let both = json!([
        {"name": "kept", "target": fixture.url("/ok")},
        {"name": "gone", "target": fixture.url("/ok")}
    ]);
    let mut client = fixture.start(StartedFor::Window, fixture.settings(&both), "en");
    rows_when(&mut client, "checks", |rows| {
        checked(rows, &["kept", "gone"])
    });
    client.shutdown();
    let history = std::fs::read_to_string(fixture.data().join("history.json")).expect("kept");
    assert!(history.contains("\"gone\""), "{history}");

    let one = json!([{"name": "kept", "target": fixture.url("/ok")}]);
    let client = fixture.start(StartedFor::Window, fixture.settings(&one), "en");
    client.shutdown();
    let history = std::fs::read_to_string(fixture.data().join("history.json")).expect("kept");
    assert!(
        history.contains("\"kept\"") && !history.contains("\"gone\""),
        "{history}"
    );
}

/// A run for agents takes `checks.json` as the window does: a check edited by hand into one that
/// cannot run, or under a name the settings hold, is left out of both.
#[test]
fn agents_see_the_checks_the_window_runs() {
    let fixture = Fixture::new();
    let settings = fixture.settings(&json!([{"name": "named", "target": fixture.url("/ok")}]));
    let mut client = fixture.start(StartedFor::Window, settings.clone(), "en");
    client
        .call::<AddSource>(&params(json!({"view": "list", "fields": {
            "name": "added", "kind": "http", "target": fixture.url("/ok")}})))
        .expect("added");
    client.shutdown();
    let path = fixture.data().join("checks.json");
    let mut file: Vec<Value> =
        serde_json::from_str(&std::fs::read_to_string(&path).expect("kept")).expect("JSON");
    let mut unsound = file[0].clone();
    unsound["name"] = json!("by hand");
    unsound["target"] = json!("example.com");
    let mut twice = file[0].clone();
    twice["name"] = json!("named");
    file.extend([unsound, twice]);
    std::fs::write(&path, serde_json::to_string(&file).expect("JSON")).expect("written");

    let names = |client: &mut Client| {
        let (rows, _) = list(client, "checks", None);
        let mut names: Vec<String> = rows
            .iter()
            .filter_map(|row| row.cells["name"].as_str().map(str::to_owned))
            .collect();
        names.sort();
        names
    };
    let mut window = fixture.start(StartedFor::Window, settings.clone(), "en");
    let in_window = names(&mut window);
    window.shutdown();
    let mut agents = fixture.start(StartedFor::Tools, settings, "en");
    let for_agents = names(&mut agents);
    agents.shutdown();
    assert_eq!(in_window, ["added", "named"]);
    assert_eq!(for_agents, in_window);
}

/// A header named by the environment (`header_env` in the settings) is sent; a variable not set
/// is the check's error, in words.
#[test]
fn a_header_from_the_environment_is_sent() {
    let fixture = Fixture::new();
    let checks = json!([
        {"name": "env", "target": fixture.url("/secret"), "header_env": "UT_CHECKS_TEST_HEADER"},
        {"name": "unset", "target": fixture.url("/secret"), "header_env": "UT_CHECKS_TEST_UNSET"}
    ]);
    let command = plugin_with_env(
        "UT_CHECKS_TEST_HEADER",
        "Authorization: Bearer made-up-token",
    );
    let mut client = fixture.start_as(
        &command,
        StartedFor::Window,
        fixture.settings(&checks),
        "en",
    );
    let rows = rows_when(&mut client, "checks", |rows| {
        checked(rows, &["env", "unset"])
    });
    assert_eq!(state(&rows, "env"), "up");
    assert_eq!(state(&rows, "unset"), "down");
    let unset = details(&mut client, "checks", &id(&["c", "unset"]));
    assert_eq!(
        field(&unset, "Error"),
        "The variable UT_CHECKS_TEST_UNSET is not set"
    );
    client.shutdown();
    let sent = fixture
        .asked
        .lines
        .lock()
        .expect("asked")
        .iter()
        .any(|(path, auth)| path == "/secret" && auth == "Bearer made-up-token");
    assert!(sent, "the header was sent");
}

/// Started for the web page beside the window: it says so; it checks what is old when
/// asked and when told to, keeps what it found to itself (`history.json` is the window's); a
/// check it adds is the window's at once, its name refused there; nothing is told.
#[test]
#[allow(clippy::too_many_lines)]
fn a_run_for_the_web_page_checks_when_asked_and_shares_the_list() {
    use ut_testkit::web::{WebRun, methods};
    let fixture = Fixture::new();
    let settings =
        fixture.settings(&json!([{"name": "api", "target": fixture.url("/fails"), "every": 3600}]));
    let mut window = fixture.start(StartedFor::Window, settings.clone(), "en");
    let rows = rows_when(&mut window, "checks", |rows| checked(rows, &["api"]));
    assert_eq!(state(&rows, "api"), "down");
    let mut web = WebRun::start(std::path::Path::new(&plugin()), &fixture.data(), &settings);
    assert_eq!(web.manifest["startedFor"], "web");
    let web_state = |web: &mut WebRun| -> Option<String> {
        let answer = web
            .call("rows/list", &json!({"view": "checks"}))
            .expect("rows");
        let rows: Vec<Row> = serde_json::from_value(answer["rows"].clone()).expect("rows");
        checked(&rows, &["api"]).then(|| state(&rows, "api"))
    };
    let fails_asked = || {
        fixture
            .asked
            .lines
            .lock()
            .expect("asked")
            .iter()
            .filter(|(path, _)| path == "/fails")
            .count()
    };
    let asked_before = fails_asked();
    let until = Instant::now() + WAIT;
    while web_state(&mut web).as_deref() != Some("down") {
        assert!(Instant::now() < until, "checked when asked");
        std::thread::sleep(Duration::from_millis(100));
    }
    assert!(
        fails_asked() > asked_before,
        "the web page's run checked it"
    );

    fixture.asked.failing.store(false, Ordering::SeqCst);
    web.call(
        "action/run",
        &json!({"action": "check_now", "view": "checks", "item": id(&["c", "api"])}),
    )
    .expect("checking on the web page");
    let until = Instant::now() + WAIT;
    while web_state(&mut web).as_deref() != Some("up") {
        assert!(Instant::now() < until, "checked now");
        std::thread::sleep(Duration::from_millis(100));
    }
    // The window writes its history (api down, its own check): the web page's newer check is
    // still shown.
    window
        .call::<AddSource>(&params(json!({"view": "list", "fields": {
            "name": "other", "target": fixture.url("/ok")}})))
        .expect("added in the window");
    assert!(
        std::fs::read_to_string(fixture.data().join("history.json"))
            .expect("the window's history")
            .contains("\"api\"")
    );
    assert_eq!(web_state(&mut web).as_deref(), Some("up"));
    web.call(
        "sources/add",
        &json!({"view": "list", "fields": {"name": "home", "target": fixture.url("/ok")}}),
    )
    .expect("added on the web page");
    let listed = window
        .call::<ListSources>(&params(json!({"view": "list"})))
        .expect("listed");
    let names: Vec<String> = serde_json::to_value(&listed).expect("JSON")["sources"]
        .as_array()
        .expect("sources")
        .iter()
        .map(|one| one["id"].as_str().expect("an id").to_owned())
        .collect();
    assert_eq!(names, ["api", "other", "home"]);
    let taken = window
        .call::<AddSource>(&params(json!({"view": "list", "fields": {
            "name": "home", "target": fixture.url("/ok")}})))
        .expect_err("a name taken on the web page");
    assert!(
        format!("{taken:#}").contains("A check of that name is there already"),
        "{taken:#}"
    );
    assert_eq!(
        methods(&web.notices(Duration::from_secs(1))),
        Vec::<String>::new()
    );
    // The web page's add saved what it keeps, were it to write `history.json`.
    let kept: Value = std::fs::read_to_string(fixture.data().join("history.json"))
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default();
    assert_ne!(
        kept.pointer("/checks/api/points")
            .and_then(Value::as_array)
            .and_then(|points| points.last())
            .map(|point| point["up"].clone()),
        Some(json!(true)),
        "the web page's check stays out of the window's history: {kept}"
    );
    window.shutdown();
}
