//! The plugin as UnifyTerm runs it: started and spoken to by UnifyTerm's own client
//! (`unifyterm-plugin`), with UnifyTerm's own sealed secrets, reading made-up agents' files in a
//! folder of the test's own, probing pretend servers (`examples/fake_mcp.rs`). No test reads the
//! real home folder; every name, address and key here is made up.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use unifyterm_plugin::client::{Client, Refused};
use unifyterm_plugin::host::Host;
use unifyterm_plugin::types::{
    ActionRunParams, HostInfo, InitializeParams, ItemsListParams, Row, RowGetParams,
    SourceAddParams, SourceRemoveParams, SourceValue, SourcesListParams, StartedFor,
    StatsGetParams, ToolCallParams,
};
use unifyterm_plugin::wire::{
    AddSource, CallTool, GetRow, GetStats, ListRows, ListSources, RemoveSource, RunAction,
};
use unifyterm_secrets::{FILE, Keeper, Key};

/// The longest a test waits for what the plugin says unasked.
const WAIT: Duration = Duration::from_secs(30);
/// The newest UnifyTerm: it gives a tool its `waitSeconds`, asks the person for a plugin and
/// counts a call that may have been done (0.30).
const NEW: &str = "0.30.0";
/// A UnifyTerm before 0.30: 10 s for every tool, nobody asked.
const OLD: &str = "0.28.0";
const SECRET: &str = "s3cret-value-123";

fn plugin() -> String {
    env!("CARGO_BIN_EXE_unifyterm-mcp").to_owned()
}

fn fake() -> String {
    Path::new(env!("CARGO_BIN_EXE_unifyterm-mcp"))
        .parent()
        .expect("its folder")
        .join("examples")
        .join(format!("fake_mcp{}", std::env::consts::EXE_SUFFIX))
        .to_string_lossy()
        .into_owned()
}

/// A pretend HTTP server, ended when dropped.
struct Web {
    child: Child,
    port: u16,
    port_file: PathBuf,
}

impl Web {
    fn url(&self) -> String {
        format!("http://127.0.0.1:{}/mcp", self.port)
    }
}

impl Drop for Web {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.port_file);
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

struct Fixture {
    folder: tempfile::TempDir,
    host: Host,
}

