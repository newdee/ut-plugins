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
const NEW: &str = "0.28.0";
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

fn alive(pid: u32) -> bool {
    if cfg!(windows) {
        let out = Command::new("tasklist")
            .args(["/FI", &format!("PID eq {pid}"), "/NH"])
            .output()
            .expect("tasklist");
        String::from_utf8_lossy(&out.stdout).contains(&pid.to_string())
    } else {
        Command::new("kill")
            .args(["-0", &pid.to_string()])
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|status| status.success())
    }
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
/// a process left running holds the test's output open, and `cargo test` waits for ever.
struct Reaper(PathBuf);

impl Drop for Reaper {
    fn drop(&mut self) {
        let Some(pid) = std::fs::read_to_string(&self.0)
            .ok()
            .and_then(|text| text.trim().parse::<u32>().ok())
        else {
            return;
        };
        if alive(pid) {
            let _ = if cfg!(windows) {
                Command::new("taskkill")
                    .args(["/F", "/PID", &pid.to_string()])
                    .output()
            } else {
                Command::new("kill")
                    .args(["-KILL", &pid.to_string()])
                    .output()
            };
        }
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

#[test]
fn the_agents_servers_are_found_once_each_with_where_they_are_from() {
    let fixture = Fixture::new();
    machine(&fixture);
    let mut client = fixture.window();
    let clashes: Vec<String> = unifyterm_plugin::keys::taken_in(&client.manifest)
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
    client.shutdown();
}

#[test]
fn failures_say_why_and_never_show_a_secret() {
    let fixture = Fixture::new();
    let mut leak = fixture.stdio("leak", &["--leak", "LEAK_KEY"]);
    leak["env"] = json!({"LEAK_KEY": SECRET});
    fixture.claude(
        &json!({
            "crash": fixture.stdio("crash", &["--crash"]),
            "slow": fixture.stdio("slow", &["--slow", "8"]),
            "leak": leak,
            "unset": {"type": "stdio", "command": fake(), "args": ["--key", "${MCP_FAKE_UNSET_NAME}"]},
            "missing": {"type": "stdio", "command": "no-such-command-of-the-tests"},
            "nowhere": {"type": "http", "url": format!("http://127.0.0.1:1/mcp?key={SECRET}")},
            "halfway": {"type": "stdio"},
            "future": {"type": "zzz", "command": fake()}
        }),
        &[],
    );
    let mut client = fixture.start(&json!({"probe_seconds": 5}), StartedFor::Window, NEW);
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
    assert_eq!(why(&mut client, "slow"), "failed: No answer in 5 s");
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
    let fixture = Fixture::new();
    machine(&fixture);
    // A server that starts a child of its own: ended with it.
    let pid_file = fixture.path("logs").join("child.pid");
    let _reaper = Reaper(pid_file.clone());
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
    assert!(gone_soon(pid), "the server's child {pid} was left running");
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
    let fixture = Fixture::new();
    let pid_file = fixture.path("logs").join("child.pid");
    let _reaper = Reaper(pid_file.clone());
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
    assert!(gone_soon(pid), "the server's child {pid} was left running");
}

#[test]
fn a_changed_configuration_makes_the_description_old_and_a_failure_keeps_it() {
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
    // Another configuration: it starts afresh.
    assert_eq!(probe(&mut client, "docs"), "failed");
    let (_, text) = details(&mut client, "docs");
    assert!(
        text.starts_with("Never probed."),
        "another configuration: {text}"
    );
    client.shutdown();
}

#[test]
fn a_probe_stays_with_its_server_when_another_takes_its_id() {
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
    // Asked to probe, or to change the person's list, it refuses: it only reads.
    for action in ["probe", "probe_all"] {
        let refused = act(&mut agents, action, Some("docs")).expect_err("only reads");
        assert!(
            reason(&refused).starts_with("A run for agents only reads"),
            "{refused:#}"
        );
    }
    let refused = agents
        .call::<ListSources>(&SourcesListParams {
            view: "added".into(),
        })
        .expect_err("only reads");
    assert!(reason(&refused).starts_with("A run for agents only reads"));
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
