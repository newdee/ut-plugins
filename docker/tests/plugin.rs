//! The plugin as UnifyTerm 0.15 runs it: started and spoken to by UnifyTerm's own client
//! (`unifyterm-plugin` v0.15.0), with a pretend docker (`examples/fake_docker.rs`) behind it.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use unifyterm_plugin::client::Client;
use unifyterm_plugin::host::Host;
use unifyterm_plugin::manifest::{ColumnKind, ViewKind};
use unifyterm_plugin::types::{
    ActionDone, ActionRunParams, HostInfo, InitializeParams, ItemsListParams, Level,
    LogCloseParams, LogLine, LogOpenParams, Row, RowGetParams, RowTone, StartedFor, Tone,
    ToolCallParams,
};
use unifyterm_plugin::wire::{CallTool, CloseLog, GetRow, ListRows, Notice, OpenLog, RunAction};

const WAIT: Duration = Duration::from_secs(15);

fn plugin() -> String {
    env!("CARGO_BIN_EXE_unifyterm-docker").to_owned()
}

fn fake_docker() -> PathBuf {
    Path::new(env!("CARGO_BIN_EXE_unifyterm-docker"))
        .parent()
        .expect("its folder")
        .join("examples")
        .join(format!("fake_docker{}", std::env::consts::EXE_SUFFIX))
}

const API: &str = "a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1";
const DB: &str = "d2d2d2d2d2d2d2d2d2d2d2d2d2d2d2d2d2d2d2d2d2d2d2d2d2d2d2d2d2d2d2d2";
const WORKER: &str = "e3e3e3e3e3e3e3e3e3e3e3e3e3e3e3e3e3e3e3e3e3e3e3e3e3e3e3e3e3e3e3e3";
const GRAFANA: &str = "f4f4f4f4f4f4f4f4f4f4f4f4f4f4f4f4f4f4f4f4f4f4f4f4f4f4f4f4f4f4f4f4";

fn container(
    id: &str,
    name: &str,
    image: &str,
    state: &str,
    health: Option<&str>,
    project: Option<&str>,
) -> Value {
    let mut labels = json!({});
    if let Some(project) = project {
        labels["com.docker.compose.project"] = json!(project);
    }
    let mut row = json!({
        "Id": id, "Name": format!("/{name}"), "Created": "2026-11-30T00:00:00Z", "Path": "run", "Args": ["--serve"],
        "State": {"Status": state, "ExitCode": i32::from(state == "exited"),
                  "StartedAt": "2026-12-01T06:00:00Z"},
        "Config": {"Image": image, "Env": ["PATH=/bin", "JWT_SECRET=hunter2-very-secret"], "Labels": labels},
        "HostConfig": {"RestartPolicy": {"Name": "unless-stopped"}},
        "Mounts": [], "NetworkSettings": {"Ports": {"8080/tcp": [{"HostIp": "0.0.0.0", "HostPort": "8080"}]}, "Networks": {}}
    });
    if let Some(health) = health {
        row["State"]["Health"] = json!({"Status": health});
    }
    row
}

fn world() -> Value {
    json!({
        "version": "29.9.2", "cores": 4,
        "containers": [
            container(GRAFANA, "grafana", "grafana/grafana", "running", None, None),
            container(WORKER, "shop-worker-1", "shop/worker:2.4", "exited", None, Some("shop")),
            container(DB, "shop-db-1", "postgres:16", "running", Some("unhealthy"), Some("shop")),
            container(API, "shop-api-1", "shop/api:2.4", "running", Some("healthy"), Some("shop"))
        ],
        "stats": {
            "a1a1a1a1a1a1": {"cpu": "152.00%", "mem": "412MiB / 7.6GiB"},
            "d2d2d2d2d2d2": {"cpu": "4.00%", "mem": "1.5GiB / 7.6GiB"},
            "f4f4f4f4f4f4": {"cpu": "0.50%", "mem": "96MiB / 7.6GiB"}
        },
        "logs": {
            API: [
                {"t": "2026-12-01T06:41:02.000000001Z", "text": "INFO listening on :8080", "err": false},
                {"t": "2026-12-01T06:41:30.000000001Z", "text": "ERROR connect ECONNREFUSED", "err": true},
                {"t": "2026-12-01T06:41:31.000000001Z", "text": "WARN retrying database", "err": false}
            ]
        },
        "refuse": []
    })
}

struct Fixture {
    folder: tempfile::TempDir,
}

impl Fixture {
    fn new(world: &Value) -> Self {
        let folder = tempfile::tempdir().expect("a folder");
        std::fs::create_dir_all(folder.path().join("docker")).expect("its folder");
        let fixture = Self { folder };
        fixture.set_world(world);
        fixture
    }

