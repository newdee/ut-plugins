//! The plugin as UnifyTerm runs it: started and spoken to by UnifyTerm's own client
//! (`unifyterm-plugin`), with pretend package managers (`examples/fake_manager.rs`) behind it.
//! Every package here is made up.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use unifyterm_plugin::client::Client;
use unifyterm_plugin::host::Host;
use unifyterm_plugin::types::{
    ActionDone, ActionRunParams, HostInfo, InitializeParams, ItemsListParams, Row, RowGetParams,
    StartedFor, Tone, ToolCallParams,
};
use unifyterm_plugin::wire::{CallTool, GetRow, ListRows, Notice, RunAction};

const WAIT: Duration = Duration::from_secs(20);
const SEP: char = '\u{241f}';
const ALL: [&str; 9] = [
    "winget", "scoop", "choco", "brew", "apt", "dnf", "npm", "cargo", "rustup",
];

fn plugin() -> String {
    env!("CARGO_BIN_EXE_unifyterm-updates").to_owned()
}

fn fake() -> String {
    Path::new(env!("CARGO_BIN_EXE_unifyterm-updates"))
        .parent()
        .expect("its folder")
        .join("examples")
        .join(format!("fake_manager{}", std::env::consts::EXE_SUFFIX))
        .to_string_lossy()
        .into_owned()
}

fn id(parts: &[&str]) -> String {
    parts.join(&SEP.to_string())
}

struct Fixture {
    folder: tempfile::TempDir,
}

impl Fixture {
    /// brew: demo 1.0 → 2.0 (a formula) and demo-app 3.0 → 3.1 (a cask); npm: @demo/cli
    /// 0.1.0 → 0.2.0, ending with 1 as npm does; rustup: up to date; scoop: fails.
    fn new() -> Self {
        let folder = tempfile::tempdir().expect("a folder");
        std::fs::create_dir_all(folder.path().join("m")).expect("the managers' folder");
        let fixture = Self { folder };
        fixture.write("brew", "out", &json!({
            "formulae": [{"name": "demo", "installed_versions": ["1.0"], "current_version": "2.0", "pinned": false}],
            "casks": [{"name": "demo-app", "installed_versions": ["3.0"], "current_version": "3.1"}]
        }).to_string());
        fixture.write(
            "npm",
            "out",
            r#"{"@demo/cli": {"current": "0.1.0", "wanted": "0.2.0", "latest": "0.2.0", "dependent": "global"}}"#,
        );
        fixture.write("npm", "code", "1");
        fixture.write(
            "rustup",
            "out",
            "stable-x86_64-unknown-linux-gnu - up to date : 1.100.1 (abc 2026-11-25)\nrustup - up to date : 1.29.3\n",
        );
        fixture.write(
            "scoop",
            "err",
            "scoop: the buckets could not be read\nmore\n",
        );
        fixture.write("scoop", "code", "1");
        fixture
    }

    fn managers(&self) -> PathBuf {
        self.folder.path().join("m")
    }

    fn write(&self, name: &str, ending: &str, text: &str) {
        std::fs::write(self.managers().join(format!("{name}.{ending}")), text).expect("written");
    }

    fn all_calls(&self) -> String {
        std::fs::read_to_string(self.managers().join("calls.txt")).unwrap_or_default()
    }

    fn calls(&self, start: &str) -> usize {
        std::fs::read_to_string(self.managers().join("calls.txt"))
            .unwrap_or_default()
            .lines()
            .filter(|line| line.starts_with(start))
            .count()
    }

    /// Every manager named: the fakes for scoop, brew, npm and rustup, the rest off.
    fn settings(&self) -> Value {
        let mut settings = json!({});
        for name in ALL {
            settings[name] = if ["scoop", "brew", "npm", "rustup"].contains(&name) {
                json!([fake(), self.managers().to_string_lossy(), name])
            } else {
                json!(false)
            };
        }
        settings
    }

    fn start(&self, started_for: StartedFor, version: &str) -> Client {
        self.start_with(started_for, version, &json!({}))
    }