impl Fixture {
    fn new() -> Self {
        let folder = tempfile::tempdir().expect("a folder");
        for dir in ["home", "appdata", "project", "logs"] {
            std::fs::create_dir_all(folder.path().join(dir)).expect("a folder");
        }
        let keeper = Self::keeper_in(folder.path());
        Self {
            host: Host::new("mcp", Some(keeper)),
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
            .set("plugin:mcp", name, value)
            .expect("kept");
    }

    fn path(&self, rel: &str) -> PathBuf {
        self.folder.path().join(rel)
    }

    fn home(&self) -> PathBuf {
        self.path("home")
    }

    fn project(&self) -> PathBuf {
        self.path("project")
    }

    /// The folder of an application's own files on this system (`Code`, `Claude`), under the
    /// made-up folders.
    fn app_folder(&self, name: &str) -> PathBuf {
        match std::env::consts::OS {
            "windows" => self.path("appdata").join(name),
            "macos" => self
                .home()
                .join("Library")
                .join("Application Support")
                .join(name),
            _ => self.home().join(".config").join(name),
        }
    }

    /// Where VS Code keeps the user's `mcp.json` on this system, under the made-up folders.
    fn vscode_file(&self) -> PathBuf {
        self.app_folder("Code").join("User").join("mcp.json")
    }

    fn write(&self, file: &Path, text: &str) {
        assert!(
            file.starts_with(self.folder.path()),
            "only the test's own folder"
        );
        std::fs::create_dir_all(file.parent().expect("a folder")).expect("its folder");
        std::fs::write(file, text).expect("written");
    }

    fn log_file(&self, name: &str) -> PathBuf {
        self.path("logs").join(format!("{name}.log"))
    }

    fn log(&self, name: &str) -> Vec<String> {
        std::fs::read_to_string(self.log_file(name))
            .unwrap_or_default()
            .lines()
            .map(str::to_owned)
            .collect()
    }

    /// A stdio server's configuration as Claude Code writes one, logging to `logs/<name>.log`.
    fn stdio(&self, name: &str, args: &[&str]) -> Value {
        let mut all: Vec<String> = args.iter().map(|arg| (*arg).to_owned()).collect();
        all.push("--log".into());
        all.push(self.log_file(name).to_string_lossy().into_owned());
        json!({"type": "stdio", "command": fake(), "args": all})
    }

    fn web(&self, name: &str, args: &[&str]) -> Web {
        let port_file = self.path("logs").join(format!("{name}.port"));
        let mut all: Vec<String> = args.iter().map(|arg| (*arg).to_owned()).collect();
        all.extend([
            "--http".to_owned(),
            port_file.to_string_lossy().into_owned(),
            "--log".to_owned(),
            self.log_file(name).to_string_lossy().into_owned(),
        ]);
        let child = Command::new(fake())
            .args(&all)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("the pretend web server");
        let until = Instant::now() + WAIT;
        let port = loop {
            if let Some(port) = std::fs::read_to_string(&port_file)
                .ok()
                .and_then(|text| text.trim().parse().ok())
            {
                break port;
            }
            assert!(
                Instant::now() < until,
                "the pretend web server did not start"
            );
            std::thread::sleep(Duration::from_millis(50));
        };
        Web {
            child,
            port,
            port_file,
        }
    }

    /// Claude Code's `~/.claude.json`: the user's servers, and the project's own servers with the
    /// names Claude Code approved of its `.mcp.json`.
    fn claude(&self, servers: &Value, approved: &[&str]) {
        let project = self.project().to_string_lossy().replace('\\', "/");
        let mut file = json!({"mcpServers": servers, "projects": {}});
        file["projects"][project] = json!({"mcpServers": {}, "enabledMcpjsonServers": approved});
        self.write(&self.home().join(".claude.json"), &file.to_string());
    }

    fn start(&self, settings: &Value, started_for: StartedFor, version: &str) -> Client {
        let mut all = json!({"home": self.home().to_string_lossy(),
                             "app_data": self.path("appdata").to_string_lossy()});
        for (key, value) in settings.as_object().expect("settings").clone() {
            all[key] = value;
        }
        let params = InitializeParams {
            protocol: unifyterm_plugin::PROTOCOL,
            host: HostInfo {
                name: "UnifyTerm".into(),
                version: version.into(),
                os: std::env::consts::OS.into(),
            },
            data_dir: self.path("data"),
            settings: all,
            proxy: None,
            locale: "en".into(),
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

    fn window(&self) -> Client {
        self.start(&json!({}), StartedFor::Window, NEW)
    }

    fn kept(&self) -> String {
        std::fs::read_to_string(self.path("data").join("probes.json")).unwrap_or_default()
    }
}

fn rows(client: &mut Client, filter: Option<&str>) -> Vec<Row> {
    client
        .call::<ListRows>(&ItemsListParams {
            view: "servers".into(),
            filter: filter.map(str::to_owned),
            query: None,
            cursor: None,
        })
        .expect("rows")
        .rows
}

/// `rows/list` as the plugin answers it, the filters' counts too (UnifyTerm 0.32's; the client
/// here is older and leaves them out).
struct RowsAsSent;

impl unifyterm_plugin::wire::Call for RowsAsSent {
    const METHOD: &'static str = "rows/list";
    type Params = ItemsListParams;
    type Answer = Value;
}

/// Each filter's count, with `query`, is the number of rows that filter gives with it.
fn assert_counts_are_rows(client: &mut Client, filters: &[&str], query: Option<&str>) {
    let mut page = |filter: Option<&str>| {
        client
            .call::<RowsAsSent>(&ItemsListParams {
                view: "servers".into(),
                filter: filter.map(str::to_owned),
                query: query.map(str::to_owned),
                cursor: None,
            })
            .expect("rows")
    };
    let counts = page(None)["counts"].clone();
    assert_eq!(
        counts.as_object().map(serde_json::Map::len),
        Some(filters.len()),
        "one for each filter: {counts}"
    );
    for filter in filters {
        let rows = page(Some(filter))["rows"].as_array().map_or(0, Vec::len);
        assert_eq!(counts[*filter], rows, "{filter} {query:?}: {counts}");
    }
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

/// Each row's id and state.
fn states(client: &mut Client) -> BTreeMap<String, String> {
    rows(client, None)
        .iter()
        .map(|row| (row.id.clone(), cell(row, "state")))
        .collect()
}

fn row_of(client: &mut Client, id: &str) -> Row {
    rows(client, None)
        .into_iter()
        .find(|row| row.id == id)
        .unwrap_or_else(|| panic!("no row {id}"))
}

fn details(client: &mut Client, id: &str) -> (BTreeMap<String, Vec<String>>, String) {
    let row = client
        .call::<GetRow>(&RowGetParams {
            view: "servers".into(),
            id: id.into(),
        })
        .expect("details");
    let mut fields: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for field in row.fields {
        fields.entry(field.label).or_default().push(field.value);
    }
    (fields, row.text)
}

fn act(client: &mut Client, action: &str, item: Option<&str>) -> anyhow::Result<String> {
    client
        .call_waiting::<RunAction>(
            &ActionRunParams {
                action: action.into(),
                view: "servers".into(),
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

/// Waits until no row is probing.
fn settled(client: &mut Client) -> BTreeMap<String, String> {
    let until = Instant::now() + WAIT;
    loop {
        client.notices(Duration::ZERO);
        let states = states(client);
        if !states.values().any(|state| state == "probing") {
            return states;
        }
        assert!(Instant::now() < until, "still probing: {states:?}");
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// Probes one server and waits for its end: its row's state.
fn probe(client: &mut Client, id: &str) -> String {
    assert_eq!(act(client, "probe", Some(id)).expect("probing"), "Probing…");
    settled(client)[id].clone()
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

/// Whether the pretend server's child `pid` still runs (not another program that took its id).
fn alive(pid: u32) -> bool {
    ut_testkit::process::runs(pid, "fake_mcp")
}

fn pid_in(file: &Path) -> u32 {
    let until = Instant::now() + WAIT;
    loop {
        if let Some(pid) = std::fs::read_to_string(file)
            .ok()
            .and_then(|text| text.trim().parse().ok())
        {
            return pid;
        }
        assert!(
            Instant::now() < until,
            "no process id in {}",
            file.display()
        );
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// Ends the process whose id is in a file when dropped, should a test fail before it is gone:
/// a process left running holds the test's output open, and `cargo test` waits for ever. Once
/// the test has seen it gone ([`Reaper::gone_soon`]) it ends nothing: the system may have given
/// its id to another process since (another test's plugin, say).
struct Reaper(PathBuf);

impl Reaper {
    /// Whether the process `pid` (the one in the file) ends within 10 s; once it did, nothing is
    /// ended when dropped.
    fn gone_soon(&self, pid: u32) -> bool {
        let gone = gone_soon(pid);
        if gone {
            let _ = std::fs::remove_file(&self.0);
        }
        gone
    }
}

impl Drop for Reaper {
    fn drop(&mut self) {
        let Some(pid) = std::fs::read_to_string(&self.0)
            .ok()
            .and_then(|text| text.trim().parse::<u32>().ok())
        else {
            return;
        };
        ut_testkit::process::end(pid, "fake_mcp");
    }
}

fn gone_soon(pid: u32) -> bool {
    let until = Instant::now() + Duration::from_secs(10);
    while Instant::now() < until {
        if !alive(pid) {
            return true;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    false
}

/// The made-up machine of most tests: `docs` in Claude Code and (the same command) in Codex as
/// `documents`, with a key in its environment; the project's `approved` (modern) and `stranger`
/// (not approved); Codex's `paused` (turned off); Gemini's `old` (SSE); VS Code's `nowhere`
/// (an address nobody answers); Cursor's file, which does not read.
fn machine(fixture: &Fixture) {
    let mut docs = fixture.stdio("docs", &["--era", "legacy"]);
    docs["env"] = json!({"DOCS_KEY": SECRET});
    fixture.claude(&json!({"docs": docs.clone()}), &["approved"]);
    fixture.write(
        &fixture.project().join(".mcp.json"),
        &json!({"mcpServers": {
            "approved": fixture.stdio("approved", &["--era", "modern"]),
            "stranger": fixture.stdio("stranger", &[])
        }})
        .to_string(),
    );
    // A JSON string is a TOML basic string too (the same escapes).
    let args: Vec<String> = docs["args"]
        .as_array()
        .expect("args")
        .iter()
        .map(Value::to_string)
        .collect();
    let quoted = |text: &str| Value::from(text).to_string();
    fixture.write(
        &fixture.home().join(".codex").join("config.toml"),
        &format!(
            "[mcp_servers.documents]\ncommand = {}\nargs = [{}]\n\n[mcp_servers.paused]\ncommand = {}\nargs = [\"--log\", {}]\nenabled = false\n",
            quoted(&fake()),
            args.join(", "),
            quoted(&fake()),
            quoted(&fixture.log_file("paused").to_string_lossy()),
        ),
    );
    fixture.write(
        &fixture.home().join(".gemini").join("settings.json"),
        &json!({"mcpServers": {"old": {"url": "http://127.0.0.1:1/sse"}}}).to_string(),
    );
    fixture.write(
        &fixture.vscode_file(),
        "// VS Code writes comments\n{\"servers\": {\"nowhere\": {\"type\": \"http\", \"url\": \"http://127.0.0.1:1/mcp?key=s3cret-value-123\"}}}",
    );
    fixture.write(
        &fixture.home().join(".cursor").join("mcp.json"),
        "{ not json",
    );
}

/// Tests that count the plugin's time take turns with the others: run beside them, the machine's
/// load (the other tests' processes) eats the room the counted time leaves, and what ends in
/// time comes down to chance.
static TURNS: std::sync::RwLock<()> = std::sync::RwLock::new(());

/// A turn beside the other tests.
fn beside_others() -> std::sync::RwLockReadGuard<'static, ()> {
    TURNS
        .read()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// A turn alone: no other test of this file runs meanwhile.
fn alone() -> std::sync::RwLockWriteGuard<'static, ()> {
    TURNS
        .write()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

#[test]
fn the_agents_servers_are_found_once_each_with_where_they_are_from() {
    let _turn = beside_others();
    let fixture = Fixture::new();
    machine(&fixture);
    let mut client = fixture.window();
    let clashes: Vec<String> = ut_testkit::taken_in(&client.manifest)
        .iter()
        .map(|clash| format!("{clash:?}"))
        .collect();
    assert!(clashes.is_empty(), "keys UnifyTerm takes: {clashes:?}");
    let all = rows(&mut client, None);
    let ids: Vec<&str> = all.iter().map(|row| row.id.as_str()).collect();
    assert_eq!(
        &ids[..6],
        [
            "docs",
            "approved · project",
            "stranger · project",
            "paused",
            "old",
            "nowhere"
        ],
        "in the agents' order, the same command once"
    );
    assert_eq!(ids.len(), 7, "and the file that does not read: {ids:?}");
    let docs = &all[0];
    assert_eq!(cell(docs, "agents"), "Claude Code, Codex");
    assert_eq!(cell(docs, "transport"), "stdio");
    let states = states(&mut client);
    assert_eq!(states["docs"], "not probed");
    assert_eq!(states["stranger · project"], "not approved");
    assert_eq!(states["paused"], "off");
    assert_eq!(states["old"], "not probed in this version");
    assert_eq!(states[ids[6]], "file unreadable");
    assert_eq!(cell(&all[6], "name"), "mcp.json");
    assert_eq!(cell(&all[6], "agents"), "Cursor");
    let (fields, text) = details(&mut client, "docs");
    assert_eq!(fields["Source"].len(), 2, "{fields:?}");
    assert!(fields["Source"][1].starts_with("Codex: "), "{fields:?}");
    assert_eq!(fields["Environment names"], ["DOCS_KEY"], "the names only");
    assert!(text.starts_with("Never probed."), "{text}");
    let (fields, _) = details(&mut client, "nowhere");
    assert_eq!(
        fields["Reached by"],
        ["http://127.0.0.1:1/mcp"],
        "no query: a key is often in it"
    );
    let (fields, text) = details(&mut client, ids[6]);
    assert_eq!(fields["State"], ["file unreadable"]);
    assert!(!text.is_empty(), "why it does not read");
    // Nothing of the key in anything shown.
    for id in &ids {
        let (fields, text) = details(&mut client, id);
        assert!(!format!("{fields:?}{text}").contains(SECRET), "{id}");
    }
    let filtered: Vec<String> = rows(&mut client, Some("Needs you"))
        .into_iter()
        .map(|row| row.id)
        .collect();
    assert_eq!(
        filtered,
        ["stranger · project".to_owned(), ids[6].to_owned()]
    );
    // The counts beside the filters: the unreadable file is in All and Needs you.
    for query in [
        None,
        Some("docs"),
        Some("cursor"),
        Some("mcp.json"),
        Some("found by nothing"),
    ] {
        assert_counts_are_rows(
            &mut client,
            &["All", "Ready", "Needs you", "Not probed"],
            query,
        );
    }
    let numbers = client
        .call::<GetStats>(&StatsGetParams {
            view: "servers".into(),
            ..StatsGetParams::default()
        })
        .expect("numbers");
    let line = serde_json::to_value(numbers).expect("JSON");
    assert_eq!(line["stats"][0]["value"], 6, "{line}");
    assert_eq!(line["stats"][2]["value"], 2, "needs you: {line}");
    client.shutdown();

    // UnifyTerm 0.20 has no sources view and no numbers.
    let mut old = fixture.start(&json!({}), StartedFor::Window, "0.20.0");
    assert_eq!(old.manifest.views.len(), 1);
    assert_eq!(rows(&mut old, None).len(), 7);
    old.shutdown();
}

#[test]
fn a_probe_asks_each_era_and_keeps_what_the_server_says() {
    let _turn = beside_others();
    let fixture = Fixture::new();
    fixture.claude(
        &json!({
            "docs": fixture.stdio("docs", &["--era", "legacy"]),
            "both": fixture.stdio("both", &["--era", "both"]),
            "paged": fixture.stdio("paged", &["--era", "modern", "--tools", "7", "--page", "2"]),
            "quiet": fixture.stdio("quiet", &["--era", "legacy", "--silent-unknown"]),
            "noisy": fixture.stdio("noisy", &["--era", "legacy", "--flood", "20"])
        }),
        &[],
    );
    fixture.claude_project_files(
        &json!({"modern": fixture.stdio("modern", &["--era", "modern"])}),
        &["modern"],
    );
    let mut client = fixture.window();
    assert_eq!(probe(&mut client, "docs"), "ready");
    let notices = client.notices(Duration::from_millis(300));
    let _ = notices;
    assert_eq!(
        fixture.log("docs"),
        [
            "server/discover",
            "initialize",
            "notifications/initialized",
            "tools/list"
        ],
        "asked the modern way first, then the legacy way on the same command"
    );
    let row = row_of(&mut client, "docs");
    assert_eq!(cell(&row, "tools"), "3");
    // A server that writes much that is not JSON, to its output (20 MiB before each answer) and
    // its errors (one line of 20 MiB): read past, ready.
    assert_eq!(probe(&mut client, "noisy"), "ready");
    assert_eq!(cell(&row_of(&mut client, "noisy"), "tools"), "3");
    let (fields, text) = details(&mut client, "docs");
    assert_eq!(fields["Protocol version"], ["2025-11-25"]);
    assert_eq!(fields["Server's name"], ["fake-docs"]);
    assert_eq!(fields["Version"], ["1.4.2"]);
    assert!(
        text.starts_with("A pretend documents server (2025-11-25)"),
        "{text}"
    );
    assert!(
        text.contains("Instructions (the server's own words):\nSearch before you fetch."),
        "{text}"
    );
    assert!(
        text.contains(
            "search — Search pages [read only]\n  Finds pages by their words.\n  Give a few words."
        ),
        "{text}"
    );
    assert!(text.contains("delete_page [destructive]"), "{text}");

    assert_eq!(probe(&mut client, "modern · project"), "ready");
    let (fields, text) = details(&mut client, "modern · project");
    assert_eq!(fields["Protocol version"], ["2026-07-28"]);
    assert_eq!(fields["Version"], ["2.0.0"]);
    assert!(text.contains("Search before you fetch."), "{text}");
    assert_eq!(fixture.log("modern"), ["server/discover", "tools/list"]);

    assert_eq!(probe(&mut client, "both"), "ready");
    assert_eq!(
        details(&mut client, "both").0["Protocol version"],
        ["2026-07-28"],
        "the modern era first"
    );

    assert_eq!(probe(&mut client, "paged"), "ready");
    assert_eq!(
        cell(&row_of(&mut client, "paged"), "tools"),
        "7",
        "every page"
    );
    assert_eq!(
        fixture
            .log("paged")
            .iter()
            .filter(|line| *line == "tools/list")
            .count(),
        4
    );

    // A legacy server that says nothing to a method it does not know: asked the legacy way
    // after the modern question's wait.
    let started = Instant::now();
    assert_eq!(probe(&mut client, "quiet"), "ready");
    assert!(
        started.elapsed() >= Duration::from_secs(5),
        "{:?}",
        started.elapsed()
    );
    client.shutdown();
}

impl Fixture {
    /// The project's `.mcp.json`, and Claude Code's choices on it, keeping the user's servers.
    fn claude_project_files(&self, servers: &Value, approved: &[&str]) {
        let file = self.home().join(".claude.json");
        let mut claude: Value =
            serde_json::from_str(&std::fs::read_to_string(&file).unwrap_or_else(|_| "{}".into()))
                .expect("JSON");
        let project = self.project().to_string_lossy().replace('\\', "/");
        claude["projects"][project] = json!({"mcpServers": {}, "enabledMcpjsonServers": approved});
        self.write(&file, &claude.to_string());
        self.write(
            &self.project().join(".mcp.json"),
            &json!({"mcpServers": servers}).to_string(),
        );
    }
}

#[test]
fn http_servers_of_both_eras_and_one_that_wants_a_sign_in() {
    let _turn = beside_others();
    let fixture = Fixture::new();
    let legacy = fixture.web("legacy", &["--era", "legacy"]);
    let modern = fixture.web("modern", &["--era", "modern", "--events"]);
    let keyed = fixture.web("keyed", &["--era", "legacy", "--token", "tok-777"]);
    let locked = fixture.web("locked", &["--sign-in"]);
    fixture.claude(
        &json!({
            "legacy": {"type": "http", "url": legacy.url()},
            "modern": {"type": "http", "url": modern.url()},
            // A name not set takes its default: the header is the token.
            "keyed": {"type": "http", "url": keyed.url(), "headers": {"Authorization": "Bearer ${MCP_FAKE_UNSET_TOKEN:-tok-777}"}},
            "locked": {"type": "http", "url": locked.url()}
        }),
        &[],
    );
    let mut client = fixture.window();
    assert_eq!(probe(&mut client, "legacy"), "ready");
    assert_eq!(
        details(&mut client, "legacy").0["Protocol version"],
        ["2025-11-25"]
    );
    let log = fixture.log("legacy");
    assert_eq!(
        log,
        [
            "server/discover",
            "initialize",
            "notifications/initialized",
            "tools/list",
            "DELETE"
        ],
        "refused without a session, asked the legacy way, its session ended"
    );
    assert_eq!(probe(&mut client, "modern"), "ready");
    assert_eq!(
        details(&mut client, "modern").0["Protocol version"],
        ["2026-07-28"]
    );
    assert_eq!(
        cell(&row_of(&mut client, "modern"), "tools"),
        "3",
        "answers read from an event stream"
    );
    assert_eq!(probe(&mut client, "keyed"), "ready");
    assert_eq!(probe(&mut client, "locked"), "needs sign-in");
    // It answered, asking for a sign-in: probed, and still nothing brought back.
    let (_, text) = details(&mut client, "locked");
    assert!(
        text.starts_with("No probe has brought back what the server is"),
        "{text}"
    );
    client.shutdown();
}

#[test]
fn failures_say_why_and_never_show_a_secret() {
    let _turn = beside_others();
    let fixture = Fixture::new();
    let mut leak = fixture.stdio("leak", &["--leak", "LEAK_KEY"]);
    leak["env"] = json!({"LEAK_KEY": SECRET});
    fixture.claude(
        &json!({
            "crash": fixture.stdio("crash", &["--crash"]),
            "slow": fixture.stdio("slow", &["--slow", "20"]),
            "leak": leak,
            "unset": {"type": "stdio", "command": fake(), "args": ["--key", "${MCP_FAKE_UNSET_NAME}"]},
            "missing": {"type": "stdio", "command": "no-such-command-of-the-tests"},
            "nowhere": {"type": "http", "url": format!("http://127.0.0.1:1/mcp?key={SECRET}")},
            "halfway": {"type": "stdio"},
            "future": {"type": "zzz", "command": fake()}
        }),
        &[],
    );
    // 12 s: a pretend server that crashes at its first request must have started by then, also
    // with every test starting its own at once.
    let mut client = fixture.start(&json!({"probe_seconds": 12}), StartedFor::Window, NEW);
    let why = |client: &mut Client, id: &str| {
        let (fields, _) = details(client, id);
        fields["State"][0].clone()
    };
    // A configuration with no command: incomplete, the person's to fix; a type not known: not
    // probed in this version. Neither is started.
    let states = states(&mut client);
    assert_eq!(states["halfway"], "incomplete");
    assert_eq!(states["future"], "not probed in this version");
    assert_eq!(
        why(&mut client, "halfway"),
        "incomplete: Its configuration gives no command and no address"
    );
    assert_eq!(
        why(&mut client, "future"),
        "not probed in this version: A transport this plugin does not speak: zzz"
    );
    assert!(act(&mut client, "probe", Some("halfway")).is_err());
    let needs_you = rows(&mut client, Some("Needs you"));
    assert!(
        needs_you.iter().any(|row| row.id == "halfway"),
        "{needs_you:?}"
    );
    assert_eq!(probe(&mut client, "crash"), "failed");
    assert_eq!(
        why(&mut client, "crash"),
        "failed: It ended: fake-docs: cannot open the index: no such file"
    );
    assert_eq!(probe(&mut client, "slow"), "failed");
    assert_eq!(why(&mut client, "slow"), "failed: No answer in 12 s");
    assert_eq!(probe(&mut client, "leak"), "failed");
    assert_eq!(
        why(&mut client, "leak"),
        "failed: It ended: fake-docs: the key … was refused"
    );
    assert_eq!(probe(&mut client, "unset"), "failed");
    assert_eq!(
        why(&mut client, "unset"),
        "failed: Not set in the environment: MCP_FAKE_UNSET_NAME"
    );
    assert_eq!(probe(&mut client, "missing"), "failed");
    assert!(
        why(&mut client, "missing")
            .starts_with("failed: Did not start: no-such-command-of-the-tests")
    );
    assert_eq!(probe(&mut client, "nowhere"), "failed");
    let nowhere = why(&mut client, "nowhere");
    assert!(
        nowhere.starts_with("failed: Could not reach it"),
        "{nowhere}"
    );
    // The key in no answer, no kept file, no line said.
    let mut seen = fixture.kept();
    for id in ["crash", "slow", "leak", "unset", "missing", "nowhere"] {
        let (fields, text) = details(&mut client, id);
        let _ = write!(seen, "{fields:?}{text}");
    }
    let _ = write!(seen, "{:?}", client.notices(Duration::from_millis(200)));
    let mut agents = fixture.start(&json!({}), StartedFor::Tools, NEW);
    seen.push_str(&tool(&mut agents, "servers", json!({})).1);
    agents.shutdown();
    assert!(!seen.contains(SECRET), "a secret shown: {seen}");
    assert!(seen.contains("the key … was refused"));
    client.shutdown();
}

#[test]
fn probe_all_skips_what_may_not_run_and_leaves_no_process() {
    let _turn = beside_others();
    let fixture = Fixture::new();
    machine(&fixture);
    // A server that starts a child of its own: ended with it.
    let pid_file = fixture.path("logs").join("child.pid");
    let reaper = Reaper(pid_file.clone());
    let mut claude: Value = serde_json::from_str(
        &std::fs::read_to_string(fixture.home().join(".claude.json")).expect("read"),
    )
    .expect("JSON");
    claude["mcpServers"]["parent"] =
        fixture.stdio("parent", &["--child", &pid_file.to_string_lossy()]);
    fixture.write(&fixture.home().join(".claude.json"), &claude.to_string());
    let mut client = fixture.window();
    assert_eq!(
        act(&mut client, "probe_all", None).expect("probing"),
        "Probing 4 servers…"
    );
    let states = settled(&mut client);
    assert_eq!(states["docs"], "ready");
    assert_eq!(states["parent"], "ready");
    assert_eq!(states["approved · project"], "ready");
    assert_eq!(states["nowhere"], "failed");
    assert_eq!(states["stranger · project"], "not approved");
    assert_eq!(states["paused"], "off");
    assert!(
        fixture.log("stranger").is_empty(),
        "someone else's command never started"
    );
    assert!(
        fixture.log("paused").is_empty(),
        "turned off: never started"
    );
    let pid = pid_in(&pid_file);
    assert!(
        reaper.gone_soon(pid),
        "the server's child {pid} was left running"
    );
    // Asked of one that may not run: why, and nothing started.
    let refused = act(&mut client, "probe", Some("stranger · project")).expect_err("not approved");
    assert!(
        reason(&refused).contains("Claude Code has not approved"),
        "{}",
        reason(&refused)
    );
    let refused = act(&mut client, "probe", Some("old")).expect_err("SSE");
    assert!(
        reason(&refused).contains("HTTP+SSE"),
        "{}",
        reason(&refused)
    );
    assert_eq!(fixture.log("stranger"), Vec::<String>::new());
    client.shutdown();
}

#[test]
fn a_probe_cut_short_by_the_end_leaves_no_process() {
    let _turn = beside_others();
    let fixture = Fixture::new();
    let pid_file = fixture.path("logs").join("child.pid");
    let reaper = Reaper(pid_file.clone());
    fixture.claude(
        &json!({"slow": fixture.stdio("slow", &["--slow", "40", "--child", &pid_file.to_string_lossy()])}),
        &[],
    );
    let mut client = fixture.start(&json!({"probe_seconds": 50}), StartedFor::Window, NEW);
    assert_eq!(
        act(&mut client, "probe", Some("slow")).expect("probing"),
        "Probing…"
    );
    let pid = pid_in(&pid_file);
    assert!(alive(pid));
    client.shutdown();
    assert!(
        reaper.gone_soon(pid),
        "the server's child {pid} was left running"
    );
}

#[test]
fn a_changed_configuration_makes_the_description_old_and_a_failure_keeps_it() {
    let _turn = beside_others();
    let fixture = Fixture::new();
    fixture.claude(&json!({"docs": fixture.stdio("docs", &[])}), &[]);
    let mut client = fixture.window();
    assert_eq!(probe(&mut client, "docs"), "ready");
    fixture.claude(
        &json!({"docs": fixture.stdio("docs", &["--tools", "5"])}),
        &[],
    );
    assert_eq!(states(&mut client)["docs"], "changed since probed");
    let (_, text) = details(&mut client, "docs");
    assert!(text.starts_with("From the probe of "), "{text}");
    assert!(
        text.contains("Tools (3):"),
        "the old description, marked old: {text}"
    );
    assert_eq!(probe(&mut client, "docs"), "ready");
    assert_eq!(cell(&row_of(&mut client, "docs"), "tools"), "5");
    // Now it crashes: the last good description stays, marked old.
    fixture.claude(
        &json!({"docs": fixture.stdio("docs", &["--tools", "5", "--crash"])}),
        &[],
    );
    // Another configuration: it starts afresh. Probed and never answered is not never probed
    // (UnifyTerm 2026-12-09: the details said both "Probed …" and "Never probed").
    assert_eq!(probe(&mut client, "docs"), "failed");
    let (fields, text) = details(&mut client, "docs");
    assert!(fields.contains_key("Probed"), "{fields:?}");
    assert!(
        text.starts_with("No probe has brought back what the server is"),
        "another configuration: {text}"
    );
    assert!(!text.contains("Never probed"), "{text}");
    // Its configuration changes again: still probed before, still never answered.
    fixture.claude(&json!({"docs": fixture.stdio("docs", &["--crash"])}), &[]);
    assert_eq!(states(&mut client)["docs"], "changed since probed");
    let (_, text) = details(&mut client, "docs");
    assert!(
        text.starts_with("No probe has brought back what the server is"),
        "changed again: {text}"
    );
    client.shutdown();
}

#[test]
fn a_probe_stays_with_its_server_when_another_takes_its_id() {
    let _turn = beside_others();
    let fixture = Fixture::new();
    fixture.claude(&json!({}), &[]);
    let desktop = fixture
        .app_folder("Claude")
        .join("claude_desktop_config.json");
    fixture.write(
        &desktop,
        &json!({"mcpServers": {"docs": fixture.stdio("docs", &[])}}).to_string(),
    );
    let mut client = fixture.window();
    assert_eq!(probe(&mut client, "docs"), "ready");
    // Claude Code (read first) gets a server of the same name: it takes the id `docs`.
    fixture.claude(
        &json!({"docs": fixture.stdio("other", &["--tools", "5"])}),
        &[],
    );
    let states = states(&mut client);
    assert_eq!(states["docs"], "not probed", "another server: {states:?}");
    let (fields, text) = details(&mut client, "docs");
    assert_eq!(fields["Used by"][0], "Claude Code");
    assert!(
        text.starts_with("Never probed."),
        "never the other's words: {text}"
    );
    let (_, for_agents) = {
        let mut agents = fixture.start(&json!({}), StartedFor::Tools, NEW);
        let answer = tool(&mut agents, "tools", json!({"server": "docs"}));
        agents.shutdown();
        answer
    };
    assert!(
        for_agents.contains("has never answered a probe"),
        "{for_agents}"
    );
    client.shutdown();
}

#[test]
fn agents_read_the_servers_and_their_tools_and_never_start_one() {
    let _turn = beside_others();
    let fixture = Fixture::new();
    machine(&fixture);
    let mut agents = fixture.start(&json!({}), StartedFor::Tools, NEW);
    let (error, text) = tool(&mut agents, "servers", json!({}));
    assert!(!error);
    let listed: Value = serde_json::from_str(&text).expect("JSON");
    assert!(
        listed["note"]
            .as_str()
            .expect("a note")
            .starts_with("No server has been probed yet")
    );
    assert_eq!(listed["servers"].as_array().expect("servers").len(), 6);
    assert_eq!(listed["unreadable_files"][0]["agent"], "Cursor");
    let (error, text) = tool(&mut agents, "tools", json!({"server": "docs"}));
    assert!(error);
    assert!(text.contains("has never answered a probe"), "{text}");
    // Asked to probe, open calls, or change the person's list, it refuses.
    for action in ["probe", "probe_all", "calls"] {
        let refused = act(&mut agents, action, Some("docs")).expect_err("only reads");
        assert!(
            reason(&refused).starts_with("A run for agents never probes or changes your list"),
            "{refused:#}"
        );
    }
    let refused = agents
        .call::<ListSources>(&SourcesListParams {
            view: "added".into(),
        })
        .expect_err("only reads");
    assert!(reason(&refused).starts_with("A run for agents never probes or changes your list"));
    assert!(
        fixture.log("docs").is_empty(),
        "a run for agents starts nothing"
    );
    assert!(
        !fixture.path("data").join("probes.json").exists(),
        "and writes nothing"
    );

    // The same run for agents, still running, sees what the window's run probed since.
    let mut client = fixture.window();
    assert_eq!(probe(&mut client, "docs"), "ready");
    client.shutdown();
    let (_, text) = tool(&mut agents, "servers", json!({"query": "SEARCH"}));
    let listed: Value = serde_json::from_str(&text).expect("JSON");
    let servers = listed["servers"].as_array().expect("servers");
    assert_eq!(servers.len(), 1, "found by a tool's name: {text}");
    let docs = &servers[0];
    assert_eq!(docs["id"], "docs");
    assert_eq!(docs["agents"], json!(["Claude Code", "Codex"]));
    assert_eq!(
        docs["described"]["instructions"],
        "Search before you fetch."
    );
    assert_eq!(
        docs["described"]["tools"],
        json!(["search", "fetch", "delete_page"])
    );
    assert_eq!(docs["described"]["current"], true);
    let (error, text) = tool(
        &mut agents,
        "tools",
        json!({"server": "DOCS", "tool": "search"}),
    );
    assert!(!error, "{text}");
    let tools: Value = serde_json::from_str(&text).expect("JSON");
    assert_eq!(tools["tools"].as_array().expect("tools").len(), 1);
    assert_eq!(tools["tools"][0]["readOnlyHint"], true);
    assert_eq!(tools["tools"][0]["inputSchema"]["required"], json!(["q"]));
    assert_eq!(tools["instructions"], "Search before you fetch.");
    let (error, text) = tool(&mut agents, "tools", json!({"server": "nope"}));
    assert!(error);
    assert!(
        text.contains("the servers are: docs, approved · project"),
        "{text}"
    );
    let (error, _) = tool(
        &mut agents,
        "tools",
        json!({"server": "docs", "tool": "nope"}),
    );
    assert!(error);
    assert_eq!(
        fixture
            .log("docs")
            .iter()
            .filter(|line| *line == "initialize")
            .count(),
        1,
        "the window's probe alone"
    );
    agents.shutdown();
}

fn add(
    fixture: &Fixture,
    client: &mut Client,
    name: &str,
    url: &str,
    token: Option<&str>,
) -> anyhow::Result<String> {
    let mut fields = BTreeMap::new();
    fields.insert("name".to_owned(), SourceValue::Text(name.to_owned()));
    let url_secret = format!("source:added:{name}:url");
    fixture.set_secret(&url_secret, url);
    fields.insert("url".to_owned(), SourceValue::Secret { secret: url_secret });
    if let Some(token) = token {
        let token_secret = format!("source:added:{name}:token");
        fixture.set_secret(&token_secret, token);
        fields.insert(
            "token".to_owned(),
            SourceValue::Secret {
                secret: token_secret,
            },
        );
    }
    client
        .call_waiting::<AddSource>(
            &SourceAddParams {
                view: "added".into(),
                fields,
                proposal: None,
            },
            Duration::from_mins(1),
        )
        .map(|added| added.note.unwrap_or_default())
}

#[test]
fn your_own_servers_are_added_probed_and_removed() {
    let _turn = beside_others();
    let fixture = Fixture::new();
    fixture.claude(&json!({}), &[]);
    let web = fixture.web("mine", &["--era", "legacy", "--token", "tok-999"]);
    let mut client = fixture.window();
    // A run for agents, started before: it sees the person's list as the window's run changes it.
    let mut agents = fixture.start(&json!({}), StartedFor::Tools, NEW);
    let ids_for_agents = |agents: &mut Client| -> Vec<String> {
        let listed: Value =
            serde_json::from_str(&tool(agents, "servers", json!({})).1).expect("JSON");
        listed["servers"]
            .as_array()
            .expect("servers")
            .iter()
            .map(|server| server["id"].as_str().expect("an id").to_owned())
            .collect()
    };
    assert_eq!(ids_for_agents(&mut agents), Vec::<String>::new());
    assert_eq!(
        add(
            &fixture,
            &mut client,
            "mine",
            &format!("{}?k={SECRET}", web.url()),
            Some("tok-999")
        )
        .expect("added"),
        "Added; probing it"
    );
    assert_eq!(settled(&mut client)["mine"], "ready");
    let row = row_of(&mut client, "mine");
    assert_eq!(cell(&row, "agents"), "you");
    let (_, for_agents) = tool(&mut agents, "servers", json!({}));
    let mine: Value = serde_json::from_str(&for_agents).expect("JSON");
    assert_eq!(mine["servers"][0]["id"], "mine", "{for_agents}");
    assert_eq!(mine["servers"][0]["state"], "ready", "{for_agents}");
    assert!(!for_agents.contains(SECRET) && !for_agents.contains("tok-999"));
    let listed = client
        .call::<ListSources>(&SourcesListParams {
            view: "added".into(),
        })
        .expect("listed");
    assert_eq!(listed.sources.len(), 1);
    let source = &listed.sources[0];
    assert_eq!(source.count, Some(3));
    assert!(
        matches!(source.fields.get("url"), Some(SourceValue::Secret { .. })),
        "the address stays a secret"
    );
    let refusal = |result: anyhow::Result<String>| reason(&result.expect_err("refused"));
    assert_eq!(
        refusal(add(&fixture, &mut client, "mine", &web.url(), None)),
        "A server of yours has this name already"
    );
    assert_eq!(
        refusal(add(&fixture, &mut client, " ", &web.url(), None)),
        "A name is needed"
    );
    assert_eq!(
        refusal(add(
            &fixture,
            &mut client,
            "ftp",
            "ftp://example.com/x",
            None
        )),
        "Not a web address (http or https)"
    );
    // A wrong token: refused by the server, said in the plugin's words.
    add(&fixture, &mut client, "wrong", &web.url(), Some("tok-000")).expect("added");
    assert_eq!(settled(&mut client)["wrong"], "needs sign-in");
    let mut seen = fixture.kept();
    seen.push_str(&std::fs::read_to_string(fixture.path("data").join("added.json")).expect("kept"));
    let _ = write!(seen, "{:?}", details(&mut client, "mine"));
    assert!(
        !seen.contains(SECRET) && !seen.contains("tok-999"),
        "{seen}"
    );
    let done = client
        .call_waiting::<RemoveSource>(
            &SourceRemoveParams {
                view: "added".into(),
                id: "mine".into(),
            },
            Duration::from_mins(1),
        )
        .expect("removed");
    assert_eq!(done.note.as_deref(), Some("Removed"));
    assert!(!states(&mut client).contains_key("mine"));
    assert_eq!(ids_for_agents(&mut agents), ["wrong"]);
    agents.shutdown();
    assert!(
        !fixture.kept().contains("\"mine\""),
        "its probe goes with it"
    );
    client.shutdown();
    // Started again: the person's list is kept.
    let mut again = fixture.window();
    assert_eq!(
        states(&mut again).keys().cloned().collect::<Vec<_>>(),
        ["wrong"]
    );
    again.shutdown();
}

#[test]
fn the_window_speaks_chinese() {
    let _turn = beside_others();
    let fixture = Fixture::new();
    machine(&fixture);
    let mut client = fixture.start(&json!({"locale": "zh-CN"}), StartedFor::Window, NEW);
    assert_eq!(client.manifest.title, "MCP 服务管理");
    let states = states(&mut client);
    assert_eq!(states["docs"], "未探测");
    assert_eq!(states["stranger · project"], "未批准");
    let (_, text) = details(&mut client, "docs");
    assert!(text.starts_with("还没探测过"), "{text}");
    client.shutdown();
}

/// The servers of the call tests: `docs` (stdio, legacy, a key in its environment), `web`
/// (HTTP, modern), `old_web` (HTTP, legacy); each with the tools for calls.
fn callable_machine(fixture: &Fixture, web: &Web, old_web: &Web) {
    let mut docs = fixture.stdio("docs", &["--era", "legacy", "--callables"]);
    docs["env"] = json!({"FAKE_KEY": SECRET});
    fixture.claude(
        &json!({
            "docs": docs,
            "web": {"type": "http", "url": web.url()},
            "old_web": {"type": "http", "url": old_web.url()}
        }),
        &[],
    );
}

fn agents(fixture: &Fixture) -> Client {
    fixture.start(&json!({}), StartedFor::Tools, NEW)
}

fn calls_in(fixture: &Fixture, name: &str) -> usize {
    fixture
        .log(name)
        .iter()
        .filter(|line| *line == "tools/call")
        .count()
}

#[test]
fn calls_go_only_to_servers_the_person_opened_and_give_what_came_back() {
    let _turn = beside_others();
    let fixture = Fixture::new();
    let web = fixture.web("web", &["--era", "modern", "--callables"]);
    let old_web = fixture.web("old_web", &["--era", "legacy", "--callables"]);
    callable_machine(&fixture, &web, &old_web);
    let mut window = fixture.window();
    for id in ["docs", "web", "old_web"] {
        assert_eq!(probe(&mut window, id), "ready", "{id}");
    }
    let call = |agents: &mut Client, server: &str, name: &str, arguments: Value| {
        tool(
            agents,
            "call",
            json!({"server": server, "tool": name, "arguments": arguments}),
        )
    };

    // Closed until the person opens it: nothing is started.
    let mut run = agents(&fixture);
    let (error, text) = call(&mut run, "docs", "search", json!({"q": "pages"}));
    assert!(
        error && text.contains("not open to agents' calls"),
        "{text}"
    );
    assert_eq!(calls_in(&fixture, "docs"), 0);
    run.shutdown();

    // The person opens it: the table and details say so, and the agents see it.
    let note = act(&mut window, "calls", Some("docs")).expect("opened");
    assert!(note.starts_with("docs: agents may call"), "{note}");
    assert_eq!(cell(&row_of(&mut window, "docs"), "calls"), "on");
    assert_eq!(cell(&row_of(&mut window, "web"), "calls"), "");
    assert_eq!(details(&mut window, "docs").0["Calls"], ["on"]);
    act(&mut window, "calls", Some("web")).expect("opened");
    act(&mut window, "calls", Some("old_web")).expect("opened");

    let mut run = agents(&fixture);
    let (_, listed) = tool(&mut run, "servers", json!({}));
    let listed: Value = serde_json::from_str(&listed).expect("JSON");
    let open: BTreeMap<String, bool> = listed["servers"]
        .as_array()
        .expect("servers")
        .iter()
        .map(|server| {
            (
                server["id"].as_str().expect("id").to_owned(),
                server["calls"] == true,
            )
        })
        .collect();
    assert_eq!(open.values().filter(|open| **open).count(), 3, "{open:?}");
    let (_, tools) = tool(&mut run, "tools", json!({"server": "docs"}));
    assert!(tools.contains("\"callable\": true"), "{tools}");

    // A tool the server marks read-only: called, its words given, its structured content once.
    let (error, text) = call(&mut run, "docs", "search", json!({"q": "pages"}));
    assert!(!error, "{text}");
    assert!(
        text.starts_with("Called search of docs\nfound pages"),
        "{text}"
    );
    assert_eq!(text.matches("\"hits\"").count(), 1, "given once: {text}");
    assert_eq!(calls_in(&fixture, "docs"), 1);

    // Other content named; an embedded text given.
    let (error, text) = call(&mut run, "docs", "pictured", json!({}));
    assert!(!error, "{text}");
    assert!(
        text.contains("[image, image/png, 8 bytes]")
            && text.contains("[link: fake://page/7, page 7]")
            && text.contains("page eight"),
        "{text}"
    );

    // A tool with no hints may destroy: this host gives the plugin no way to ask (as the window,
    // or an agent that shows no questions), so nothing is called.
    let before = calls_in(&fixture, "docs");
    let (error, text) = call(&mut run, "docs", "fetch", json!({"id": "7"}));
    assert!(error && text.contains("cannot be asked here"), "{text}");
    assert_eq!(calls_in(&fixture, "docs"), before, "not called");

    // The server's error, its key taken out.
    let (error, text) = call(&mut run, "docs", "fails", json!({}));
    assert!(error, "{text}");
    assert!(
        text.starts_with("fails of docs answered with an error"),
        "{text}"
    );
    assert!(
        text.contains("the key … was refused") && !text.contains(SECRET),
        "{text}"
    );

    // Input the plugin does not give; a tool not found; arguments that are not an object.
    let (error, text) = call(&mut run, "docs", "needs_input", json!({}));
    assert!(error && text.contains("input_required"), "{text}");
    let (error, text) = call(&mut run, "docs", "nothing", json!({}));
    assert!(error && text.contains("nothing"), "{text}");
    let (error, text) = tool(
        &mut run,
        "call",
        json!({"server": "docs", "tool": "search", "arguments": [1]}),
    );
    assert!(error && text.starts_with("arguments:"), "{text}");
    run.shutdown();

    // The window's run calls nothing.
    let (error, text) = call(&mut window, "docs", "search", json!({"q": "x"}));
    assert!(error && text.contains("from agents only"), "{text}");

    window.shutdown();
}

#[test]
fn a_call_with_no_answer_in_time_is_cancelled_and_leaves_no_process() {
    let _turn = alone();
    // Both eras: in the legacy one the greeting takes the first id, so the call's is another.
    for era in ["modern", "legacy"] {
        let fixture = Fixture::new();
        let pid_file = fixture.path("logs").join("child.pid");
        let reaper = Reaper(pid_file.clone());
        let docs = fixture.stdio(
            "docs",
            &[
                "--era",
                era,
                "--callables",
                "--call-slow",
                "30",
                "--child",
                &pid_file.to_string_lossy(),
            ],
        );
        fixture.claude(&json!({"docs": docs}), &[]);
        let mut window = fixture.window();
        assert_eq!(probe(&mut window, "docs"), "ready", "{era}");
        let _ = std::fs::remove_file(&pid_file);
        act(&mut window, "calls", Some("docs")).expect("opened");
        let started = Instant::now();
        // This UnifyTerm waits 10 s for a tool: the plugin ends the request at 6, and the
        // server after it, in time.
        let (done, _) = call_answering(
            &fixture,
            OLD,
            "no",
            &json!({"server": "docs", "tool": "slow_job"}),
        );
        let took = started.elapsed();
        assert_eq!(done["isError"], true, "{era}: {done}");
        assert_eq!(
            done["maybeSent"], true,
            "{era}: counted, it may have been done"
        );
        assert!(
            done.to_string()
                .contains("No answer from docs in 6 s; it may have been done"),
            "{era}: {done}"
        );
        assert!(
            took < Duration::from_secs(10),
            "{era}: within UnifyTerm's wait: {took:?}"
        );
        let child = pid_in(&pid_file);
        assert!(reaper.gone_soon(child), "{era}: the server's child is gone");
        // The cancel names the call (its request id), or the server would pass it over.
        let until = Instant::now() + Duration::from_secs(5);
        while !fixture
            .log("docs")
            .iter()
            .any(|line| line == "cancelled the call under way")
        {
            assert!(
                Instant::now() < until,
                "{era}: no cancel of the call: {:?}",
                fixture.log("docs")
            );
            std::thread::sleep(Duration::from_millis(100));
        }
        window.shutdown();
    }
}

#[test]
fn a_unifyterm_that_waits_longer_gives_a_call_its_time_and_counts_what_may_have_been_done() {
    let _turn = beside_others();
    let fixture = Fixture::new();
    let docs = fixture.stdio(
        "docs",
        &["--era", "modern", "--callables", "--call-slow", "7"],
    );
    fixture.claude(&json!({"docs": docs}), &[]);
    let mut window = fixture.window();
    assert_eq!(probe(&mut window, "docs"), "ready");
    act(&mut window, "calls", Some("docs")).expect("opened");
    let call = |tool: &str| {
        call_answering(
            &fixture,
            NEW,
            "no",
            &json!({"server": "docs", "tool": tool, "arguments": {}}),
        )
        .0
    };
    // 7 s: past what an older UnifyTerm allows (6), well within this one's.
    let started = Instant::now();
    let done = call("slow_job");
    assert_eq!(done["isError"], false, "{done}");
    assert!(done.to_string().contains("slow job done"), "{done}");
    assert!(started.elapsed() >= Duration::from_secs(7));
    assert!(done.get("maybeSent").is_none(), "a send like any: {done}");
    // The tool ran and said it failed: counted.
    let done = call("fails");
    assert_eq!(
        (done["isError"].clone(), done["maybeSent"].clone()),
        (json!(true), json!(true)),
        "{done}"
    );
    // Nothing done: not counted.
    for tool in ["needs_input", "nothing"] {
        let done = call(tool);
        assert_eq!(done["isError"], true, "{tool}: {done}");
        assert!(done.get("maybeSent").is_none(), "{tool}: {done}");
    }
    window.shutdown();
}

/// A run for agents spoken to line by line, as `ut mcp` of UnifyTerm `host` speaks to it,
/// answering the plugin's `person/confirm` with `answer` and keeping each question asked; the
/// answer whole (the test client keeps only the fields it knows).
fn call_answering(
    fixture: &Fixture,
    host: &str,
    answer: &str,
    arguments: &Value,
) -> (Value, Vec<String>) {
    call_answering_secrets(fixture, host, answer, arguments, &[], Duration::ZERO)
}

/// As [`call_answering`], answering the plugin's `secret/get` itself from `secrets`, each after
/// `slow`.
fn call_answering_secrets(
    fixture: &Fixture,
    host: &str,
    answer: &str,
    arguments: &Value,
    secrets: &[(&str, &str)],
    slow: Duration,
) -> (Value, Vec<String>) {
    use std::io::{BufRead as _, BufReader, Write as _};
    // What it says on its errors is kept, and shown should it end.
    let errors = fixture.path("logs").join("plugin-errors.log");
    let mut child = Command::new(plugin())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(std::fs::File::create(&errors).expect("a file"))
        .spawn()
        .expect("the plugin");
    let mut input = child.stdin.take().expect("its input");
    let mut output = BufReader::new(child.stdout.take().expect("its output"));
    let params = InitializeParams {
        protocol: unifyterm_plugin::PROTOCOL,
        host: HostInfo {
            name: "UnifyTerm".into(),
            version: host.into(),
            os: std::env::consts::OS.into(),
        },
        data_dir: fixture.path("data"),
        settings: json!({"home": fixture.home().to_string_lossy(),
                         "app_data": fixture.path("appdata").to_string_lossy()}),
        proxy: None,
        locale: "en".into(),
        started_for: StartedFor::Tools,
    };
    let mut send = |message: Value| {
        writeln!(input, "{message}").expect("sent");
        input.flush().expect("flushed");
    };
    send(json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": params}));
    send(json!({"jsonrpc": "2.0", "id": 2, "method": "tool/call",
                "params": {"name": "call", "arguments": arguments}}));
    let mut asked = Vec::new();
    let done = loop {
        let mut line = String::new();
        if output.read_line(&mut line).expect("read") == 0 {
            let status = child.wait();
            panic!(
                "the plugin ended ({status:?}): {}",
                std::fs::read_to_string(&errors).unwrap_or_default()
            );
        }
        let message: Value = serde_json::from_str(&line).expect("JSON");
        if message["method"] == "person/confirm" {
            asked.push(
                message["params"]["message"]
                    .as_str()
                    .unwrap_or_default()
                    .to_owned(),
            );
            if answer == "-32601" {
                // A UnifyTerm before 0.30.
                send(json!({"jsonrpc": "2.0", "id": message["id"],
                            "error": {"code": -32601, "message": "person/confirm: not offered"}}));
            } else {
                send(json!({"jsonrpc": "2.0", "id": message["id"], "result": {"answer": answer}}));
            }
        } else if message["method"] == "secret/get" {
            std::thread::sleep(slow);
            let name = message["params"]["name"].as_str().unwrap_or_default();
            let result = secrets
                .iter()
                .find(|(kept, _)| *kept == name)
                .map_or(json!({}), |(_, value)| json!({"value": value}));
            send(json!({"jsonrpc": "2.0", "id": message["id"], "result": result}));
        } else if message["id"] == 2 {
            break message["result"].clone();
        }
    };
    send(json!({"jsonrpc": "2.0", "id": 3, "method": "shutdown"}));
    let _ = child.wait();
    (done, asked)
}

#[test]
fn the_person_is_asked_before_a_tool_that_may_destroy() {
    let _turn = beside_others();
    let fixture = Fixture::new();
    fixture.claude(
        &json!({"docs": fixture.stdio("docs", &["--era", "legacy", "--callables"])}),
        &[],
    );
    let mut window = fixture.window();
    assert_eq!(probe(&mut window, "docs"), "ready");
    act(&mut window, "calls", Some("docs")).expect("opened");
    let arguments = json!({"server": "docs", "tool": "delete_page", "arguments": {"id": "page-7"}});

    let (done, asked) = call_answering(&fixture, NEW, "no", &arguments);
    assert_eq!(done["isError"], true);
    assert!(done.to_string().contains("said no"), "{done}");
    assert_eq!(calls_in(&fixture, "docs"), 0, "not called");
    assert_eq!(asked.len(), 1);
    let question = &asked[0];
    assert!(
        question.contains("delete_page")
            && question.contains("docs")
            && question.contains("may change or delete things")
            && question.contains("page-7"),
        "{question}"
    );

    // No way to ask (the agent shows no questions; an older UnifyTerm): nothing is called.
    for answer in ["cannot", "-32601", "maybe"] {
        let (done, asked) = call_answering(&fixture, NEW, answer, &arguments);
        assert_eq!(done["isError"], true, "{answer}");
        assert!(done.get("maybeSent").is_none(), "{answer}: {done}");
        assert!(
            done.to_string().contains("cannot be asked here"),
            "{answer}: {done}"
        );
        assert_eq!(asked.len(), 1, "{answer}");
    }
    assert_eq!(calls_in(&fixture, "docs"), 0, "not called");

    let (done, asked) = call_answering(&fixture, NEW, "yes", &arguments);
    assert_eq!(done["isError"], false, "{done}");
    assert!(done.to_string().contains("deleted"), "{done}");
    assert_eq!(calls_in(&fixture, "docs"), 1, "called once");
    assert_eq!(asked.len(), 1);

    // A tool the server marks read-only asks nothing.
    let (done, asked) = call_answering(
        &fixture,
        NEW,
        "no",
        &json!({"server": "docs", "tool": "search", "arguments": {"q": "x"}}),
    );
    assert_eq!(done["isError"], false, "{done}");
    assert!(asked.is_empty(), "{asked:?}");
    window.shutdown();
}

#[test]
fn calls_over_http_carry_the_headers_and_end_the_session() {
    let _turn = beside_others();
    let fixture = Fixture::new();
    let web = fixture.web("web", &["--era", "modern", "--callables"]);
    let old_web = fixture.web("old_web", &["--era", "legacy", "--callables"]);
    callable_machine(&fixture, &web, &old_web);
    let mut window = fixture.window();
    for id in ["web", "old_web"] {
        assert_eq!(probe(&mut window, id), "ready", "{id}");
        act(&mut window, "calls", Some(id)).expect("opened");
    }
    let call = |agents: &mut Client, server: &str, name: &str, arguments: Value| {
        tool(
            agents,
            "call",
            json!({"server": server, "tool": name, "arguments": arguments}),
        )
    };
    let mut run = agents(&fixture);
    // Over HTTP, modern: the headers the specification asks for, a value not ASCII encoded.
    let (error, text) = call(
        &mut run,
        "web",
        "tagged",
        json!({"region": "Zürich", "count": 3, "note": "x"}),
    );
    assert!(!error, "{text}");
    assert!(text.contains("tagged"), "{text}");
    let (error, text) = call(&mut run, "web", "search", json!({"q": "web"}));
    assert!(!error && text.contains("found web"), "{text}");
    assert!(
        !fixture
            .log("web")
            .iter()
            .any(|line| line.starts_with("refused")),
        "no header refused: {:?}",
        fixture.log("web")
    );
    // Over HTTP, legacy: a session, ended after.
    let deletes = fixture
        .log("old_web")
        .iter()
        .filter(|line| *line == "DELETE")
        .count();
    let (error, text) = call(&mut run, "old_web", "search", json!({"q": "old"}));
    assert!(!error && text.contains("found old"), "{text}");
    let after = fixture
        .log("old_web")
        .iter()
        .filter(|line| *line == "DELETE")
        .count();
    assert_eq!(after, deletes + 1, "the session ended");
    run.shutdown();
    window.shutdown();
}

#[test]
fn a_changed_server_is_closed_to_calls_until_the_person_opens_it_again() {
    let _turn = beside_others();
    let fixture = Fixture::new();
    let docs = |extra: &[&str]| {
        let mut args = vec!["--era", "legacy", "--callables"];
        args.extend_from_slice(extra);
        fixture.stdio("docs", &args)
    };
    fixture.claude(&json!({"docs": docs(&[])}), &[]);
    let mut window = fixture.window();
    assert_eq!(probe(&mut window, "docs"), "ready");
    act(&mut window, "calls", Some("docs")).expect("opened");
    let search = json!({"server": "docs", "tool": "search", "arguments": {"q": "pages"}});
    let mut run = agents(&fixture);
    assert!(!tool(&mut run, "call", search.clone()).0, "open: called");
    run.shutdown();

    fixture.claude(&json!({"docs": docs(&["--tools", "4"])}), &[]);
    let mut run = agents(&fixture);
    let (error, text) = tool(&mut run, "call", search.clone());
    assert!(
        error && text.contains("not open to agents' calls"),
        "{text}"
    );
    run.shutdown();
    assert_eq!(cell(&row_of(&mut window, "docs"), "calls"), "");
    let note = act(&mut window, "calls", Some("docs")).expect("opened again");
    assert!(note.contains("may call"), "{note}");
    // Open, but its tools may differ from the last probe's: probed first.
    let mut run = agents(&fixture);
    let (error, text) = tool(&mut run, "call", search.clone());
    assert!(error && text.contains("not been probed since"), "{text}");
    run.shutdown();
    assert_eq!(probe(&mut window, "docs"), "ready");
    let mut run = agents(&fixture);
    assert!(!tool(&mut run, "call", search.clone()).0, "probed: called");
    run.shutdown();
    let note = act(&mut window, "calls", Some("docs")).expect("closed");
    assert!(note.contains("no longer"), "{note}");
    let mut run = agents(&fixture);
    assert!(tool(&mut run, "call", search).0, "closed: refused");
    run.shutdown();
    window.shutdown();
}

/// The plugin as `ut mcp` of UnifyTerm 0.30 is given it in the settings: agents may do
/// `agents`, the person asked through `confirm`.
fn given_to_ut_mcp(
    fixture: &Fixture,
    agents: unifyterm_plugin::manifest::Agents,
    confirm: unifyterm_plugin::confirm::Confirm,
) -> unifyterm_plugin::tools::Plugin {
    unifyterm_plugin::tools::Plugin {
        name: "mcp".into(),
        command: vec![plugin()],
        params: InitializeParams {
            protocol: unifyterm_plugin::PROTOCOL,
            host: HostInfo {
                name: "UnifyTerm".into(),
                version: NEW.into(),
                os: std::env::consts::OS.into(),
            },
            data_dir: fixture.path("data"),
            settings: json!({"home": fixture.home().to_string_lossy(),
                             "app_data": fixture.path("appdata").to_string_lossy()}),
            proxy: None,
            locale: "en".into(),
            started_for: StartedFor::Tools,
        },
        host: Host::new("mcp", None).asking(confirm),
        agents,
        most: 20,
    }
}

/// A call of `mcp_call` through `ut mcp`, as the agent gets it: whether it is an error, and its
/// texts.
fn through_ut_mcp(
    toolbox: &mut unifyterm_plugin::tools::Toolbox,
    tool: &str,
    arguments: &Value,
) -> (bool, String) {
    let answer = toolbox
        .call(
            "mcp_call",
            &json!({"server": "docs", "tool": tool, "arguments": arguments}),
        )
        .expect("a tool of mcp");
    let text = answer["content"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|piece| piece["text"].as_str())
        .collect::<Vec<_>>()
        .join("\n");
    (answer["isError"] == true, text)
}

/// The pretend server `docs`, set up, probed and opened to calls; its calls take `slow` seconds.
fn opened_docs(fixture: &Fixture, slow: &str) -> Client {
    let docs = fixture.stdio(
        "docs",
        &["--era", "legacy", "--callables", "--call-slow", slow],
    );
    fixture.claude(&json!({"docs": docs}), &[]);
    let mut window = fixture.window();
    assert_eq!(probe(&mut window, "docs"), "ready");
    act(&mut window, "calls", Some("docs")).expect("opened");
    window
}

#[test]
fn through_ut_mcp_of_unifyterm_0_30_the_person_is_asked_sends_are_counted_and_a_call_waits() {
    use std::sync::{Arc, Mutex};
    use unifyterm_plugin::confirm::{Answer, Confirm};
    use unifyterm_plugin::manifest::Agents;
    use unifyterm_plugin::sent::Journal;
    use unifyterm_plugin::tools::Toolbox;
    let _turn = beside_others();

    let fixture = Fixture::new();
    // 12 s: past the 10 s UnifyTerm gives a tool that declares no wait.
    let window = opened_docs(&fixture, "12");
    let shown = Arc::new(Mutex::new(Vec::<String>::new()));
    let answer = Arc::new(Mutex::new(Answer::No));
    let (seen, given) = (Arc::clone(&shown), Arc::clone(&answer));
    let confirm = Confirm::by(Arc::new(move |message: &str| {
        seen.lock().expect("shown").push(message.to_owned());
        *given.lock().expect("answer")
    }));
    let journal = Journal::at(&fixture.path("unifyterm"));
    let mut toolbox = Toolbox::start(
        vec![given_to_ut_mcp(&fixture, Agents::Send, confirm)],
        Some(journal.clone()),
    );
    let lines = || -> Vec<String> { journal.all().into_iter().map(|sent| sent.what).collect() };

    // No: nothing called, nothing counted; the question as the agent's window shows it.
    let long = json!({"id": "page-7", "note": "x".repeat(900)});
    let (error, text) = through_ut_mcp(&mut toolbox, "delete_page", &long);
    assert!(error && text.contains("said no"), "{text}");
    assert_eq!(calls_in(&fixture, "docs"), 0);
    assert!(lines().is_empty(), "{:?}", lines());
    let question = shown.lock().expect("shown")[0].clone();
    let (who, asked) = question.split_once(" asks: ").expect("who asks, first");
    assert!(who.ends_with("(mcp)"), "{question}");
    assert!(
        asked.contains("delete_page")
            && asked.contains("may change or delete things")
            && asked.contains("page-7")
            && asked.ends_with('…')
            && asked.chars().count() <= 500,
        "the plugin shortened it, not UnifyTerm: {asked}"
    );

    // Yes: called, and counted as a send.
    *answer.lock().expect("answer") = Answer::Yes;
    let (error, text) = through_ut_mcp(&mut toolbox, "delete_page", &json!({"id": "page-7"}));
    assert!(!error && text.contains("deleted"), "{text}");
    assert_eq!(lines().len(), 1, "{:?}", lines());
    assert!(
        lines()[0].starts_with("mcp_call: Called delete_page of docs"),
        "{:?}",
        lines()
    );

    // The tool ran and said it failed: counted, as it may have been sent.
    let (error, text) = through_ut_mcp(&mut toolbox, "fails", &json!({}));
    assert!(
        error && text.contains("may have been sent") && !text.contains("did not send"),
        "{text}"
    );
    assert_eq!(lines().len(), 2);
    assert!(lines()[1].contains("may have been sent"), "{:?}", lines());

    // Nothing done (the server wants input this plugin does not give): not counted.
    let (error, text) = through_ut_mcp(&mut toolbox, "needs_input", &json!({}));
    assert!(error && text.contains("did not send"), "{text}");
    assert_eq!(lines().len(), 2);

    // 12 s: UnifyTerm waits as long as mcp_call says it may take.
    let started = Instant::now();
    let (error, text) = through_ut_mcp(&mut toolbox, "slow_job", &json!({}));
    assert!(!error && text.contains("slow job done"), "{text}");
    assert!(started.elapsed() >= Duration::from_secs(12));
    assert_eq!(lines().len(), 3);
    assert_eq!(
        shown.lock().expect("shown").len(),
        2,
        "asked only for delete_page"
    );
    assert_eq!(
        calls_in(&fixture, "docs"),
        4,
        "delete_page, fails, needs_input (it did nothing), slow_job"
    );
    toolbox.shutdown();
    window.shutdown();
}

#[test]
fn through_ut_mcp_mcp_call_is_offered_only_to_send_and_needs_a_way_to_ask() {
    use unifyterm_plugin::confirm::Confirm;
    use unifyterm_plugin::manifest::Agents;
    use unifyterm_plugin::sent::Journal;
    use unifyterm_plugin::tools::Toolbox;
    let _turn = beside_others();

    let fixture = Fixture::new();
    let window = opened_docs(&fixture, "0");
    let journal = Journal::at(&fixture.path("unifyterm"));
    let names = |toolbox: &Toolbox| -> Vec<String> {
        toolbox
            .list()
            .iter()
            .filter_map(|tool| tool["name"].as_str().map(str::to_owned))
            .collect()
    };
    // Where the person does not let it send, UnifyTerm does not even list mcp_call.
    let drafts = Toolbox::start(
        vec![given_to_ut_mcp(&fixture, Agents::Draft, Confirm::default())],
        Some(journal.clone()),
    );
    assert_eq!(names(&drafts), ["mcp_servers", "mcp_tools"]);
    drafts.shutdown();
    // No way to ask (the agent's program shows no questions): refused, not counted; a tool that
    // only reads goes through.
    let mut toolbox = Toolbox::start(
        vec![given_to_ut_mcp(&fixture, Agents::Send, Confirm::default())],
        Some(journal.clone()),
    );
    assert!(names(&toolbox).contains(&"mcp_call".to_owned()));
    let (error, text) = through_ut_mcp(&mut toolbox, "delete_page", &json!({"id": "page-8"}));
    assert!(error && text.contains("cannot be asked here"), "{text}");
    assert_eq!(journal.all(), []);
    let (error, text) = through_ut_mcp(&mut toolbox, "search", &json!({"q": "pages"}));
    assert!(!error, "{text}");
    assert_eq!(journal.all().len(), 1);
    assert_eq!(calls_in(&fixture, "docs"), 1, "search alone");
    toolbox.shutdown();
    window.shutdown();
}

#[test]
fn a_call_over_http_with_no_answer_in_time_is_closed_and_answered_in_time() {
    let _turn = beside_others();
    let fixture = Fixture::new();
    let web = fixture.web(
        "web",
        &["--era", "modern", "--callables", "--call-slow", "30"],
    );
    let old_web = fixture.web(
        "old_web",
        &["--era", "legacy", "--callables", "--call-slow", "30"],
    );
    fixture.claude(
        &json!({"web": {"type": "http", "url": web.url()},
                "old_web": {"type": "http", "url": old_web.url()}}),
        &[],
    );
    let mut window = fixture.window();
    for id in ["web", "old_web"] {
        assert_eq!(probe(&mut window, id), "ready", "{id}");
        act(&mut window, "calls", Some(id)).expect("opened");
    }
    // As a UnifyTerm that waits 10 s: the plugin answers within it, its session ended or not.
    for id in ["web", "old_web"] {
        let started = Instant::now();
        let (done, _) = call_answering(
            &fixture,
            OLD,
            "no",
            &json!({"server": id, "tool": "slow_job"}),
        );
        let took = started.elapsed();
        assert_eq!(done["maybeSent"], true, "{id}: {done}");
        assert!(
            done.to_string().contains(&format!(
                "No answer from {id} in 6 s; it may have been done"
            )),
            "{id}: {done}"
        );
        assert!(
            took < Duration::from_secs(10),
            "{id}: within UnifyTerm's wait: {took:?}"
        );
    }
    window.shutdown();
}

#[test]
fn a_session_end_that_never_answers_holds_neither_a_probe_nor_a_call() {
    let _turn = alone();
    let fixture = Fixture::new();
    let web = fixture.web(
        "old_web",
        &["--era", "legacy", "--callables", "--delete-hangs"],
    );
    fixture.claude(&json!({"old_web": {"type": "http", "url": web.url()}}), &[]);
    let mut window = fixture.window();
    // The end of a session hangs 60 s here; the plugin gives it 1 s. 20 s tells the two apart
    // on a busy machine too (with every suite at once a call took 5.8 s; alone, 1 to 2).
    let held = Duration::from_secs(20);
    let started = Instant::now();
    assert_eq!(probe(&mut window, "old_web"), "ready");
    let took = started.elapsed();
    assert!(took < held, "the probe: {took:?}");
    act(&mut window, "calls", Some("old_web")).expect("opened");
    let started = Instant::now();
    let (done, _) = call_answering(
        &fixture,
        NEW,
        "no",
        &json!({"server": "old_web", "tool": "search", "arguments": {"q": "x"}}),
    );
    let took = started.elapsed();
    assert_eq!(done["isError"], false, "{done}");
    assert!(took < held, "the call: {took:?}");
    let deletes = fixture
        .log("old_web")
        .iter()
        .filter(|line| *line == "DELETE")
        .count();
    assert_eq!(deletes, 2, "each tried to end its session");
    window.shutdown();
}

#[test]
fn servers_gone_from_every_file_leave_the_open_list_at_the_next_c() {
    let _turn = beside_others();
    let fixture = Fixture::new();
    let docs = fixture.stdio("docs", &["--era", "legacy", "--callables"]);
    let notes = fixture.stdio("notes", &["--era", "legacy", "--callables"]);
    let opened = || -> Vec<String> {
        let text =
            std::fs::read_to_string(fixture.path("data").join("calls.json")).unwrap_or_default();
        serde_json::from_str::<BTreeMap<String, Value>>(&text)
            .unwrap_or_default()
            .into_keys()
            .collect()
    };
    fixture.claude(&json!({"docs": docs, "notes": notes}), &[]);
    let mut window = fixture.window();
    act(&mut window, "calls", Some("docs")).expect("opened");
    assert_eq!(opened(), ["docs"]);
    // Gone, then back unchanged at the same place: the one the person opened, still open.
    fixture.claude(&json!({"notes": notes}), &[]);
    fixture.claude(&json!({"docs": docs, "notes": notes}), &[]);
    assert_eq!(cell(&row_of(&mut window, "docs"), "calls"), "on");
    // Gone when the person next presses c: it leaves the list, and coming back it is closed.
    fixture.claude(&json!({"notes": notes}), &[]);
    act(&mut window, "calls", Some("notes")).expect("opened");
    assert_eq!(opened(), ["notes"]);
    fixture.claude(&json!({"docs": docs, "notes": notes}), &[]);
    assert_eq!(cell(&row_of(&mut window, "docs"), "calls"), "");
    window.shutdown();
}

#[test]
fn a_damaged_list_of_open_servers_opens_none() {
    let _turn = beside_others();
    let fixture = Fixture::new();
    fixture.claude(
        &json!({"docs": fixture.stdio("docs", &["--era", "legacy", "--callables"])}),
        &[],
    );
    let mut window = fixture.window();
    assert_eq!(probe(&mut window, "docs"), "ready");
    act(&mut window, "calls", Some("docs")).expect("opened");
    let search = json!({"server": "docs", "tool": "search", "arguments": {"q": "x"}});
    assert_eq!(
        call_answering(&fixture, NEW, "no", &search).0["isError"],
        false
    );
    // Half a file (a disk that filled up, a hand that edited it): nothing is open.
    let file = fixture.path("data").join("calls.json");
    std::fs::write(&file, "{\"docs\": {\"at\": 1, \"finger").expect("written");
    let (done, _) = call_answering(&fixture, NEW, "no", &search);
    assert_eq!(done["isError"], true, "{done}");
    assert!(
        done.to_string().contains("not open to agents' calls"),
        "{done}"
    );
    assert_eq!(calls_in(&fixture, "docs"), 1, "the first call alone");
    window.shutdown();
}

#[test]
fn the_same_world_gives_agents_the_same_bytes() {
    let _turn = beside_others();
    let fixture = Fixture::new();
    let web = fixture.web("web", &["--era", "modern", "--callables"]);
    let old_web = fixture.web("old_web", &["--era", "legacy", "--callables"]);
    callable_machine(&fixture, &web, &old_web);
    let mut window = fixture.window();
    for id in ["docs", "web", "old_web"] {
        assert_eq!(probe(&mut window, id), "ready", "{id}");
        act(&mut window, "calls", Some(id)).expect("opened");
    }
    // Two runs for agents over the same files, probes and servers: the same answers.
    let answers = || -> Vec<String> {
        let mut run = agents(&fixture);
        let mut said = vec![
            tool(&mut run, "servers", json!({})).1,
            tool(&mut run, "tools", json!({"server": "docs"})).1,
        ];
        for server in ["docs", "web", "old_web"] {
            said.push(
                tool(
                    &mut run,
                    "call",
                    json!({"server": server, "tool": "search", "arguments": {"q": "pages"}}),
                )
                .1,
            );
        }
        run.shutdown();
        said
    };
    let first = answers();
    assert!(first.iter().all(|text| !text.is_empty()));
    for _ in 0..2 {
        assert_eq!(answers(), first);
    }
    window.shutdown();
}

#[test]
fn a_server_on_this_machine_is_reached_past_any_proxy() {
    let _turn = beside_others();
    let fixture = Fixture::new();
    let web = fixture.web("web", &["--era", "modern", "--callables"]);
    fixture.claude(&json!({"web": {"type": "http", "url": web.url()}}), &[]);
    // UnifyTerm's proxy, here one that answers nothing: 127.0.0.1 through it would be its own
    // machine. (The environment's, ALL_PROXY on a Mac, goes the same way: the agent's proxy is
    // set to none.)
    let params = InitializeParams {
        protocol: unifyterm_plugin::PROTOCOL,
        host: HostInfo {
            name: "UnifyTerm".into(),
            version: NEW.into(),
            os: std::env::consts::OS.into(),
        },
        data_dir: fixture.path("data"),
        settings: json!({"home": fixture.home().to_string_lossy(),
                         "app_data": fixture.path("appdata").to_string_lossy()}),
        proxy: Some("http://127.0.0.1:9".into()),
        locale: "en".into(),
        started_for: StartedFor::Window,
    };
    let (mut window, _) =
        Client::start(&[plugin()], &params, fixture.host.clone()).expect("started");
    assert!(web.url().contains("127.0.0.1"), "{}", web.url());
    assert_eq!(probe(&mut window, "web"), "ready");
    window.shutdown();
}

#[test]
fn a_server_closed_while_an_agents_run_lives_is_closed_to_it_at_once() {
    let _turn = beside_others();
    let fixture = Fixture::new();
    fixture.claude(
        &json!({"docs": fixture.stdio("docs", &["--era", "legacy", "--callables"])}),
        &[],
    );
    let mut window = fixture.window();
    assert_eq!(probe(&mut window, "docs"), "ready");
    act(&mut window, "calls", Some("docs")).expect("opened");
    // One run for an agent, kept for its whole session (as `ut mcp` is).
    let mut run = agents(&fixture);
    let search = json!({"server": "docs", "tool": "search", "arguments": {"q": "x"}});
    assert!(!tool(&mut run, "call", search.clone()).0, "open: called");
    act(&mut window, "calls", Some("docs")).expect("closed");
    let (error, text) = tool(&mut run, "call", search.clone());
    assert!(
        error && text.contains("not open to agents' calls"),
        "{text}"
    );
    act(&mut window, "calls", Some("docs")).expect("opened again");
    assert!(!tool(&mut run, "call", search).0, "open again: called");
    assert_eq!(calls_in(&fixture, "docs"), 2);
    run.shutdown();
    window.shutdown();
}

#[test]
fn a_server_you_add_is_called_by_an_agents_run_started_before() {
    let _turn = beside_others();
    let fixture = Fixture::new();
    fixture.claude(&json!({}), &[]);
    let web = fixture.web(
        "mine",
        &["--era", "legacy", "--token", "tok-999", "--callables"],
    );
    let mut window = fixture.window();
    // A run for agents lives as long as the agent's session: here, from before the add.
    let mut agents = fixture.start(&json!({}), StartedFor::Tools, NEW);
    add(
        &fixture,
        &mut window,
        "mine",
        &format!("{}?k={SECRET}", web.url()),
        Some("tok-999"),
    )
    .expect("added");
    assert_eq!(settled(&mut window)["mine"], "ready");
    act(&mut window, "calls", Some("mine")).expect("opened");
    // Its address and token are UnifyTerm's secrets, read as the call goes.
    let search = json!({"server": "mine", "tool": "search", "arguments": {"q": "x"}});
    let (error, text) = tool(&mut agents, "call", search.clone());
    assert!(!error, "{text}");
    assert!(
        !text.contains(SECRET) && !text.contains("tok-999"),
        "{text}"
    );
    // Removed in the window: gone for the same run.
    window
        .call_waiting::<RemoveSource>(
            &SourceRemoveParams {
                view: "added".into(),
                id: "mine".into(),
            },
            Duration::from_mins(1),
        )
        .expect("removed");
    let (error, text) = tool(&mut agents, "call", search);
    assert!(error && text.contains("mine"), "{text}");
    agents.shutdown();
    window.shutdown();
}

#[test]
fn reading_your_servers_secrets_is_in_a_calls_time() {
    let _turn = alone();
    let fixture = Fixture::new();
    fixture.claude(&json!({}), &[]);
    let web = fixture.web(
        "mine",
        &[
            "--era",
            "legacy",
            "--token",
            "tok-999",
            "--callables",
            "--call-slow",
            "30",
        ],
    );
    let mut window = fixture.window();
    add(&fixture, &mut window, "mine", &web.url(), Some("tok-999")).expect("added");
    assert_eq!(settled(&mut window)["mine"], "ready");
    act(&mut window, "calls", Some("mine")).expect("opened");
    // A UnifyTerm that waits 10 s, and gives each secret after 2.5 s: the plugin still answers
    // within its wait (6 s for all, the secrets included, and then the server ended).
    let started = Instant::now();
    let (done, _) = call_answering_secrets(
        &fixture,
        OLD,
        "no",
        &json!({"server": "mine", "tool": "slow_job"}),
        &[
            ("source:added:mine:url", &web.url()),
            ("source:added:mine:token", "tok-999"),
        ],
        Duration::from_millis(2500),
    );
    let took = started.elapsed();
    assert_eq!(done["isError"], true, "{done}");
    assert!(
        took < Duration::from_secs(10),
        "within UnifyTerm's wait: {took:?}: {done}"
    );
    window.shutdown();
}

#[test]
fn a_name_two_servers_answer_to_is_refused_not_guessed() {
    let _turn = beside_others();
    let fixture = Fixture::new();
    fixture.claude(
        &json!({"Docs": fixture.stdio("one", &["--era", "legacy", "--callables"]),
                "docs": fixture.stdio("two", &["--era", "legacy", "--callables"])}),
        &[],
    );
    let mut window = fixture.window();
    for id in ["Docs", "docs"] {
        assert_eq!(probe(&mut window, id), "ready", "{id}");
        act(&mut window, "calls", Some(id)).expect("opened");
    }
    let mut run = agents(&fixture);
    // Its id exactly: that server.
    let (error, text) = tool(&mut run, "tools", json!({"server": "docs"}));
    assert!(!error, "{text}");
    // In another case: either could be meant; neither is guessed, for a look or a call.
    for (name, arguments) in [
        ("tools", json!({"server": "DOCS"})),
        (
            "call",
            json!({"server": "DOCS", "tool": "search", "arguments": {"q": "x"}}),
        ),
    ] {
        let (error, text) = tool(&mut run, name, arguments);
        assert!(error, "{name}: {text}");
        assert!(
            text.contains("More than one server answers to \"DOCS\"")
                && text.contains("Docs, docs"),
            "{name}: {text}"
        );
    }
    assert_eq!(
        calls_in(&fixture, "one") + calls_in(&fixture, "two"),
        0,
        "nothing called"
    );
    run.shutdown();
    window.shutdown();
}

/// Started for the web page beside the window: it says so; it lists the servers as the
/// window does; what either run probes is the other's, and the call switch is one for both (the
/// newest files); a server of the person's added there is the window's at once, its name refused
/// there; nothing is told.
#[test]
#[allow(clippy::too_many_lines)]
fn a_run_for_the_web_page_shares_the_probes_the_call_switches_and_the_servers() {
    use ut_testkit::web::{WebRun, methods};
    let _turn = beside_others();
    let fixture = Fixture::new();
    let docs = fixture.stdio("docs", &["--era", "legacy", "--callables"]);
    let notes = fixture.stdio("notes", &["--era", "legacy", "--callables"]);
    fixture.claude(&json!({"docs": docs, "notes": notes}), &[]);
    let mut window = fixture.window();
    let settings = json!({"home": fixture.home().to_string_lossy(),
                          "app_data": fixture.path("appdata").to_string_lossy()});
    let mut web = WebRun::start(Path::new(&plugin()), &fixture.path("data"), &settings);
    assert_eq!(web.manifest["startedFor"], "web");
    let web_states = |web: &mut WebRun| -> BTreeMap<String, String> {
        let answer = web
            .call("rows/list", &json!({"view": "servers"}))
            .expect("rows");
        serde_json::from_value::<Vec<Row>>(answer["rows"].clone())
            .expect("rows")
            .iter()
            .map(|row| (row.id.clone(), cell(row, "state")))
            .collect()
    };
    assert_eq!(
        web_states(&mut web).keys().collect::<Vec<_>>(),
        states(&mut window).keys().collect::<Vec<_>>()
    );
    let web_act = |web: &mut WebRun, action: &str, item: &str| -> Value {
        web.call(
            "action/run",
            &json!({"action": action, "view": "servers", "item": item}),
        )
        .expect("done on the web page")
    };

    assert_eq!(web_act(&mut web, "probe", "docs")["note"], "Probing…");
    let until = Instant::now() + WAIT;
    while states(&mut window)["docs"] != "ready" {
        assert!(Instant::now() < until, "the web page's probe in the window");
        std::thread::sleep(Duration::from_millis(100));
    }
    assert_eq!(probe(&mut window, "notes"), "ready");
    assert_eq!(web_states(&mut web)["notes"], "ready", "the window's probe");

    let opened = || -> Vec<String> {
        let text =
            std::fs::read_to_string(fixture.path("data").join("calls.json")).unwrap_or_default();
        serde_json::from_str::<BTreeMap<String, Value>>(&text)
            .unwrap_or_default()
            .into_keys()
            .collect()
    };
    web_act(&mut web, "calls", "docs");
    assert_eq!(opened(), ["docs"]);
    assert_eq!(cell(&row_of(&mut window, "docs"), "calls"), "on");
    act(&mut window, "calls", Some("docs")).expect("closed in the window");
    assert_eq!(opened(), Vec::<String>::new());
    web_act(&mut web, "calls", "docs");
    assert_eq!(opened(), ["docs"], "opened again, from the newest file");

    web.secrets.insert(
        "source:added:mine:url".to_owned(),
        "http://127.0.0.1:9/mcp".to_owned(),
    );
    web.call(
        "sources/add",
        &json!({"view": "added",
                "fields": {"name": "mine", "url": {"secret": "source:added:mine:url"}}}),
    )
    .expect("added on the web page");
    let listed = window
        .call::<ListSources>(&SourcesListParams {
            view: "added".into(),
        })
        .expect("listed");
    assert_eq!(
        serde_json::to_value(&listed).expect("JSON")["sources"][0]["id"],
        "mine"
    );
    let taken = add(
        &fixture,
        &mut window,
        "mine",
        "http://127.0.0.1:9/mcp",
        None,
    )
    .expect_err("a name taken on the web page");
    assert_eq!(reason(&taken), "A server of yours has this name already");
    assert_eq!(
        methods(&web.notices(Duration::from_secs(1))),
        Vec::<String>::new()
    );
    window.shutdown();
}
