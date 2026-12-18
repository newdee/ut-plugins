//! The plugin as UnifyTerm runs it: started and spoken to by UnifyTerm's own client
//! (`unifyterm-plugin`), reading SSH configs written here, probing pretend servers (TCP listeners
//! in this file), and running a pretend `ssh` and `ssh-add` (`examples/fake_ssh.rs`). Every host,
//! address and key here is made up.

use std::collections::BTreeMap;
use std::io::Write as _;
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use unifyterm_plugin::client::{Client, Refused};
use unifyterm_plugin::host::Host;
use unifyterm_plugin::types::{
    ActionDone, ActionRunParams, FormValue, HostInfo, InitializeParams, ItemsListParams, Row,
    RowGetParams, StartedFor, StatsGetParams, ToolCallParams,
};
use unifyterm_plugin::wire::{CallTool, GetRow, GetStats, ListRows, RunAction};

/// The longest a test waits for what the plugin does in the background.
const WAIT: Duration = Duration::from_secs(30);
const NEW: &str = "0.30.0";
const SEP: char = '\u{1f}';
/// A made-up public key, and its fingerprint as OpenSSH 9.5's `ssh-keygen -lf` writes it.
const ED25519: &str = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIDr8F3B6bKqZbJ0B5mJ0cBqyZoW9pKPnNnS1v2u3hR4e test@example\n";
const ED25519_PRINT: &str = "SHA256:KtoUrMgIVBxHbaScBCxJCI4MU058PwUAqhJX2P/pO7I";

fn plugin() -> String {
    env!("CARGO_BIN_EXE_unifyterm-ssh").to_owned()
}

fn fake_ssh() -> String {
    Path::new(env!("CARGO_BIN_EXE_unifyterm-ssh"))
        .parent()
        .expect("its folder")
        .join("examples")
        .join(format!("fake_ssh{}", std::env::consts::EXE_SUFFIX))
        .to_string_lossy()
        .into_owned()
}

// ---- Pretend servers ----

/// A server that writes `answer` to each connection (none: says nothing), and its port.
fn server(answer: Option<&'static [u8]>) -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").expect("a port");
    let port = listener.local_addr().expect("its address").port();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            std::thread::spawn(move || {
                let mut stream = stream;
                if let Some(answer) = answer {
                    let _ = stream.write_all(answer);
                }
                std::thread::sleep(Duration::from_secs(10));
            });
        }
    });
    port
}

/// A port nothing listens on.
fn free_port() -> u16 {
    TcpListener::bind("127.0.0.1:0")
        .expect("a port")
        .local_addr()
        .expect("its address")
        .port()
}

// ---- UnifyTerm ----

struct Fixture {
    folder: tempfile::TempDir,
}

impl Fixture {
    fn new() -> Self {
        let folder = tempfile::tempdir().expect("a folder");
        std::fs::create_dir_all(folder.path().join("ssh")).expect("a folder");
        std::fs::create_dir_all(folder.path().join("logs")).expect("a folder");
        Self { folder }
    }

    fn path(&self, rel: &str) -> PathBuf {
        self.folder.path().join(rel)
    }

    /// Writes a file in the pretend SSH folder.
    fn write(&self, rel: &str, text: &str) {
        let path = self.path("ssh").join(rel);
        std::fs::create_dir_all(path.parent().expect("a folder")).expect("a folder");
        std::fs::write(path, text).expect("written");
    }

    fn log(&self) -> Vec<String> {
        std::fs::read_to_string(self.path("logs").join("ssh.log"))
            .unwrap_or_default()
            .lines()
            .map(str::to_owned)
            .collect()
    }

    fn settings(&self) -> Value {
        let log = self.path("logs").join("ssh.log");
        let log = log.to_string_lossy();
        json!({
            "folder": self.path("ssh").to_string_lossy(),
            "ssh": [fake_ssh(), "--as", "ssh", "--log", log],
            "ssh_add": [fake_ssh(), "--as", "ssh-add", "--log", log,
                        "--agent", self.path("agent.txt").to_string_lossy()],
            "probe_seconds": 2
        })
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
        let (client, left_out) = Client::start(&[plugin()], &params, Host::new("ssh", None))
            .expect("started and greeted");
        assert!(
            left_out.is_empty(),
            "UnifyTerm leaves nothing out: {left_out:?}"
        );
        client
    }

    fn window(&self) -> Client {
        self.start(&self.settings(), StartedFor::Window, NEW, "en")
    }

    fn agents(&self) -> Client {
        self.start(&self.settings(), StartedFor::Tools, NEW, "en")
    }
}