    fn start_with(&self, started_for: StartedFor, version: &str, more: &Value) -> Client {
        let mut settings = self.settings();
        for (key, value) in more.as_object().expect("settings") {
            settings[key] = value.clone();
        }
        let params = InitializeParams {
            protocol: unifyterm_plugin::PROTOCOL,
            host: HostInfo {
                name: "UnifyTerm".into(),
                version: version.into(),
                os: std::env::consts::OS.into(),
                nerd_font: None,
                settings: serde_json::Map::new(),
            },
            data_dir: self.folder.path().join("data"),
            settings,
            proxy: None,
            locale: "en".into(),
            started_for,
        };
        let (client, left_out) =
            Client::start(&[plugin()], &params, Host::new("updates", None)).expect("started");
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

fn text(row: &Row, column: &str) -> String {
    match row.cells.get(column) {
        Some(Value::String(text)) => text.clone(),
        Some(tag) => tag
            .get("text")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned(),
        None => String::new(),
    }
}

fn row<'a>(rows: &'a [Row], id: &str) -> &'a Row {
    rows.iter()
        .find(|row| row.id == id)
        .unwrap_or_else(|| panic!("no row {id} in {rows:?}"))
}

/// Waits until every manager was checked.
fn checked(client: &mut Client) -> Vec<Row> {
    let until = Instant::now() + WAIT;
    loop {
        let (rows, _) = list(client, "packages", None);
        let done = rows.iter().any(|row| row.id == id(&["p", "brew", "demo"]))
            && text(row(&rows, &id(&["m", "scoop"])), "available").starts_with("failing")
            && text(row(&rows, &id(&["m", "rustup"])), "available") == "up to date";
        if done {
            return rows;
        }
        assert!(
            Instant::now() < until,
            "not checked in time: {rows:?}; {:?}",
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

fn tool(client: &mut Client, arguments: Value) -> (bool, String) {
    let done = client
        .call::<CallTool>(&ToolCallParams {
            name: "list".into(),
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

#[test]
#[allow(clippy::too_many_lines)]
fn a_window_lists_what_each_manager_finds_and_upgrades_in_a_tab() {
    let fixture = Fixture::new();
    let mut client = fixture.start(StartedFor::Window, "0.40.0");
    let clashes: Vec<String> = ut_testkit::taken_in(&client.manifest)
        .iter()
        .map(ToString::to_string)
        .collect();
    assert_eq!(clashes, Vec::<String>::new());
    let manifest = serde_json::to_value(&client.manifest).expect("JSON");
    assert_eq!(manifest["views"][0]["agents"], "read");

    let rows = checked(&mut client);
    let (brew, npm) = (id(&["m", "brew"]), id(&["m", "npm"]));
    let (demo, app, cli) = (
        id(&["p", "brew", "demo"]),
        id(&["p", "brew", "demo-app"]),
        id(&["p", "npm", "@demo/cli"]),
    );
    assert_eq!(
        ids(&rows),
        [
            id(&["m", "scoop"]),
            brew.clone(),
            demo.clone(),
            app.clone(),
            npm.clone(),
            cli.clone(),
            id(&["m", "rustup"])
        ]
    );
    assert_eq!(row(&rows, &demo).parent.as_deref(), Some(brew.as_str()));
    assert_eq!(text(row(&rows, &brew), "available"), "2 updates");
    assert_eq!(text(row(&rows, &demo), "kind"), "major");
    assert_eq!(text(row(&rows, &app), "kind"), "minor");
    assert_eq!(text(row(&rows, &app), "source"), "cask");
    assert_eq!(
        text(row(&rows, &id(&["m", "scoop"])), "available"),
        "failing: scoop: the buckets could not be read"
    );
    let (_, counts) = list(&mut client, "packages", None);
    assert_eq!(
        counts,
        BTreeMap::from([
            ("Outdated".into(), 3),
            ("All".into(), 3),
            ("Major".into(), 1),
            ("Held".into(), 0)
        ])
    );
    assert_eq!(
        fixture.calls("brew outdated --json=v2"),
        1,
        "checked once at the start: {}",
        fixture.all_calls()
    );

    // Details: the versions and the command `u` runs.
    let detail = client
        .call::<GetRow>(&RowGetParams {
            view: "packages".into(),
            id: app.clone(),
        })
        .expect("details");
    let fields: BTreeMap<String, String> = detail
        .fields
        .into_iter()
        .map(|field| (field.label, field.value))
        .collect();
    let managers_dir = fixture.managers().to_string_lossy().into_owned();
    assert_eq!(
        fields.get("u runs"),
        Some(&format!(
            "{} {managers_dir} brew upgrade --cask demo-app",
            fake()
        ))
    );
    assert_eq!(
        (fields["Installed"].as_str(), fields["Available"].as_str()),
        ("3.0", "3.1")
    );

    // u and U: the command in a tab (UnifyTerm asks first); on a manager's row u refuses.
    let done = act(&mut client, "packages", "upgrade", Some(&app)).expect("u");
    assert_eq!(
        done.tab.expect("a tab").command,
        [
            fake(),
            managers_dir.clone(),
            "brew".into(),
            "upgrade".into(),
            "--cask".into(),
            "demo-app".into()
        ]
    );
    let done = act(&mut client, "packages", "upgrade_all", Some(&npm)).expect("U");
    assert_eq!(
        done.tab.expect("a tab").command,
        [
            fake(),
            managers_dir.clone(),
            "npm".into(),
            "install".into(),
            "-g".into(),
            "@demo/cli@latest".into()
        ]
    );
    let refused = act(&mut client, "packages", "upgrade", Some(&brew)).expect_err("not a package");
    assert!(
        format!("{refused:#}").contains("On a package"),
        "{refused:#}"
    );
    let refused = act(&mut client, "managers", "upgrade_all", Some("rustup")).expect_err("nothing");
    assert!(
        format!("{refused:#}").contains("Nothing of this manager"),
        "{refused:#}"
    );

    // i: held here, kept in the plugin's folder; the line at the top counts it out.
    client.notices(Duration::from_millis(100));
    let done = act(&mut client, "packages", "hold", Some(&demo)).expect("i");
    assert!(done.note.unwrap_or_default().starts_with("Held here"));
    let (rows, counts) = list(&mut client, "packages", None);
    assert!(!ids(&rows).contains(&demo), "{rows:?}");
    assert_eq!((counts["Outdated"], counts["Held"]), (2, 1));
    let (held, _) = list(&mut client, "packages", Some("Held"));
    assert_eq!(ids(&held), [brew.clone(), demo.clone()]);
    let said = client.notices(Duration::from_millis(300));
    assert!(
        said.iter().any(|notice| matches!(notice, Notice::Status(status)
            if status.text == "2 updates (brew 1, npm 1) · scoop failed" && status.tone == Tone::Wrong)),
        "{said:?}"
    );
    let file = std::fs::read_to_string(fixture.folder.path().join("data").join("checks.json"))
        .expect("kept");
    assert!(file.contains(&format!("brew{SEP}demo")), "{file}");

    // Holding hides only: U still upgrades a held package with the rest; i again releases it.
    act(&mut client, "packages", "hold", Some(&cli)).expect("i");
    let done = act(&mut client, "packages", "upgrade_all", Some(&npm)).expect("U");
    assert_eq!(
        done.tab.expect("a tab").command.last().map(String::as_str),
        Some("@demo/cli@latest")
    );
    let done = act(&mut client, "packages", "hold", Some(&cli)).expect("i again");
    assert_eq!(done.note.as_deref(), Some("Released"));

    // The managers: off, failing, fine.
    let (managers, _) = list(&mut client, "managers", None);
    let states: Vec<(String, String)> = managers
        .iter()
        .map(|row| (row.id.clone(), text(row, "state")))
        .collect();
    assert_eq!(
        states,
        ALL.iter()
            .map(|name| {
                let state = match *name {
                    "scoop" => "failing",
                    "brew" | "npm" | "rustup" => "fine",
                    _ => "off",
                };
                ((*name).to_owned(), state.to_owned())
            })
            .collect::<Vec<_>>()
    );
    let scoop = client
        .call::<GetRow>(&RowGetParams {
            view: "managers".into(),
            id: "scoop".into(),
        })
        .expect("details");
    assert!(
        scoop.fields.iter().any(|field| field.label == "Failure"
            && field.value == "scoop: the buckets could not be read"),
        "{scoop:?}"
    );

    // R: every manager again.
    fixture.write(
        "rustup",
        "out",
        "rustup - Update available : 1.29.3 -> 1.30.0\n",
    );
    act(&mut client, "packages", "refresh", None).expect("R");
    let until = Instant::now() + WAIT;
    while !list(&mut client, "packages", None)
        .0
        .iter()
        .any(|row| row.id == id(&["p", "rustup", "rustup"]))
    {
        assert!(Instant::now() < until, "not checked again");
        std::thread::sleep(Duration::from_millis(100));
    }
    assert_eq!(
        fixture.calls("brew outdated --json=v2"),
        2,
        "{}",
        fixture.all_calls()
    );
    client.shutdown();

    // Opened again: the last check is shown at once, and not made again while fresh.
    let mut client = fixture.start(StartedFor::Window, "0.40.0");
    let (rows, _) = list(&mut client, "packages", None);
    assert!(
        ids(&rows).contains(&id(&["p", "rustup", "rustup"])),
        "{rows:?}"
    );
    assert!(!ids(&rows).contains(&demo), "still held");
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(
        fixture.calls("brew outdated --json=v2"),
        2,
        "not checked again while fresh"
    );
    client.shutdown();
}

#[test]
fn agents_read_the_last_check_and_upgrade_nothing() {
    let fixture = Fixture::new();
    let mut agents = fixture.start(StartedFor::Tools, "0.40.0");
    let (failed, said) = tool(&mut agents, json!({}));
    assert!(failed && said.contains("Not checked yet"), "{said}");
    agents.shutdown();

    let mut window = fixture.start(StartedFor::Window, "0.40.0");
    checked(&mut window);
    window.shutdown();
    let calls = fixture.calls("");

    let mut agents = fixture.start(StartedFor::Tools, "0.40.0");
    let (failed, said) = tool(&mut agents, json!({}));
    assert!(!failed, "{said}");
    assert!(said.contains("brew (checked <1m ago): 2 listed"), "{said}");
    assert!(said.contains("  demo 1.0 -> 2.0 (major)"), "{said}");
    assert!(
        said.contains("  @demo/cli 0.1.0 -> 0.2.0 (minor)"),
        "{said}"
    );
    assert!(
        said.contains("scoop: failed (<1m ago): scoop: the buckets could not be read"),
        "{said}"
    );
    assert!(
        said.contains("rustup (checked <1m ago): 0 listed"),
        "{said}"
    );
    let (_, major) = tool(&mut agents, json!({"filter": "major"}));
    assert!(
        major.contains("demo 1.0") && !major.contains("demo-app"),
        "{major}"
    );
    let (_, npm) = tool(&mut agents, json!({"manager": "npm"}));
    assert!(
        npm.starts_with("npm (checked") && !npm.contains("brew"),
        "{npm}"
    );
    let (_, one) = tool(&mut agents, json!({"limit": 1}));
    assert!(one.contains("2 more not shown"), "{one}");
    let (failed, bad) = tool(&mut agents, json!({"filter": "newest"}));
    assert!(failed && bad.contains("no filter"), "{bad}");
    let refused = act(
        &mut agents,
        "packages",
        "upgrade",
        Some(&id(&["p", "brew", "demo"])),
    )
    .expect_err("agents");
    assert!(
        format!("{refused:#}").contains("Agents only read"),
        "{refused:#}"
    );
    agents.shutdown();
    assert_eq!(fixture.calls(""), calls, "agents ask no manager");
}

/// The real managers on this machine, as found on PATH: each found is checked within its limit
/// and read (none failing). Prints how many packages each named; asserts no package's name.
#[test]
#[ignore = "asks the real package managers on this machine"]
fn real_managers_on_this_machine() {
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
        settings: json!({}),
        proxy: None,
        locale: "en".into(),
        started_for: StartedFor::Window,
    };
    let (mut client, _) =
        Client::start(&[plugin()], &params, Host::new("updates", None)).expect("started");
    let until = Instant::now() + Duration::from_secs(150);
    let managers = loop {
        let (managers, _) = list(&mut client, "managers", None);
        if managers.iter().all(|row| text(row, "state") != "checking") {
            break managers;
        }
        assert!(Instant::now() < until, "not checked in time: {managers:?}");
        std::thread::sleep(Duration::from_millis(500));
    };
    for row in &managers {
        let state = text(row, "state");
        let detail = client
            .call::<GetRow>(&RowGetParams {
                view: "managers".into(),
                id: row.id.clone(),
            })
            .expect("details");
        let failure = detail.fields.iter().find(|field| field.label == "Failure");
        println!(
            "{}: {state}, {} outdated, took {}{}",
            row.id,
            row.cells
                .get("outdated")
                .map_or_else(String::new, ToString::to_string),
            text(row, "took"),
            failure.map_or_else(String::new, |field| format!(" — {}", field.value))
        );
        assert_ne!(state, "failing", "{}: {failure:?}", row.id);
    }
    client.shutdown();
}

/// Checks kept from `hours_ago`: every manager named, brew with one package.
fn keep_checks(fixture: &Fixture, hours_ago: i64) {
    let now = i64::try_from(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("after 1970")
            .as_millis(),
    )
    .expect("fits");
    let at = now - hours_ago * 3_600_000;
    let none = json!({"at": at, "took_ms": 10, "outcome": {"found": []}});
    let kept = json!({"checks": {
        "brew": {"at": at, "took_ms": 10, "outcome": {"found": [
            {"manager": "brew", "id": "kept-demo", "name": "kept-demo", "installed": "1", "available": "2"}
        ]}},
        "scoop": none, "npm": none, "rustup": none
    }, "held": []});
    let data = fixture.folder.path().join("data");
    std::fs::create_dir_all(&data).expect("a folder");
    std::fs::write(data.join("checks.json"), kept.to_string()).expect("kept");
}

#[test]
fn the_last_check_is_made_again_once_older_than_check_hours() {
    // Two hours old, check_hours 1: checked when the window opens.
    let fixture = Fixture::new();
    keep_checks(&fixture, 2);
    let mut client = fixture.start_with(StartedFor::Window, "0.40.0", &json!({"check_hours": 1}));
    checked(&mut client);
    assert_eq!(
        fixture.calls("brew outdated --json=v2"),
        1,
        "{}",
        fixture.all_calls()
    );
    client.shutdown();

    // Two hours old, check_hours 6 (the default): shown as kept, not checked.
    let fixture = Fixture::new();
    keep_checks(&fixture, 2);
    let mut client = fixture.start(StartedFor::Window, "0.40.0");
    let said = client.notices(Duration::from_millis(300));
    assert!(
        said.iter().any(
            |notice| matches!(notice, Notice::Status(status) if status.text == "1 update (brew 1)")
        ),
        "the kept check's line: {said:?}"
    );
    let (rows, _) = list(&mut client, "packages", None);
    assert!(
        ids(&rows).contains(&id(&["p", "brew", "kept-demo"])),
        "{rows:?}"
    );
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(fixture.calls(""), 0, "not checked: {}", fixture.all_calls());

    // A kept file that cannot be read: as if never checked.
    client.shutdown();
    let data = fixture.folder.path().join("data").join("checks.json");
    std::fs::write(&data, "{not json").expect("broken");
    let mut client = fixture.start(StartedFor::Window, "0.40.0");
    checked(&mut client);
    client.shutdown();
}

/// The manager is checked again a minute after `u` opens its tab (and again at 5 minutes).
#[test]
#[ignore = "waits a minute for the recheck"]
fn an_upgrade_s_manager_is_checked_again_a_minute_later() {
    let fixture = Fixture::new();
    let mut client = fixture.start(StartedFor::Window, "0.40.0");
    checked(&mut client);
    let before = fixture.calls("npm outdated");
    act(
        &mut client,
        "packages",
        "upgrade",
        Some(&id(&["p", "npm", "@demo/cli"])),
    )
    .expect("u");
    std::thread::sleep(Duration::from_secs(55));
    assert_eq!(
        fixture.calls("npm outdated"),
        before,
        "not before the minute"
    );
    let until = Instant::now() + Duration::from_secs(20);
    while fixture.calls("npm outdated") == before {
        assert!(
            Instant::now() < until,
            "not checked again: {}",
            fixture.all_calls()
        );
        std::thread::sleep(Duration::from_millis(200));
    }
    assert_eq!(
        fixture.calls("brew outdated"),
        1,
        "only npm: {}",
        fixture.all_calls()
    );
    client.shutdown();
}

/// Started for the web page beside the window: it says so; it lists what the window
/// checked without asking any manager; a package held on either side is held on both (one
/// file); refresh checks every manager now and keeps the holds; nothing is told.
#[test]
fn a_run_for_the_web_page_shares_the_checks_and_holds_and_checks_on_refresh() {
    use ut_testkit::web::{WebRun, methods};
    let fixture = Fixture::new();
    let mut window = fixture.start(StartedFor::Window, "0.40.0");
    checked(&mut window);
    let calls = fixture.calls("");
    let mut web = WebRun::start(
        Path::new(&plugin()),
        &fixture.folder.path().join("data"),
        &fixture.settings(),
    );
    assert_eq!(web.manifest["startedFor"], "web");
    let (demo, app) = (id(&["p", "brew", "demo"]), id(&["p", "brew", "demo-app"]));
    let rows = |web: &mut WebRun, filter: &str| -> Vec<Value> {
        web.call("rows/list", &json!({"view": "packages", "filter": filter}))
            .expect("rows")["rows"]
            .as_array()
            .expect("rows")
            .clone()
    };
    let held = |web: &mut WebRun| -> Vec<String> {
        rows(web, "Held")
            .iter()
            .filter(|row| row["parent"].is_string())
            .map(|row| row["id"].as_str().expect("an id").to_owned())
            .collect()
    };
    assert!(
        rows(&mut web, "All")
            .iter()
            .any(|row| row["id"] == demo.as_str()),
        "the window's check"
    );
    assert_eq!(fixture.calls(""), calls, "listing asks no manager");

    web.call(
        "action/run",
        &json!({"action": "hold", "view": "packages", "item": demo}),
    )
    .expect("held");
    act(&mut window, "packages", "hold", Some(&app)).expect("held");
    let (in_window, _) = list(&mut window, "packages", Some("Held"));
    let in_window: Vec<String> = ids(&in_window)
        .into_iter()
        .filter(|one| one.starts_with('p'))
        .collect();
    assert_eq!(
        in_window,
        [demo.clone(), app.clone()],
        "the web page's hold too"
    );
    assert_eq!(
        held(&mut web),
        [demo.clone(), app.clone()],
        "the window's hold too"
    );

    fixture.write("brew", "out", &json!({
        "formulae": [{"name": "demo", "installed_versions": ["1.0"], "current_version": "2.5", "pinned": false}],
        "casks": [{"name": "demo-app", "installed_versions": ["3.0"], "current_version": "3.1"}]
    }).to_string());
    web.call(
        "action/run",
        &json!({"action": "refresh", "view": "packages"}),
    )
    .expect("checked");
    assert!(fixture.calls("") > calls, "refresh asks the managers");
    let all = rows(&mut web, "Held");
    let demo_row = all
        .iter()
        .find(|row| row["id"] == demo.as_str())
        .expect("demo");
    assert_eq!(demo_row["cells"]["available"], "2.5", "checked now");
    assert_eq!(held(&mut web), [demo, app], "the holds kept");
    assert_eq!(
        methods(&web.notices(Duration::from_secs(1))),
        Vec::<String>::new()
    );
    window.shutdown();
}