    fn dir(&self) -> PathBuf {
        self.folder.path().join("docker")
    }

    fn start_with(&self, started_for: StartedFor) -> Client {
        let params = InitializeParams {
            protocol: unifyterm_plugin::PROTOCOL,
            host: HostInfo {
                name: "UnifyTerm".into(),
                version: "0.15.0".into(),
                os: std::env::consts::OS.into(),
            },
            data_dir: self.folder.path().join("data"),
            settings: json!({"docker": [fake_docker().to_string_lossy(), "--fake-dir", self.dir().to_string_lossy()]}),
            proxy: None,
            locale: "en".into(),
            started_for,
        };
        let (client, left_out) =
            Client::start(&[plugin()], &params, Host::new("docker", None)).expect("started");
        assert!(
            left_out.is_empty(),
            "UnifyTerm leaves nothing out: {left_out:?}"
        );
        client
    }

    fn start(&self) -> Client {
        self.start_with(StartedFor::Window)
    }

    fn set_world(&self, world: &Value) {
        let beside = self.dir().join("world.json.test");
        std::fs::write(&beside, world.to_string()).expect("written");
        for _ in 0..50 {
            if std::fs::rename(&beside, self.dir().join("world.json")).is_ok() {
                return;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        panic!("the world could not be put in place");
    }

    fn world(&self) -> Value {
        for _ in 0..50 {
            if let Ok(world) = std::fs::read_to_string(self.dir().join("world.json"))
                .map_err(drop)
                .and_then(|text| serde_json::from_str(&text).map_err(drop))
            {
                return world;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        panic!("the world could not be read");
    }

    fn calls_with(&self, word: &str) -> Vec<Value> {
        std::fs::read_to_string(self.dir().join("calls.jsonl"))
            .unwrap_or_default()
            .lines()
            .map(|line| serde_json::from_str::<Value>(line).expect("a call"))
            .filter(|call| {
                call["args"]
                    .as_array()
                    .is_some_and(|args| args.iter().any(|arg| arg == word))
            })
            .collect()
    }
}

fn notices_until(client: &mut Client, done: impl Fn(&[Notice]) -> bool) -> Vec<Notice> {
    let until = Instant::now() + WAIT;
    let mut all = Vec::new();
    while !done(&all) {
        assert!(
            Instant::now() < until,
            "not said in time; said: {all:?}; stderr: {:?}",
            client.said()
        );
        all.extend(client.notices(Duration::from_millis(100)));
    }
    all
}

fn statuses(notices: &[Notice], tone: Tone) -> Vec<String> {
    notices
        .iter()
        .filter_map(|notice| match notice {
            Notice::Status(status) if status.tone == tone => Some(status.text.clone()),
            _ => None,
        })
        .collect()
}

fn rows(
    client: &mut Client,
    filter: Option<&str>,
    query: Option<&str>,
) -> anyhow::Result<Vec<Row>> {
    client
        .call::<ListRows>(&ItemsListParams {
            view: "containers".into(),
            filter: filter.map(str::to_owned),
            query: query.map(str::to_owned),
            cursor: None,
        })
        .map(|list| list.rows)
}

fn names(rows: &[Row]) -> Vec<&str> {
    rows.iter()
        .map(|row| row.cells["name"].as_str().unwrap_or_default())
        .collect()
}

/// The rows once `docker stats` has given every running container's usage.
fn rows_with_usage(client: &mut Client) -> Vec<Row> {
    let until = Instant::now() + WAIT;
    loop {
        let rows = rows(client, Some("All"), None).expect("listed");
        let running = rows.iter().filter(|row| {
            row.tone.is_none()
                || row.tone == Some(RowTone::Color(unifyterm_plugin::types::Color::Red))
        });
        if running.clone().count() > 0 && running.clone().all(|row| row.cells.contains_key("cpu")) {
            return rows;
        }
        assert!(Instant::now() < until, "no usage in time: {rows:?}");
        client.notices(Duration::from_millis(100));
    }
}

fn act(
    client: &mut Client,
    action: &str,
    item: &str,
    items: Option<&[&str]>,
) -> anyhow::Result<ActionDone> {
    client.call_waiting::<RunAction>(
        &ActionRunParams {
            action: action.into(),
            view: "containers".into(),
            item: Some(item.into()),
            items: items.map(|items| items.iter().map(|&id| id.to_owned()).collect()),
            ..ActionRunParams::default()
        },
        Duration::from_mins(1),
    )
}

fn log_lines(notices: &[Notice], stream: &str) -> Vec<LogLine> {
    notices
        .iter()
        .filter_map(|notice| match notice {
            Notice::LogLines(lines) if lines.stream == stream => Some(lines.lines.clone()),
            _ => None,
        })
        .flatten()
        .collect()
}

fn open_log(
    client: &mut Client,
    item: Option<&str>,
    filter: Option<&str>,
    since: Option<i64>,
) -> String {
    client
        .call::<OpenLog>(&LogOpenParams {
            view: "logs".into(),
            item: item.map(str::to_owned),
            filter: filter.map(str::to_owned),
            since,
        })
        .expect("opened")
        .stream
}

#[test]
fn the_containers_are_a_table_with_their_usage_state_and_projects() {
    let fixture = Fixture::new(&world());
    let mut client = fixture.start();
    let manifest = client.manifest.clone();
    assert_eq!(manifest.views[0].kind, ViewKind::Table);
    assert_eq!(manifest.views[1].kind, ViewKind::Log);
    let kinds: Vec<ColumnKind> = manifest.views[0]
        .columns
        .iter()
        .map(|column| column.kind)
        .collect();
    assert_eq!(
        kinds,
        [
            ColumnKind::Text,
            ColumnKind::Text,
            ColumnKind::Tag,
            ColumnKind::Share,
            ColumnKind::Bytes,
            ColumnKind::Text,
            ColumnKind::Time
        ]
    );
    assert_eq!(manifest.views[0].refresh, Some(5));
    for action in manifest.actions.iter().filter(|action| action.many) {
        assert!(
            action.confirm.is_some(),
            "{} acts on many and asks first",
            action.id
        );
    }
    assert!(
        manifest.tools.iter().all(|tool| tool.read_only),
        "UnifyTerm gives agents every tool"
    );
    let notices = notices_until(&mut client, |n| !statuses(n, Tone::Fine).is_empty());
    assert_eq!(
        statuses(&notices, Tone::Fine)[0],
        "Docker 29.9.2 · 4 containers · 3 running"
    );

    let all = rows_with_usage(&mut client);
    assert_eq!(
        names(&all),
        ["grafana", "shop-api-1", "shop-db-1", "shop-worker-1"],
        "running first, by name"
    );
    let api = &all[1];
    assert!(
        (api.cells["cpu"].as_f64().expect("a share") - 0.38).abs() < 1e-9,
        "152% of one core, of 4 cores"
    );
    assert_eq!(api.cells["memory"], 412 * 1024 * 1024);
    assert_eq!(
        api.cells["state"],
        json!({"text": "running", "color": "green"})
    );
    assert_eq!(api.cells["ports"], "0.0.0.0:8080→8080/tcp");
    assert_eq!(
        all[2].tone,
        Some(RowTone::Color(unifyterm_plugin::types::Color::Red)),
        "unhealthy"
    );
    assert_eq!(all[3].tone, Some(RowTone::Faint));
    assert_eq!(all[3].cells["state"], "exited (1)");
    assert!(
        !all[3].cells.contains_key("cpu"),
        "no usage for a stopped one"
    );
    let running = rows(&mut client, None, None).expect("listed");
    assert_eq!(
        names(&running),
        ["grafana", "shop-api-1", "shop-db-1"],
        "running first shown"
    );
    assert_eq!(
        names(&rows(&mut client, Some("Stopped"), None).expect("listed")),
        ["shop-worker-1"]
    );
    assert_eq!(
        names(&rows(&mut client, Some("All"), Some("GRAF")).expect("listed")),
        ["grafana"]
    );
    client.shutdown();

    // The Compose projects seen are filters the next time.
    let client = fixture.start();
    assert_eq!(
        client.manifest.views[0].filters,
        ["Running", "All", "Stopped", "shop"]
    );
    client.shutdown();
}

#[test]
fn the_details_name_the_variables_but_never_their_values() {
    let fixture = Fixture::new(&world());
    let mut client = fixture.start();
    rows_with_usage(&mut client);
    let details = client
        .call::<GetRow>(&RowGetParams {
            view: "containers".into(),
            id: API.into(),
        })
        .expect("details");
    assert_eq!(details.title, "shop-api-1");
    let field = |label: &str| {
        details
            .fields
            .iter()
            .find(|f| f.label == label)
            .map(|f| f.value.clone())
    };
    assert_eq!(field("ID").as_deref(), Some("a1a1a1a1a1a1"));
    assert_eq!(field("Command").as_deref(), Some("run --serve"));
    assert_eq!(field("CPU (of one core)").as_deref(), Some("152.0%"));
    assert!(
        details.text.contains("PATH, JWT_SECRET"),
        "{}",
        details.text
    );
    let everything = serde_json::to_string(&details).expect("json");
    assert!(
        !everything.contains("hunter2"),
        "a value shown: {everything}"
    );
    assert!(
        client
            .call::<GetRow>(&RowGetParams {
                view: "containers".into(),
                id: "nope".into()
            })
            .is_err()
    );
    client.shutdown();
}

#[test]
fn the_marked_containers_are_restarted_stopped_and_started_each() {
    let mut world = world();
    world["refuse"] = json!([DB]);
    let fixture = Fixture::new(&world);
    let mut client = fixture.start();
    rows_with_usage(&mut client);
    let done = act(&mut client, "restart", API, Some(&[API, GRAFANA])).expect("restarted");
    assert_eq!(done.note.as_deref(), Some("Done (2)"));
    let restarted: Vec<String> = fixture
        .calls_with("restart")
        .iter()
        .map(|c| c["args"][1].as_str().expect("id").to_owned())
        .collect();
    assert_eq!(restarted.len(), 2);
    assert!(restarted.contains(&API.to_owned()) && restarted.contains(&GRAFANA.to_owned()));
    act(&mut client, "start", WORKER, None).expect("started");
    assert_eq!(
        fixture.world()["containers"][1]["State"]["Status"],
        "running"
    );
    let refused = act(&mut client, "stop", API, Some(&[API, DB])).expect_err("one refused");
    let said = format!("{refused:#}");
    assert!(
        said.contains("1 did not") && said.contains("shop-db-1") && said.contains("refused"),
        "{said}"
    );
    assert_eq!(
        fixture.world()["containers"][3]["State"]["Status"],
        "exited",
        "the other stopped"
    );
    assert!(act(&mut client, "restart", "nope", None).is_err());
    client.shutdown();
}

#[test]
fn a_shell_opens_in_a_tab_for_a_running_container_only() {
    let fixture = Fixture::new(&world());
    let mut client = fixture.start();
    rows_with_usage(&mut client);
    let done = act(&mut client, "exec", API, None).expect("a tab");
    let tab = done.tab.expect("a tab asked for");
    assert_eq!(tab.title, "shop-api-1");
    assert_eq!(tab.command[0], fake_docker().to_string_lossy());
    let at = tab
        .command
        .iter()
        .position(|word| word == "exec")
        .expect("exec");
    assert_eq!(&tab.command[at..at + 3], ["exec", "-it", API]);
    let refused = act(&mut client, "exec", WORKER, None).expect_err("stopped");
    assert!(format!("{refused:#}").contains("not running"));
    let logs = act(&mut client, "logs", API, None).expect("open");
    let open = logs.open.expect("goes to the log");
    assert_eq!((open.view.as_str(), open.item.as_str()), ("logs", API));
    client.shutdown();
}

#[test]
fn a_log_comes_with_its_levels_its_streams_from_where_it_was_and_ends() {
    let fixture = Fixture::new(&world());
    let mut client = fixture.start();
    rows_with_usage(&mut client);
    let stream = open_log(&mut client, Some(API), None, None);
    let notices = notices_until(&mut client, |n| log_lines(n, &stream).len() >= 3);
    let lines = log_lines(&notices, &stream);
    let texts: Vec<&str> = lines.iter().map(|line| line.text.as_str()).collect();
    assert_eq!(
        texts,
        [
            "INFO listening on :8080",
            "ERROR connect ECONNREFUSED",
            "WARN retrying database"
        ]
    );
    let levels: Vec<Option<Level>> = lines.iter().map(|line| line.level).collect();
    assert_eq!(
        levels,
        [Some(Level::Info), Some(Level::Error), Some(Level::Warn)]
    );
    assert_eq!(lines[0].time, 1_796_107_262_000);
    assert_eq!(lines[0].source.as_deref(), Some("shop-api-1"));
    // A line that comes later is told.
    let mut world = fixture.world();
    world["logs"][API]
        .as_array_mut()
        .expect("rows")
        .push(json!({"t": "2026-12-01T06:42:00Z", "text": "INFO later", "err": false}));
    fixture.set_world(&world);
    notices_until(&mut client, |n| {
        log_lines(n, &stream)
            .iter()
            .any(|line| line.text == "INFO later")
    });
    client
        .call::<CloseLog>(&LogCloseParams {
            stream: stream.clone(),
        })
        .expect("closed");

    // Opened again from the last line seen: nothing twice.
    let again = open_log(&mut client, Some(API), None, Some(lines[1].time));
    let notices = notices_until(&mut client, |n| log_lines(n, &again).len() >= 2);
    let texts: Vec<String> = log_lines(&notices, &again)
        .iter()
        .map(|line| line.text.clone())
        .collect();
    assert_eq!(texts, ["WARN retrying database", "INFO later"]);
    client
        .call::<CloseLog>(&LogCloseParams {
            stream: again.clone(),
        })
        .expect("closed");

    // Closed, a log is followed no more: a line that comes after is told to nobody.
    let mut world = fixture.world();
    world["logs"][API]
        .as_array_mut()
        .expect("rows")
        .push(json!({"t": "2026-12-01T06:43:00Z", "text": "INFO after close", "err": false}));
    fixture.set_world(&world);
    std::thread::sleep(Duration::from_millis(1000));
    let after = client.notices(Duration::from_millis(300));
    assert!(
        log_lines(&after, &stream).is_empty() && log_lines(&after, &again).is_empty(),
        "nothing told after the close: {after:?}"
    );

    // Only the errors' stream.
    let errors = open_log(&mut client, Some(API), Some("Errors"), None);
    let notices = notices_until(&mut client, |n| !log_lines(n, &errors).is_empty());
    std::thread::sleep(Duration::from_millis(400));
    let mut lines = log_lines(&notices, &errors);
    lines.extend(log_lines(
        &client.notices(Duration::from_millis(100)),
        &errors,
    ));
    assert_eq!(
        lines.iter().map(|l| l.text.as_str()).collect::<Vec<_>>(),
        ["ERROR connect ECONNREFUSED"]
    );

    // The container stops: its log ends, and says so.
    let mut world = fixture.world();
    world["containers"][3]["State"]["Status"] = json!("exited");
    fixture.set_world(&world);
    let notices = notices_until(&mut client, |n| {
        n.iter()
            .any(|n| matches!(n, Notice::LogEnded(ended) if ended.stream == errors))
    });
    assert!(
        notices.iter().any(
            |n| matches!(n, Notice::LogEnded(ended) if ended.why.starts_with("The log ended"))
        )
    );
    client.shutdown();
}

#[test]
fn opened_with_no_container_the_log_is_the_newest_running_one() {
    let mut world = world();
    world["containers"][3]["State"]["StartedAt"] = json!("2026-12-01T07:00:00Z");
    let fixture = Fixture::new(&world);
    let mut client = fixture.start();
    rows_with_usage(&mut client);
    let opened = client
        .call::<OpenLog>(&LogOpenParams {
            view: "logs".into(),
            item: None,
            filter: None,
            since: None,
        })
        .expect("opened");
    assert_eq!(opened.title, "shop-api-1");
    client
        .call::<CloseLog>(&LogCloseParams {
            stream: opened.stream,
        })
        .expect("closed");
    client.shutdown();
}

#[test]
fn without_the_daemon_it_says_so_and_comes_back() {
    let fixture = Fixture::new(&world());
    std::fs::write(fixture.dir().join("down"), "").expect("down");
    let mut client = fixture.start();
    let notices = notices_until(&mut client, |n| !statuses(n, Tone::Wrong).is_empty());
    let said = &statuses(&notices, Tone::Wrong)[0];
    assert!(
        said.starts_with("Cannot reach Docker") && said.contains("daemon running"),
        "{said}"
    );
    let error = rows(&mut client, None, None).expect_err("nothing to show");
    assert!(format!("{error:#}").contains("Cannot reach Docker"));
    std::fs::remove_file(fixture.dir().join("down")).expect("up");
    notices_until(&mut client, |n| !statuses(n, Tone::Fine).is_empty());
    assert_eq!(rows(&mut client, None, None).expect("listed").len(), 3);
    client.shutdown();
}

#[test]
fn agents_read_the_containers_and_their_lines_set_apart() {
    let mut world = world();
    world["logs"][API].as_array_mut().expect("rows").push(
        json!({"t": "2026-12-01T06:43:00Z", "text": "ok\nb1b1b1b1b1b1  evil  img  [running]", "err": false}),
    );
    let fixture = Fixture::new(&world);
    let mut client = fixture.start_with(StartedFor::Tools);
    std::thread::sleep(Duration::from_millis(500));
    assert!(
        fixture.calls_with("stats").is_empty(),
        "a run for tools follows nothing"
    );
    let tool = |client: &mut Client, name: &str, arguments: Value| {
        let done = client
            .call::<CallTool>(&ToolCallParams {
                name: name.into(),
                arguments,
            })
            .expect("answered");
        (
            done.content
                .iter()
                .map(|piece| piece.text.as_str())
                .collect::<String>(),
            done.is_error,
        )
    };
    let (list, failed) = tool(&mut client, "containers", json!({}));
    assert!(!failed, "{list}");
    assert_eq!(list.lines().count(), 3, "{list}");
    assert!(
        list.contains("a1a1a1a1a1a1  shop-api-1  shop/api:2.4  [running, healthy]"),
        "{list}"
    );
    let (all, _) = tool(&mut client, "containers", json!({"all": true}));
    assert!(all.contains("[exited (1)]"), "{all}");
    let (logs, failed) = tool(
        &mut client,
        "logs",
        json!({"container": "shop-api-1", "lines": 10}),
    );
    assert!(!failed, "{logs}");
    assert!(
        logs.lines().skip(1).all(|line| line.starts_with("| ")),
        "every line set apart: {logs}"
    );
    let (none, failed) = tool(&mut client, "logs", json!({"container": "nope"}));
    assert!(failed && none.contains("no such container"), "{none}");
    client.shutdown();
}

#[test]
fn the_same_containers_give_the_same_rows_and_details_byte_for_byte() {
    let mut runs = Vec::new();
    for _ in 0..3 {
        let fixture = Fixture::new(&world());
        let mut client = fixture.start();
        let rows = rows_with_usage(&mut client);
        let mut said = serde_json::to_string(&rows).expect("json");
        for id in [API, DB, WORKER, GRAFANA] {
            let details = client
                .call::<GetRow>(&RowGetParams {
                    view: "containers".into(),
                    id: id.into(),
                })
                .expect("details");
            said.push_str(&serde_json::to_string(&details).expect("json"));
        }
        client.shutdown();
        runs.push(said);
    }
    assert!(runs[0].len() > 1500, "enough to compare: {}", runs[0].len());
    assert_eq!(runs[0], runs[1]);
    assert_eq!(runs[1], runs[2]);
}

#[test]
fn a_run_for_tools_reads_again_and_takes_the_short_ids_it_gives() {
    let fixture = Fixture::new(&world());
    let mut client = fixture.start_with(StartedFor::Tools);
    let tool = |client: &mut Client, name: &str, arguments: Value| {
        let done = client
            .call::<CallTool>(&ToolCallParams {
                name: name.into(),
                arguments,
            })
            .expect("answered");
        (
            done.content
                .iter()
                .map(|piece| piece.text.as_str())
                .collect::<String>(),
            done.is_error,
        )
    };
    let (logs, failed) = tool(&mut client, "logs", json!({"container": "a1a1a1a1a1a1"}));
    assert!(
        !failed && logs.contains("ERROR connect"),
        "the short id the list gives: {logs}"
    );
    let (first, _) = tool(&mut client, "containers", json!({"all": true}));
    assert_eq!(first.lines().count(), 4);
    let mut world = fixture.world();
    world["containers"]
        .as_array_mut()
        .expect("rows")
        .push(container(
            "c5c5c5c5c5c5c5c5c5c5c5c5c5c5c5c5c5c5c5c5c5c5c5c5c5c5c5c5c5c5c5c5",
            "new-one",
            "busybox",
            "running",
            None,
            None,
        ));
    fixture.set_world(&world);
    std::thread::sleep(Duration::from_millis(3200));
    let (later, _) = tool(&mut client, "containers", json!({"all": true}));
    assert!(
        later.contains("new-one"),
        "read again, not kept as it was: {later}"
    );
    client.shutdown();
}

#[test]
fn odd_answers_empty_engines_long_lines_and_many_lines() {
    // An answer that is no JSON: said, and passed over when it is right again.
    let fixture = Fixture::new(&world());
    std::fs::write(fixture.dir().join("garbage"), "").expect("garbage");
    let mut client = fixture.start();
    let notices = notices_until(&mut client, |n| !statuses(n, Tone::Wrong).is_empty());
    assert!(
        statuses(&notices, Tone::Wrong)[0].contains("printed no JSON"),
        "{notices:?}"
    );
    std::fs::remove_file(fixture.dir().join("garbage")).expect("right again");
    notices_until(&mut client, |n| !statuses(n, Tone::Fine).is_empty());
    let none = client
        .call_waiting::<RunAction>(
            &ActionRunParams {
                action: "restart".into(),
                view: "containers".into(),
                ..ActionRunParams::default()
            },
            Duration::from_secs(20),
        )
        .expect_err("no container named");
    assert!(format!("{none:#}").contains("no item"), "{none:#}");
    assert!(
        client
            .call::<GetRow>(&RowGetParams {
                view: "containers".into(),
                id: String::new()
            })
            .is_err()
    );
    client.shutdown();

    // No container at all.
    let mut empty = world();
    empty["containers"] = json!([]);
    let fixture = Fixture::new(&empty);
    let mut client = fixture.start();
    let notices = notices_until(&mut client, |n| !statuses(n, Tone::Fine).is_empty());
    assert_eq!(
        statuses(&notices, Tone::Fine)[0],
        "Docker 29.9.2 · 0 containers · 0 running"
    );
    assert_eq!(
        rows(&mut client, Some("All"), None).expect("listed").len(),
        0
    );
    let refused = client
        .call::<OpenLog>(&LogOpenParams {
            view: "logs".into(),
            item: None,
            filter: None,
            since: None,
        })
        .expect_err("nothing running");
    assert!(format!("{refused:#}").contains("No container is running"));
    client.shutdown();

    // A line of 200 000 characters, then 3000 lines at once: each told, in order, a thousand at most a notice.
    let mut many = world();
    let long = "x".repeat(200_000);
    let mut lines = vec![json!({"t": "2026-12-01T06:00:00Z", "text": long, "err": false})];
    // A millisecond apart, all on standard output (two pipes' order across batches is the one
    // thing not kept: see the record).
    for i in 0..3000 {
        lines.push(json!({"t": format!("2026-12-01T06:10:{:02}.{:03}Z", i / 1000, i % 1000), "text": format!("line {i}"), "err": false}));
    }
    many["logs"][API] = json!(lines);
    let fixture = Fixture::new(&many);
    let mut client = fixture.start();
    rows_with_usage(&mut client);
    let stream = open_log(&mut client, Some(API), None, Some(0));
    let notices = notices_until(&mut client, |n| log_lines(n, &stream).len() >= 3001);
    let biggest = notices
        .iter()
        .filter_map(|n| match n {
            Notice::LogLines(lines) if lines.stream == stream => Some(lines.lines.len()),
            _ => None,
        })
        .max()
        .unwrap_or(0);
    assert!(biggest <= 1000, "a notice held {biggest} lines");
    let got = log_lines(&notices, &stream);
    assert_eq!(got[0].text.len(), 200_000, "the long line whole");
    let times: Vec<i64> = got.iter().map(|line| line.time).collect();
    let mut sorted = times.clone();
    sorted.sort_unstable();
    assert_eq!(times, sorted, "in order");
    assert_eq!(got.len(), 3001);
    client.shutdown();
}

/// The real engine the docker command reaches now, read only: the table, each container's
/// details, a container's log opened and closed, the tools. Nothing is started, stopped or
/// restarted.
#[test]
#[ignore = "reads the real Docker engine of the current docker context; changes nothing"]
#[allow(clippy::too_many_lines)]
fn live_read_only() {
    let folder = tempfile::tempdir().expect("a folder");
    let params = InitializeParams {
        protocol: unifyterm_plugin::PROTOCOL,
        host: HostInfo {
            name: "UnifyTerm".into(),
            version: "0.15.0".into(),
            os: std::env::consts::OS.into(),
        },
        data_dir: folder.path().join("data"),
        settings: json!({}),
        proxy: None,
        locale: "en".into(),
        started_for: StartedFor::Window,
    };
    let (mut client, left_out) =
        Client::start(&[plugin()], &params, Host::new("docker", None)).expect("started");
    assert!(left_out.is_empty(), "{left_out:?}");
    let began = Instant::now();
    let notices = notices_until(&mut client, |n| {
        !statuses(n, Tone::Fine).is_empty() || !statuses(n, Tone::Wrong).is_empty()
    });
    eprintln!(
        "status after {:?}: {:?} {:?}",
        began.elapsed(),
        statuses(&notices, Tone::Fine),
        statuses(&notices, Tone::Wrong)
    );
    assert_ne!(statuses(&notices, Tone::Fine).len(), 0, "a status said");
    let all = rows(&mut client, Some("All"), None).expect("listed");
    eprintln!("{} containers", all.len());
    for row in &all {
        let cells: Vec<String> = ["state", "cpu", "memory", "ports", "started"]
            .iter()
            .map(|key| {
                format!(
                    "{key}={}",
                    row.cells.get(*key).map_or("-".to_owned(), Value::to_string)
                )
            })
            .collect();
        eprintln!("  tone={:?} {}", row.tone, cells.join(" "));
        let began = Instant::now();
        let details = client
            .call::<GetRow>(&RowGetParams {
                view: "containers".into(),
                id: row.id.clone(),
            })
            .expect("details");
        let labels: Vec<&str> = details.fields.iter().map(|f| f.label.as_str()).collect();
        eprintln!(
            "  details in {:?}: {labels:?}; text starts {:?}",
            began.elapsed(),
            details.text.lines().next()
        );
        assert!(
            !details.text.contains('='),
            "only names, no values: {}",
            details.text
        );
    }
    if let Some(row) = all.first() {
        let began = Instant::now();
        let opened = client
            .call::<OpenLog>(&LogOpenParams {
                view: "logs".into(),
                item: Some(row.id.clone()),
                filter: None,
                since: None,
            })
            .expect("opened");
        eprintln!("log opened in {:?}", began.elapsed());
        std::thread::sleep(Duration::from_secs(3));
        let notices = client.notices(Duration::from_millis(500));
        let lines = log_lines(&notices, &opened.stream);
        let ended = notices
            .iter()
            .any(|n| matches!(n, Notice::LogEnded(e) if e.stream == opened.stream));
        let levels = lines.iter().filter(|line| line.level.is_some()).count();
        eprintln!(
            "log: {} lines ({levels} with a level), ended: {ended}",
            lines.len()
        );
        if let Some(first) = lines.first() {
            assert!(
                first.time > 1_600_000_000_000,
                "a docker time: {}",
                first.time
            );
        }
        let _ = client.call::<CloseLog>(&LogCloseParams {
            stream: opened.stream,
        });
    }
    let tool = |client: &mut Client, name: &str, arguments: Value| {
        let done = client
            .call::<CallTool>(&ToolCallParams {
                name: name.into(),
                arguments,
            })
            .expect("answered");
        (
            done.content
                .iter()
                .map(|piece| piece.text.as_str())
                .collect::<String>(),
            done.is_error,
        )
    };
    let (list, failed) = tool(&mut client, "containers", json!({"all": true}));
    assert!(!failed, "{list}");
    eprintln!("tool containers: {} lines", list.lines().count());
    if let Some(row) = all.first() {
        let short = row.id.get(..12).unwrap_or(&row.id).to_owned();
        let (logs, failed) = tool(&mut client, "logs", json!({"container": short, "lines": 5}));
        assert!(!failed, "{logs}");
        eprintln!("tool logs: {} lines", logs.lines().count());
    }
    client.shutdown();
}

/// Whether a process runs, as the system says.
fn alive(pid: u64) -> bool {
    if cfg!(windows) {
        let out = std::process::Command::new("tasklist")
            .args(["/FI", &format!("PID eq {pid}"), "/NH"])
            .output()
            .expect("tasklist");
        String::from_utf8_lossy(&out.stdout).contains(&format!(" {pid} "))
    } else {
        std::process::Command::new("kill")
            .args(["-0", &pid.to_string()])
            .status()
            .is_ok_and(|status| status.success())
    }
}

#[test]
fn the_programs_it_started_end_with_it() {
    let fixture = Fixture::new(&world());
    let mut client = fixture.start();
    rows_with_usage(&mut client);
    let stream = open_log(&mut client, Some(API), None, None);
    notices_until(&mut client, |n| !log_lines(n, &stream).is_empty());
    // No container running from now: `docker stats` writes nothing, and would never learn.
    let mut world = fixture.world();
    for container in world["containers"].as_array_mut().expect("rows") {
        if container["Id"] != API {
            container["State"]["Status"] = json!("exited");
        }
    }
    fixture.set_world(&world);
    std::thread::sleep(Duration::from_millis(500));
    let pid_of = |word: &str| -> u64 {
        fixture
            .calls_with(word)
            .last()
            .and_then(|call| call["pid"].as_u64())
            .expect("a call")
    };
    let (stats, logs) = (pid_of("stats"), pid_of("logs"));
    assert!(
        alive(stats) && alive(logs),
        "both run while the plugin does"
    );
    client.shutdown();
    let until = Instant::now() + Duration::from_secs(5);
    while (alive(stats) || alive(logs)) && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(100));
    }
    assert!(!alive(stats), "docker stats ended with the plugin");
    assert!(!alive(logs), "docker logs ended with the plugin");
}

#[test]
fn docker_stats_with_nothing_running_ends_with_it_too() {
    let mut world = world();
    for container in world["containers"].as_array_mut().expect("rows") {
        container["State"]["Status"] = json!("exited");
    }
    let fixture = Fixture::new(&world);
    let mut client = fixture.start();
    notices_until(&mut client, |n| !statuses(n, Tone::Fine).is_empty());
    let until = Instant::now() + WAIT;
    while fixture.calls_with("stats").is_empty() {
        assert!(Instant::now() < until, "docker stats never started");
        std::thread::sleep(Duration::from_millis(100));
    }
    let stats = fixture.calls_with("stats")[0]["pid"]
        .as_u64()
        .expect("its pid");
    std::thread::sleep(Duration::from_millis(500));
    assert!(alive(stats), "it runs, saying nothing");
    client.shutdown();
    let until = Instant::now() + Duration::from_secs(5);
    while alive(stats) && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(100));
    }
    assert!(
        !alive(stats),
        "ended with the plugin, though it never wrote"
    );
}