fn rows_of(client: &mut Client, view: &str, filter: Option<&str>, query: Option<&str>) -> Vec<Row> {
    client
        .call::<ListRows>(&ItemsListParams {
            view: view.into(),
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

/// Rows by id.
fn by_id(rows: &[Row]) -> BTreeMap<String, Row> {
    rows.iter()
        .map(|row| (row.id.clone(), row.clone()))
        .collect()
}

fn host_id(alias: &str) -> String {
    format!("h{SEP}{alias}")
}

/// Waits until `done` holds for a view's rows.
fn until(
    client: &mut Client,
    view: &str,
    what: &str,
    done: impl Fn(&BTreeMap<String, Row>) -> bool,
) -> BTreeMap<String, Row> {
    let deadline = Instant::now() + WAIT;
    loop {
        let now = by_id(&rows_of(client, view, None, None));
        if done(&now) {
            return now;
        }
        assert!(Instant::now() < deadline, "{what}: {now:?}");
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn details(client: &mut Client, view: &str, id: &str) -> (BTreeMap<String, String>, String) {
    let row = client
        .call::<GetRow>(&RowGetParams {
            view: view.into(),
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

fn run(
    client: &mut Client,
    view: &str,
    action: &str,
    item: Option<&str>,
    form: Option<&[(&str, &str)]>,
    items: Option<&[&str]>,
) -> anyhow::Result<ActionDone> {
    client.call_waiting::<RunAction>(
        &ActionRunParams {
            action: action.into(),
            view: view.into(),
            item: item.map(str::to_owned),
            message: None,
            compose: None,
            form: form.map(|fields| {
                fields
                    .iter()
                    .map(|(id, value)| ((*id).to_owned(), FormValue::Text((*value).to_owned())))
                    .collect()
            }),
            items: items.map(|items| items.iter().map(|item| (*item).to_owned()).collect()),
        },
        Duration::from_mins(1),
    )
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

/// A config of three files: the main one, and two it includes by a glob.
fn three_files(fixture: &Fixture, up: u16, silent: u16, refused: u16) {
    fixture.write(
        "config",
        &format!(
            "Include config.d/*\n\nHost up\n  HostName 127.0.0.1\n  Port {up}\n  User deploy\n\
             Host silent\n  HostName 127.0.0.1\n  Port {silent}\n\
             Host *\n  ServerAliveInterval 30\n"
        ),
    );
    fixture.write(
        "config.d/work",
        &format!(
            "Host db\n  HostName 127.0.0.1\n  Port {refused}\n  LocalForward 5432 db.internal:5432\n\
             Host inner\n  HostName 10.0.0.9\n  ProxyJump db\n  IdentityFile ~/.ssh/id_test\n"
        ),
    );
    fixture.write("config.d/home", "Host nas\n  HostName nas.invalid\n");
}

// ---- Tests ----

#[test]
fn the_manifest_offers_three_views_and_two_tools_that_only_read() {
    let fixture = Fixture::new();
    let client = fixture.window();
    assert_eq!(
        ut_testkit::taken_in(&client.manifest),
        Vec::<String>::new(),
        "no action's key is taken first"
    );
    let manifest = serde_json::to_value(&client.manifest).expect("JSON");
    let views: Vec<&str> = manifest["views"]
        .as_array()
        .expect("views")
        .iter()
        .map(|view| view["id"].as_str().expect("an id"))
        .collect();
    assert_eq!(views, ["hosts", "tunnels", "keys"]);
    assert_eq!(
        manifest["views"][0]["components"][1],
        json!({"type": "table", "tree": true})
    );
    let tools = manifest["tools"].as_array().expect("tools");
    let names: Vec<&str> = tools
        .iter()
        .map(|tool| tool["name"].as_str().expect("a name"))
        .collect();
    assert_eq!(names, ["hosts", "tunnels"]);
    assert!(tools.iter().all(|tool| tool["readOnly"] == json!(true)));
    let keys: BTreeMap<&str, &str> = manifest["actions"]
        .as_array()
        .expect("actions")
        .iter()
        .map(|action| {
            (
                action["id"].as_str().expect("id"),
                action["key"].as_str().expect("key"),
            )
        })
        .collect();
    assert_eq!(keys["connect"], "c");
    assert_eq!(keys["probe"], "p");
    assert_eq!(keys["quick"], "C");
    assert_eq!(keys["start"], "u");
    // Before 0.25 the table is flat: no numbers and no tree.
    let old = fixture.start(&fixture.settings(), StartedFor::Window, "0.24.0", "en");
    let manifest = serde_json::to_value(&old.manifest).expect("JSON");
    assert!(manifest["views"][0].get("components").is_none());
}

#[test]
fn hosts_are_grouped_by_their_file_with_counts_filters_and_a_query() {
    let fixture = Fixture::new();
    three_files(&fixture, free_port(), free_port(), free_port());
    let mut client = fixture.window();
    let rows = rows_of(&mut client, "hosts", None, None);
    let names: Vec<(String, Option<String>)> = rows
        .iter()
        .map(|row| (cell(row, "name"), row.parent.clone()))
        .collect();
    let group = |name: &str| Some(format!("g{SEP}{name}"));
    assert_eq!(
        names,
        [
            ("home".to_owned(), None),
            ("nas".to_owned(), group("home")),
            ("work".to_owned(), None),
            ("db".to_owned(), group("work")),
            ("inner".to_owned(), group("work")),
            ("config".to_owned(), None),
            ("up".to_owned(), group("config")),
            ("silent".to_owned(), group("config")),
        ]
    );
    let rows = by_id(&rows);
    assert!(cell(&rows[&host_id("up")], "address").starts_with("deploy@127.0.0.1:"));
    assert_eq!(cell(&rows[&host_id("inner")], "via"), "db");
    assert_eq!(cell(&rows[&host_id("inner")], "reach"), "via jump host");
    // Nothing probed: every host is "Not probed", none reachable.
    let hosts = |rows: Vec<Row>| rows.iter().filter(|row| row.id.starts_with('h')).count();
    assert_eq!(
        hosts(rows_of(&mut client, "hosts", Some("Not probed"), None)),
        5
    );
    assert_eq!(
        hosts(rows_of(&mut client, "hosts", Some("Reachable"), None)),
        0
    );
    // A group with no host shown is not shown.
    assert_eq!(rows_of(&mut client, "hosts", Some("Reachable"), None), []);
    let found = rows_of(&mut client, "hosts", None, Some("10.0.0"));
    let found: Vec<String> = found.iter().map(|row| cell(row, "name")).collect();
    assert_eq!(found, ["work", "inner"]);
    // A flat table before 0.25: hosts only.
    let mut old = fixture.start(&fixture.settings(), StartedFor::Window, "0.24.0", "en");
    let flat = rows_of(&mut old, "hosts", None, None);
    assert_eq!(flat.len(), 5);
    assert!(
        flat.iter()
            .all(|row| row.parent.is_none() && row.id.starts_with('h'))
    );
}

#[test]
fn a_probe_tells_ssh_from_silence_refusal_and_unknown_names() {
    let fixture = Fixture::new();
    let up = server(Some(b"SSH-2.0-OpenSSH_9.6p1 Ubuntu-3\r\n"));
    let silent = server(None);
    let refused = free_port();
    three_files(&fixture, up, silent, refused);
    let mut client = fixture.window();
    let done = run(&mut client, "hosts", "probe_all", None, None, None).expect("probing");
    assert!(done.note.unwrap_or_default().contains("(5)"));
    let rows = until(&mut client, "hosts", "every host probed", |rows| {
        ["up", "silent", "db", "nas"].iter().all(|alias| {
            rows.get(&host_id(alias))
                .is_some_and(|row| !cell(row, "probed").is_empty())
        })
    });
    assert_eq!(cell(&rows[&host_id("up")], "reach"), "OpenSSH_9.6p1");
    assert_eq!(color(&rows[&host_id("up")], "reach"), "green");
    assert_eq!(cell(&rows[&host_id("silent")], "reach"), "no answer");
    assert_eq!(color(&rows[&host_id("silent")], "reach"), "red");
    assert!(["refused", "no answer"].contains(&cell(&rows[&host_id("db")], "reach").as_str()));
    // A jump host's host is not probed alone.
    assert_eq!(cell(&rows[&host_id("inner")], "reach"), "via jump host");
    let stats = client
        .call::<GetStats>(&StatsGetParams {
            view: "hosts".into(),
            filter: None,
            item: None,
        })
        .expect("numbers");
    let stats: BTreeMap<String, Value> = stats
        .stats
        .into_iter()
        .map(|stat| (stat.label, stat.value))
        .collect();
    assert_eq!(stats["Hosts"], json!(5));
    assert_eq!(stats["Reachable"], json!(1));
    // Kept for the runs for agents.
    let mut agents = fixture.agents();
    let (error, text) = tool(&mut agents, "hosts", json!({"filter": "reachable"}));
    assert!(!error, "{text}");
    assert!(text.starts_with("1 host from "), "{text}");
    assert!(
        text.contains("- up (group config): deploy@127.0.0.1:"),
        "{text}"
    );
    assert!(text.contains("last probe: OpenSSH_9.6p1"), "{text}");
    let (error, text) = tool(&mut agents, "hosts", json!({}));
    assert!(!error, "{text}");
    assert!(text.starts_with("5 hosts from "), "{text}");
}

#[test]
fn a_probe_of_the_old_address_is_not_shown_after_the_config_changed() {
    let fixture = Fixture::new();
    let up = server(Some(b"SSH-2.0-OpenSSH_9.6\r\n"));
    fixture.write(
        "config",
        &format!("Host web\n  HostName 127.0.0.1\n  Port {up}\n"),
    );
    let mut client = fixture.window();
    run(
        &mut client,
        "hosts",
        "probe",
        Some(&host_id("web")),
        None,
        None,
    )
    .expect("probing");
    until(&mut client, "hosts", "probed", |rows| {
        rows.get(&host_id("web"))
            .is_some_and(|row| cell(row, "reach") == "OpenSSH_9.6")
    });
    // The host now points elsewhere: what was found at the old address is not its.
    fixture.write(
        "config",
        &format!("Host web\n  HostName 127.0.0.1\n  Port {}\n", free_port()),
    );
    run(&mut client, "hosts", "refresh", None, None, None).expect("read again");
    let rows = until(&mut client, "hosts", "read again", |rows| {
        rows.get(&host_id("web"))
            .is_some_and(|row| cell(row, "reach").is_empty())
    });
    assert_eq!(cell(&rows[&host_id("web")], "probed"), "");
    let mut agents = fixture.agents();
    let (_, text) = tool(&mut agents, "hosts", json!({}));
    assert!(text.contains("never probed"), "{text}");
}

#[test]
fn a_connection_is_a_tab_and_no_alias_or_typed_host_is_read_as_an_option() {
    let fixture = Fixture::new();
    // Someone wrote an alias that reads as an option: it must reach ssh as a host.
    fixture.write(
        "config",
        "Host -oProxyCommand=evil web\n  HostName 192.0.2.1\n",
    );
    let mut client = fixture.window();
    let config = fixture
        .path("ssh")
        .join("config")
        .to_string_lossy()
        .into_owned();
    for alias in ["web", "-oProxyCommand=evil"] {
        let done = run(
            &mut client,
            "hosts",
            "connect",
            Some(&host_id(alias)),
            None,
            None,
        )
        .expect("a tab");
        let tab = done.tab.expect("a tab");
        assert_eq!(tab.title, alias);
        let tail: Vec<&str> = tab.command.iter().skip(5).map(String::as_str).collect();
        assert_eq!(
            tail,
            ["-F", config.as_str(), "--", alias],
            "{:?}",
            tab.command
        );
        assert_eq!(tab.command[0], fake_ssh());
    }
    let done = run(
        &mut client,
        "hosts",
        "quick",
        None,
        Some(&[("host", "ops@192.0.2.7:2200")]),
        None,
    )
    .expect("a tab");
    let tab = done.tab.expect("a tab");
    let tail: Vec<&str> = tab.command.iter().skip(5).map(String::as_str).collect();
    // The config the setting `folder` names, as for every ssh the plugin runs.
    assert_eq!(
        tail,
        [
            "-F",
            config.as_str(),
            "-p",
            "2200",
            "-l",
            "ops",
            "--",
            "192.0.2.7"
        ]
    );
    for bad in ["-oProxyCommand=x", "a b", "host:0", ""] {
        let error = run(
            &mut client,
            "hosts",
            "quick",
            None,
            Some(&[("host", bad)]),
            None,
        )
        .expect_err("refused");
        assert!(
            reason(&error).contains("user@host:port"),
            "{bad}: {}",
            reason(&error)
        );
    }
    // ssh -G in the details gets the alias after `--` too.
    let (_, text) = details(&mut client, "hosts", &host_id("-oProxyCommand=evil"));
    assert!(
        text.contains("hostname -oProxyCommand=evil.example"),
        "{text}"
    );
    assert!(
        fixture
            .log()
            .iter()
            .all(|line| !line.contains("unknown option")),
        "{:?}",
        fixture.log()
    );
}

#[test]
fn details_show_the_settings_where_they_are_written_and_openssh_s_reading() {
    let fixture = Fixture::new();
    three_files(&fixture, free_port(), free_port(), free_port());
    fixture.write(
        "config.d/work",
        "Host db\n  HostName 127.0.0.1\n  LocalForward 5432 db.internal:5432\n\
         Match host db exec true\n  User other\n",
    );
    let mut client = fixture.window();
    let (fields, text) = details(&mut client, "hosts", &host_id("db"));
    assert_eq!(fields["Group"], "work");
    assert!(fields["Written at"].ends_with("work:1"), "{fields:?}");
    assert_eq!(fields["Forwards"], "L 5432 → db.internal:5432");
    assert!(text.contains("  hostname 127.0.0.1\n"), "{text}");
    // Host * applies to db too.
    assert!(text.contains("  serveraliveinterval 30\n"), "{text}");
    assert!(text.contains("A Match block"), "{text}");
    assert!(text.contains("hostname db.example"), "{text}");
    fixture.write("config", "Host broken\n");
    run(&mut client, "hosts", "refresh", None, None, None).expect("read again");
    until(&mut client, "hosts", "read again", |rows| {
        rows.contains_key(&host_id("broken"))
    });
    let (_, text) = details(&mut client, "hosts", &host_id("broken"));
    assert!(
        text.contains("ssh -G could not read it: ssh: cannot read the config"),
        "{text}"
    );
}

#[test]
fn a_tunnel_starts_runs_stops_and_says_why_it_ended() {
    let fixture = Fixture::new();
    fixture.write(
        "config",
        "Host db\n  HostName 192.0.2.3\n  LocalForward 5432 localhost:5432\n\
         Host fails\n  DynamicForward 1080\nHost plain\n  HostName 192.0.2.4\n",
    );
    let mut client = fixture.window();
    let rows = rows_of(&mut client, "tunnels", None, None);
    let names: Vec<(String, String, String)> = rows
        .iter()
        .map(|row| (cell(row, "name"), cell(row, "forwards"), cell(row, "state")))
        .collect();
    assert_eq!(
        names,
        [
            (
                "db".into(),
                "L 5432 → localhost:5432".into(),
                "stopped".into()
            ),
            ("fails".into(), "D 1080".into(), "stopped".into())
        ]
    );
    run(&mut client, "tunnels", "start", Some("db"), None, None).expect("started");
    let error = run(&mut client, "tunnels", "start", Some("db"), None, None).expect_err("once");
    assert!(reason(&error).contains("running already"));
    until(&mut client, "tunnels", "running", |rows| {
        cell(&rows["db"], "state") == "running"
    });
    let line = fixture
        .log()
        .into_iter()
        .find(|line| line.contains("-N"))
        .expect("ssh -N ran");
    assert!(
        line.contains("-N -o BatchMode=yes -o ExitOnForwardFailure=yes -F ")
            && line.ends_with("-- db (host db)"),
        "{line}"
    );
    let port: u16 = fixture
        .log()
        .iter()
        .find_map(|line| {
            line.strip_prefix("listening ")?
                .strip_suffix(" for db")?
                .parse()
                .ok()
        })
        .expect("it listens");
    assert!(TcpStream::connect(("127.0.0.1", port)).is_ok());
    // The window's run keeps it for the runs for agents.
    let mut agents = fixture.agents();
    let (_, text) = tool(&mut agents, "tunnels", json!({}));
    assert!(
        text.contains("- db: L 5432 → localhost:5432; running since"),
        "{text}"
    );
    run(&mut client, "tunnels", "stop", Some("db"), None, None).expect("stopped");
    until(&mut client, "tunnels", "stopped", |rows| {
        cell(&rows["db"], "state") == "stopped"
    });
    let deadline = Instant::now() + WAIT;
    while TcpStream::connect(("127.0.0.1", port)).is_ok() {
        assert!(Instant::now() < deadline, "the tunnel's ssh still listens");
        std::thread::sleep(Duration::from_millis(100));
    }
    let error =
        run(&mut client, "tunnels", "stop", Some("db"), None, None).expect_err("not running");
    assert!(reason(&error).contains("not running"));
    run(&mut client, "tunnels", "start", Some("fails"), None, None).expect("started");
    let rows = until(&mut client, "tunnels", "ended", |rows| {
        cell(&rows["fails"], "state").starts_with("ended")
    });
    assert_eq!(
        cell(&rows["fails"], "state"),
        "ended: Host key verification failed."
    );
    assert_eq!(color(&rows["fails"], "state"), "red");
    let error = run(&mut client, "tunnels", "start", Some("plain"), None, None).expect_err("none");
    assert!(reason(&error).contains("no forwards"));
}

/// Starts `db`'s tunnel and waits until its ssh listens; its port.
fn started_db(fixture: &Fixture, client: &mut Client, nth: usize) -> u16 {
    run(client, "tunnels", "start", Some("db"), None, None).expect("started");
    let deadline = Instant::now() + WAIT;
    loop {
        let ports: Vec<u16> = fixture
            .log()
            .iter()
            .filter_map(|line| {
                line.strip_prefix("listening ")?
                    .strip_suffix(" for db")?
                    .parse()
                    .ok()
            })
            .collect();
        if let Some(port) = ports.get(nth) {
            assert!(TcpStream::connect(("127.0.0.1", *port)).is_ok());
            return *port;
        }
        assert!(Instant::now() < deadline, "never listened");
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn until_closed(port: u16) {
    let deadline = Instant::now() + WAIT;
    while TcpStream::connect(("127.0.0.1", port)).is_ok() {
        assert!(Instant::now() < deadline, "a tunnel outlived the run");
        std::thread::sleep(Duration::from_millis(100));
    }
}

#[test]
fn the_runs_end_ends_its_tunnels() {
    let fixture = Fixture::new();
    fixture.write("config", "Host db\n  LocalForward 5432 localhost:5432\n");
    // UnifyTerm stops the plugin: `shutdown`, then it ends by itself.
    let mut client = fixture.window();
    let port = started_db(&fixture, &mut client, 0);
    client.shutdown();
    until_closed(port);
    let mut agents = fixture.agents();
    let (_, text) = tool(&mut agents, "tunnels", json!({}));
    assert!(
        text.contains("- db: L 5432 → localhost:5432; stopped at"),
        "{text}"
    );
    // The plugin ended with no word (UnifyTerm ends it and what it started): the tunnel too.
    let mut client = fixture.window();
    let port = started_db(&fixture, &mut client, 1);
    drop(client);
    until_closed(port);
}

#[test]
fn keys_show_their_fingerprints_and_which_the_agent_holds() {
    let fixture = Fixture::new();
    fixture.write("id_test.pub", ED25519);
    fixture.write("other.pub", &ED25519.replace("test@example", "other"));
    fixture.write("junk.pub", "not a key");
    fixture.write("id_test", "PRIVATE: never read");
    fixture.write(
        "config",
        &format!(
            "Host web\n  IdentityFile {}\n",
            fixture.path("ssh").join("id_test").to_string_lossy()
        ),
    );
    std::fs::write(
        fixture.path("agent.txt"),
        format!("256 {ED25519_PRINT} test@example (ED25519)\n"),
    )
    .expect("written");
    let mut client = fixture.window();
    let rows = by_id(&rows_of(&mut client, "keys", None, None));
    assert_eq!(
        rows.keys().collect::<Vec<_>>(),
        ["id_test.pub", "other.pub"]
    );
    let key = &rows["id_test.pub"];
    assert_eq!(cell(key, "fingerprint"), ED25519_PRINT);
    assert_eq!(cell(key, "kind"), "ED25519");
    assert_eq!(cell(key, "bits"), "256");
    assert_eq!(cell(key, "agent"), "yes");
    assert_eq!(cell(key, "hosts"), "web");
    // The same key under another comment: the same fingerprint, held too.
    assert_eq!(cell(&rows["other.pub"], "agent"), "yes");
    let (fields, _) = details(&mut client, "hosts", &host_id("web"));
    assert!(
        fields["Identity files"].ends_with("id_test (In the agent: yes)"),
        "{fields:?}"
    );
    // No agent: said, not taken for "holds none".
    std::fs::remove_file(fixture.path("agent.txt")).expect("removed");
    run(&mut client, "keys", "refresh", None, None, None).expect("read again");
    let rows = until(&mut client, "keys", "no agent", |rows| {
        rows.get("id_test.pub")
            .is_some_and(|row| cell(row, "agent") == "no agent")
    });
    let (fields, _) = details(&mut client, "keys", "id_test.pub");
    assert!(
        fields["In the agent"].contains("Error connecting to agent"),
        "{fields:?}"
    );
    assert_eq!(rows.len(), 2);
    // An agent holding none.
    std::fs::write(fixture.path("agent.txt"), "").expect("written");
    run(&mut client, "keys", "refresh", None, None, None).expect("read again");
    until(&mut client, "keys", "holds none", |rows| {
        rows.get("id_test.pub")
            .is_some_and(|row| cell(row, "agent") == "no")
    });
}

#[test]
fn a_run_for_agents_only_reads() {
    let fixture = Fixture::new();
    fixture.write("config", "Host db\n  LocalForward 5432 localhost:5432\n");
    let mut agents = fixture.agents();
    for (view, action, item) in [
        ("hosts", "probe_all", None),
        ("tunnels", "start", Some("db".to_owned())),
        ("hosts", "connect", Some(host_id("db"))),
    ] {
        let error =
            run(&mut agents, view, action, item.as_deref(), None, None).expect_err("refused");
        assert!(reason(&error).contains("only reads"), "{}", reason(&error));
    }
    assert!(fixture.log().is_empty(), "{:?}", fixture.log());
    let (_, text) = tool(&mut agents, "tunnels", json!({}));
    assert!(
        text.starts_with("no UnifyTerm window runs this plugin"),
        "{text}"
    );
    assert!(!fixture.path("data").join("probes.json").exists());
    assert!(!fixture.path("data").join("tunnels.json").exists());
    let (error, text) = tool(&mut agents, "hosts", json!({"filter": "odd"}));
    assert!(error && text.contains("no filter"), "{text}");
    let (error, text) = tool(&mut agents, "hosts", json!({"limit": 0}));
    assert!(error && text.contains("limit"), "{text}");
    // Stopped by UnifyTerm, it still writes nothing.
    agents.shutdown();
    assert!(!fixture.path("data").join("probes.json").exists());
    assert!(!fixture.path("data").join("tunnels.json").exists());
    // And a window's tunnels file is left as the window wrote it.
    let window = fixture.window();
    let kept = fixture.path("data").join("tunnels.json");
    let deadline = Instant::now() + WAIT;
    while !kept.exists() {
        assert!(Instant::now() < deadline, "the window keeps its tunnels");
        std::thread::sleep(Duration::from_millis(50));
    }
    let written = std::fs::read(&kept).expect("read");
    let agents = fixture.agents();
    agents.shutdown();
    assert_eq!(std::fs::read(&kept).expect("read"), written);
    window.shutdown();
}

#[test]
fn no_config_damaged_files_and_odd_settings_do_not_stop_it() {
    let fixture = Fixture::new();
    let mut client = fixture.window();
    assert_eq!(rows_of(&mut client, "hosts", None, None), []);
    let (error, text) = tool(&mut client, "hosts", json!({}));
    assert!(error && text.starts_with("no SSH config"), "{text}");
    std::fs::create_dir_all(fixture.path("data")).expect("a folder");
    std::fs::write(fixture.path("data").join("probes.json"), "{not json").expect("written");
    std::fs::write(fixture.path("data").join("tunnels.json"), [0xff, 0xfe, 0]).expect("written");
    fixture.write("config", "Host a\n  Port nonsense\n");
    let mut client = fixture.window();
    let rows = by_id(&rows_of(&mut client, "hosts", None, None));
    assert_eq!(cell(&rows[&host_id("a")], "address"), "a");
    let mut settings = fixture.settings();
    settings["probe_seconds"] = json!("many");
    settings["ssh"] = json!(42);
    let mut odd = fixture.start(&settings, StartedFor::Window, NEW, "zh");
    let error = run(
        &mut odd,
        "hosts",
        "connect",
        Some(&host_id("a")),
        None,
        None,
    )
    .expect_err("no ssh");
    assert!(reason(&error).contains("ssh"), "{}", reason(&error));
    assert_eq!(rows_of(&mut odd, "tunnels", None, None), []);
    let manifest = serde_json::to_value(&odd.manifest).expect("JSON");
    assert_eq!(manifest["views"][0]["title"], "主机");
}

/// Everything a run shows of a fixed config, as text: each view's rows, each row's details, and
/// the tools' answers.
fn everything_shown(client: &mut Client) -> String {
    use std::fmt::Write as _;
    let mut shown = String::new();
    for view in ["hosts", "tunnels", "keys"] {
        for row in rows_of(client, view, None, None) {
            let (fields, text) = details(client, view, &row.id);
            let _ = write!(
                shown,
                "{view} {}\n{fields:?}\n{text}\n",
                serde_json::to_string(&row).expect("JSON")
            );
        }
    }
    for (name, arguments) in [
        ("hosts", json!({})),
        ("hosts", json!({"filter": "Not probed", "query": "db"})),
        ("tunnels", json!({})),
    ] {
        let (error, text) = tool(client, name, arguments);
        let _ = write!(shown, "tool {name} {error}\n{text}\n");
    }
    shown
}

#[test]
fn the_same_files_show_the_same_every_run() {
    let fixture = Fixture::new();
    three_files(&fixture, 2201, 2202, 2203);
    fixture.write("id_test.pub", ED25519);
    std::fs::write(
        fixture.path("agent.txt"),
        format!("256 {ED25519_PRINT} test@example (ED25519)\n"),
    )
    .expect("written");
    let mut runs = Vec::new();
    for _ in 0..3 {
        let mut client = fixture.window();
        runs.push(everything_shown(&mut client));
        client.shutdown();
    }
    assert!(runs[0].contains("db.internal:5432"), "{}", runs[0]);
    assert!(runs[0].contains(ED25519_PRINT), "{}", runs[0]);
    assert_eq!(runs[0], runs[1], "the first and second runs differ");
    assert_eq!(runs[0], runs[2], "the first and third runs differ");
}

#[test]
fn fingerprints_and_bits_match_openssh_s_own() {
    // Only where OpenSSH's ssh-keygen is at hand (Windows 10+, macOS and Linux have it).
    let Ok(version) = std::process::Command::new("ssh-keygen").arg("-?").output() else {
        eprintln!("no ssh-keygen: skipped");
        return;
    };
    let _ = version;
    let fixture = Fixture::new();
    for (name, kind, bits) in [
        ("e", "ed25519", "256"),
        ("r", "rsa", "3072"),
        ("c", "ecdsa", "384"),
    ] {
        let file = fixture.path("ssh").join(name);
        let made = std::process::Command::new("ssh-keygen")
            .args([
                "-q", "-t", kind, "-b", bits, "-N", "", "-C", "made-up", "-f",
            ])
            .arg(&file)
            .output()
            .expect("ssh-keygen ran");
        assert!(
            made.status.success(),
            "{}",
            String::from_utf8_lossy(&made.stderr)
        );
    }
    let mut client = fixture.window();
    let rows = by_id(&rows_of(&mut client, "keys", None, None));
    assert_eq!(rows.len(), 3);
    for name in ["e", "r", "c"] {
        let listed = std::process::Command::new("ssh-keygen")
            .args(["-l", "-E", "sha256", "-f"])
            .arg(fixture.path("ssh").join(format!("{name}.pub")))
            .output()
            .expect("ssh-keygen ran");
        let said = String::from_utf8_lossy(&listed.stdout);
        let words: Vec<&str> = said.split_whitespace().collect();
        let row = &rows[&format!("{name}.pub")];
        assert_eq!(cell(row, "bits"), words[0], "{said}");
        assert_eq!(cell(row, "fingerprint"), words[1], "{said}");
        assert_eq!(
            format!("({})", cell(row, "kind")),
            *words.last().expect("a kind"),
            "{said}"
        );
    }
}

#[test]
#[ignore = "runs the system's own OpenSSH client: cargo test -p unifyterm-ssh --test plugin -- --ignored"]
fn the_system_s_openssh_ends_a_tunnel_it_cannot_make_and_reads_the_config() {
    let fixture = Fixture::new();
    let closed = free_port();
    let local = free_port();
    fixture.write(
        "config",
        &format!(
            "Host closed\n  HostName 127.0.0.1\n  Port {closed}\n  LocalForward {local} localhost:9\n  \
             StrictHostKeyChecking yes\n  UserKnownHostsFile {}\n",
            fixture.path("ssh").join("known_hosts").to_string_lossy().replace('\\', "/")
        ),
    );
    let settings = json!({"folder": fixture.path("ssh").to_string_lossy(), "probe_seconds": 2});
    let mut client = fixture.start(&settings, StartedFor::Window, NEW, "en");
    let (_, text) = details(&mut client, "hosts", &host_id("closed"));
    assert!(text.contains("hostname 127.0.0.1"), "{text}");
    assert!(text.contains(&format!("port {closed}")), "{text}");
    run(&mut client, "tunnels", "start", Some("closed"), None, None).expect("started");
    let rows = until(&mut client, "tunnels", "ended", |rows| {
        cell(&rows["closed"], "state").starts_with("ended")
    });
    let state = cell(&rows["closed"], "state");
    eprintln!("the tunnel's state: {state}");
    assert!(
        state.contains("refused") || state.contains("Connection"),
        "{state}"
    );
    assert!(
        TcpStream::connect(("127.0.0.1", local)).is_err(),
        "nothing listens"
    );
    let error = run(&mut client, "tunnels", "stop", Some("closed"), None, None).expect_err("ended");
    assert!(reason(&error).contains("not running"));
    client.shutdown();
}

#[test]
fn odd_files_are_read_or_left_out_and_never_stop_it() {
    let fixture = Fixture::new();
    // CRLF lines, a Unicode alias, an Include of a folder and of nothing, many aliases on a line.
    let many: Vec<String> = (0..3000).map(|n| format!("m{n}")).collect();
    std::fs::create_dir_all(fixture.path("ssh").join("config.d").join("folder")).expect("a folder");
    fixture.write(
        "config",
        &format!(
            "Host crlf\r\n  Port 2200\r\nHost 服务器\r\n  User 用户\r\nInclude config.d/folder\r\n\
             Include config.d/none*\r\nHost {}\r\n",
            many.join(" ")
        ),
    );
    fixture.write("empty.pub", "");
    fixture.write("big.pub", &"A".repeat(100 * 1024));
    fixture.write("dir.pub/inside", "x");
    std::fs::create_dir_all(fixture.path("data")).expect("a folder");
    std::fs::write(fixture.path("data").join("probes.json"), "[1, 2, 3]").expect("written");
    std::fs::write(
        fixture.path("data").join("tunnels.json"),
        "{\"tunnels\": 7}",
    )
    .expect("written");
    let mut client = fixture.window();
    let rows = by_id(&rows_of(&mut client, "hosts", None, None));
    assert_eq!(cell(&rows[&host_id("crlf")], "address"), "crlf:2200");
    assert_eq!(cell(&rows[&host_id("服务器")], "address"), "用户@服务器");
    // 2 + 3,000 aliases: the first 2,000 hosts, and said to be cut.
    let hosts = rows.keys().filter(|id| id.starts_with('h')).count();
    assert_eq!(hosts, 2000);
    assert_eq!(rows_of(&mut client, "keys", None, None), []);
    assert_eq!(rows_of(&mut client, "tunnels", None, None), []);
    let (error, text) = tool(&mut client, "hosts", json!({"query": "服务"}));
    assert!(!error && text.contains("服务器"), "{text}");
    client.shutdown();
    // The config a folder; the setting `folder` a file.
    let odd = Fixture::new();
    std::fs::create_dir_all(odd.path("ssh").join("config")).expect("a folder");
    let mut client = odd.window();
    assert_eq!(rows_of(&mut client, "hosts", None, None), []);
    client.shutdown();
    let mut settings = odd.settings();
    std::fs::write(odd.path("a-file"), "x").expect("written");
    settings["folder"] = json!(odd.path("a-file").to_string_lossy());
    let mut client = odd.start(&settings, StartedFor::Window, NEW, "en");
    assert_eq!(rows_of(&mut client, "hosts", None, None), []);
    assert_eq!(rows_of(&mut client, "keys", None, None), []);
    let (error, text) = tool(&mut client, "hosts", json!({}));
    assert!(error, "{text}");
    client.shutdown();
}

/// Started for the web page beside the window: it says so; it lists the hosts as the
/// window does; what it probes is the window's (the newest file); it shows the window's tunnels
/// and starts or stops none (a tunnel lives with the run that started it): a note says to do it
/// in the window; nothing is told.
#[test]
fn a_run_for_the_web_page_probes_for_both_and_leaves_tunnels_to_the_window() {
    use ut_testkit::web::{WebRun, methods};
    let fixture = Fixture::new();
    let up = server(Some(b"SSH-2.0-OpenSSH_9.6p1 Ubuntu-3\r\n"));
    fixture.write(
        "config",
        &format!(
            "Host up\n  HostName 127.0.0.1\n  Port {up}\n\
             Host db\n  HostName 192.0.2.3\n  LocalForward 5432 localhost:5432\n"
        ),
    );
    let mut window = fixture.window();
    let mut web = WebRun::start(
        std::path::Path::new(&plugin()),
        &fixture.path("data"),
        &fixture.settings(),
    );
    assert_eq!(web.manifest["startedFor"], "web");
    let web_rows = |web: &mut WebRun, view: &str| -> BTreeMap<String, Row> {
        let answer = web.call("rows/list", &json!({"view": view})).expect("rows");
        by_id(&serde_json::from_value::<Vec<Row>>(answer["rows"].clone()).expect("rows"))
    };
    assert_eq!(
        web_rows(&mut web, "hosts").keys().collect::<Vec<_>>(),
        by_id(&rows_of(&mut window, "hosts", None, None))
            .keys()
            .collect::<Vec<_>>()
    );

    web.call(
        "action/run",
        &json!({"action": "probe", "view": "hosts", "item": host_id("up")}),
    )
    .expect("probing on the web page");
    let rows = until(&mut window, "hosts", "the web page's probe", |rows| {
        !cell(&rows[&host_id("up")], "probed").is_empty()
    });
    assert_eq!(cell(&rows[&host_id("up")], "reach"), "OpenSSH_9.6p1");

    let port = started_db(&fixture, &mut window, 0);
    let deadline = Instant::now() + WAIT;
    while cell(&web_rows(&mut web, "tunnels")["db"], "state") != "running" {
        assert!(
            Instant::now() < deadline,
            "the window's tunnel on the web page"
        );
        std::thread::sleep(Duration::from_millis(50));
    }
    for action in ["start", "stop"] {
        let done = web
            .call(
                "action/run",
                &json!({"action": action, "view": "tunnels", "item": "db"}),
            )
            .expect("answered with a note");
        assert_eq!(
            done["note"],
            "A tunnel runs in UnifyTerm's window on the computer: start or stop it there"
        );
    }
    assert!(
        TcpStream::connect(("127.0.0.1", port)).is_ok(),
        "still running"
    );
    assert_eq!(
        fixture
            .log()
            .iter()
            .filter(|line| line.contains("-N"))
            .count(),
        1,
        "the web page started no ssh"
    );
    assert_eq!(
        methods(&web.notices(Duration::from_secs(1))),
        Vec::<String>::new()
    );
    run(&mut window, "tunnels", "stop", Some("db"), None, None).expect("stopped");
    until_closed(port);
    window.shutdown();
}
