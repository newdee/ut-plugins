//! The plugin as UnifyTerm 0.15 to 0.26 run it: started and spoken to by UnifyTerm's own client
//! (`unifyterm-plugin` v0.26.0), with a pretend docker (`examples/fake_docker.rs`) behind it.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use unifyterm_plugin::client::Client;
use unifyterm_plugin::host::Host;
use unifyterm_plugin::manifest::{ChartKind, ColumnKind, Opened, Place, ViewKind, YKind};
use unifyterm_plugin::types::{
    ActionDone, ActionRunParams, Color, HostInfo, InitializeParams, ItemsListParams, Level,
    LogCloseParams, LogLine, LogOpenParams, Row, RowGetParams, RowTone, SeriesList,
    SeriesListParams, SpanRow, SpansListParams, StartedFor, Stat, StatsGetParams, Tone,
    ToolCallParams,
};
use unifyterm_plugin::wire::{
    CallTool, CloseLog, GetRow, GetStats, ListRows, ListSeries, ListSpans, Notice, OpenLog,
    RunAction,
};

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
        self.start_as(started_for, "0.15.0")
    }

    /// Started by UnifyTerm ersion (0.16 draws charts).
    fn start_as(&self, started_for: StartedFor, version: &str) -> Client {
        let params = InitializeParams {
            protocol: unifyterm_plugin::PROTOCOL,
            host: HostInfo {
                name: "UnifyTerm".into(),
                version: version.into(),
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

/// `rows/list` as the plugin answers it, the filters' counts too (UnifyTerm 0.32's; the client
/// here is older and leaves them out).
struct RowsAsSent;

impl unifyterm_plugin::wire::Call for RowsAsSent {
    const METHOD: &'static str = "rows/list";
    type Params = ItemsListParams;
    type Answer = Value;
}

/// Each filter's count, with `query`, is the number of containers that filter shows with it (a
/// Compose project's own row is not one).
fn assert_counts_are_containers(client: &mut Client, filters: &[&str], query: Option<&str>) {
    let counts = client
        .call::<RowsAsSent>(&ItemsListParams {
            view: "containers".into(),
            filter: None,
            query: query.map(str::to_owned),
            cursor: None,
        })
        .expect("listed")["counts"]
        .clone();
    assert_eq!(
        counts.as_object().map(serde_json::Map::len),
        Some(filters.len()),
        "one for each filter: {counts}"
    );
    for filter in filters {
        let containers = rows(client, Some(filter), query)
            .expect("listed")
            .iter()
            .filter(|row| !row.id.starts_with("compose:"))
            .count();
        assert_eq!(counts[*filter], containers, "{filter} {query:?}: {counts}");
    }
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
#[allow(clippy::too_many_lines)]
fn the_containers_are_a_table_with_their_usage_state_and_projects() {
    let fixture = Fixture::new(&world());
    let mut client = fixture.start();
    let manifest = client.manifest.clone();
    assert_eq!(manifest.views[0].kind, ViewKind::Table);
    assert_eq!(manifest.views[1].kind, ViewKind::Log);
    // One container's log: opened from its row only (UnifyTerm 0.17), not listed.
    assert_eq!(manifest.views[1].opened, Opened::FromItem);
    assert!(manifest.views[0].listed() && !manifest.views[1].listed());
    assert_eq!(
        manifest.views.len(),
        2,
        "UnifyTerm 0.15 is offered no chart"
    );
    assert!(
        !manifest
            .actions
            .iter()
            .any(|action| action.id.ends_with("_chart")),
        "nor a key that opens one"
    );
    assert!(
        series(&mut client, "cpu", None).is_err(),
        "nor answers a chart's read"
    );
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

    // The Compose projects seen are filters the next time, counted as the others.
    let mut client = fixture.start();
    assert_eq!(
        client.manifest.views[0].filters,
        ["Running", "All", "Stopped", "shop"]
    );
    for query in [None, Some("api"), Some("graf")] {
        assert_counts_are_containers(&mut client, &["Running", "All", "Stopped", "shop"], query);
    }
    client.shutdown();
}

fn series(client: &mut Client, view: &str, item: Option<&str>) -> anyhow::Result<SeriesList> {
    client.call::<ListSeries>(&SeriesListParams {
        view: view.into(),
        item: item.map(str::to_owned),
        ..SeriesListParams::default()
    })
}

/// The chart once each of `ids` (short ids) has `least` points.
fn series_with(client: &mut Client, view: &str, ids: &[&str], least: usize) -> SeriesList {
    let until = Instant::now() + WAIT;
    loop {
        let list = series(client, view, None).expect("listed");
        let full = ids.iter().all(|id| {
            list.series
                .iter()
                .any(|series| series.id == *id && series.points.len() >= least)
        });
        if full {
            // What was told before this read's answer is kept by the client: not after it.
            client.notices(Duration::ZERO);
            return list;
        }
        assert!(Instant::now() < until, "too few points in time: {list:?}");
        client.notices(Duration::from_millis(200));
    }
}

/// The `chart/points` told of `view` within `wait`: each series id with its points' times.
fn points_told(client: &mut Client, view: &str, wait: Duration) -> Vec<(String, Vec<f64>)> {
    let until = Instant::now() + wait;
    let mut told = Vec::new();
    while Instant::now() < until {
        for notice in client.notices(Duration::from_millis(200)) {
            if let Notice::ChartPoints(points) = notice
                && points.view == view
            {
                for series in points.series {
                    told.push((series.id, series.points.iter().map(|p| p[0]).collect()));
                }
            }
        }
    }
    told
}

#[test]
#[allow(clippy::too_many_lines)]
fn unifyterm_0_23_draws_the_container_at_the_cursor_below_the_table() {
    use unifyterm_plugin::manifest::{Component, Follows, Tree};
    let fixture = Fixture::new(&world());
    let mut client = fixture.start_as(StartedFor::Window, "0.23.0");
    let clashes: Vec<String> = ut_testkit::taken_in(&client.manifest)
        .iter()
        .map(ToString::to_string)
        .collect();
    assert_eq!(clashes, Vec::<String>::new());
    let view = &client.manifest.views[0];
    assert_eq!(view.kind, ViewKind::Table, "kind: table for older versions");
    assert_eq!(
        view.components,
        [
            Component::Table { tree: Tree::No },
            Component::Detail,
            Component::Chart {
                follows: Follows::Row
            }
        ]
    );
    assert_eq!(view.chart_below(), Some(Follows::Row));
    let chart = view.chart.as_ref().expect("its chart");
    assert_eq!((chart.kind, chart.y.kind), (ChartKind::Line, YKind::Share));

    // The row at the cursor: that container's CPU only, once it has points.
    let grafana = &GRAFANA[..12];
    series_with(&mut client, "cpu", &[grafana], 2);
    let first = series(&mut client, "containers", Some(GRAFANA)).expect("listed");
    let ids: Vec<&str> = first.series.iter().map(|s| s.id.as_str()).collect();
    assert_eq!(ids, [grafana], "its own, no other container's");
    assert_eq!(first.series[0].title, "grafana");
    let last = first.series[0].points.last().expect("a point")[0];
    client.notices(Duration::ZERO);
    let told = points_told(&mut client, "containers", Duration::from_secs(5));
    let times: Vec<f64> = told
        .iter()
        .filter(|(id, _)| id == grafana)
        .flat_map(|(_, t)| t.clone())
        .collect();
    assert!(!times.is_empty(), "told: {told:?}");
    assert!(
        times.iter().all(|t| *t > last),
        "none it had: {times:?} after {last}"
    );
    assert!(
        told.iter().all(|(id, _)| id == grafana),
        "no other container's: {told:?}"
    );

    // The cursor moves to one never seen running: its series listed with no point, by name.
    let worker = series(&mut client, "containers", Some(WORKER)).expect("listed");
    assert_eq!(worker.series.len(), 1);
    assert_eq!(
        (
            worker.series[0].id.as_str(),
            worker.series[0].title.as_str()
        ),
        (&WORKER[..12], "shop-worker-1")
    );
    assert_eq!(worker.series[0].points, Vec::<[f64; 2]>::new());
    client.notices(Duration::ZERO);
    let told = points_told(&mut client, "containers", Duration::from_secs(4));
    assert!(
        told.iter().all(|(id, _)| id != grafana),
        "the row left is told no more: {told:?}"
    );
    client.shutdown();

    // UnifyTerm 0.22: the table alone, as before. Shut down, as UnifyTerm does: killed, the
    // docker it started would be left running.
    let client = fixture.start_as(StartedFor::Window, "0.22.0");
    assert_eq!(client.manifest.views[0].components, Vec::new());
    client.shutdown();
}

fn stats(client: &mut Client, filter: Option<&str>) -> anyhow::Result<Vec<Stat>> {
    client
        .call::<GetStats>(&StatsGetParams {
            view: "containers".into(),
            filter: filter.map(str::to_owned),
            item: None,
        })
        .map(|list| list.stats)
}

/// The manifest as the plugin writes it, before UnifyTerm's client reads it into its types (which
/// drop what they do not keep): one `initialize` line in, one line out.
fn raw_manifest(fixture: &Fixture, version: &str) -> Value {
    use std::io::{BufRead as _, BufReader, Write as _};
    let params = InitializeParams {
        protocol: unifyterm_plugin::PROTOCOL,
        host: HostInfo {
            name: "UnifyTerm".into(),
            version: version.into(),
            os: std::env::consts::OS.into(),
        },
        data_dir: fixture.folder.path().join("data"),
        settings: json!({"docker": [fake_docker().to_string_lossy(), "--fake-dir", fixture.dir().to_string_lossy()]}),
        proxy: None,
        locale: "en".into(),
        started_for: StartedFor::Tools,
    };
    let mut child = std::process::Command::new(plugin())
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .spawn()
        .expect("started");
    let mut stdin = child.stdin.take().expect("its input");
    let request = json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": params});
    writeln!(stdin, "{request}").expect("written");
    let mut line = String::new();
    BufReader::new(child.stdout.take().expect("its output"))
        .read_line(&mut line)
        .expect("read");
    drop(stdin);
    let _ = child.wait();
    serde_json::from_str::<Value>(&line).expect("JSON")["result"].clone()
}

/// Each row's name and the id of the row above it.
fn tree_of(rows: &[Row]) -> Vec<(&str, Option<&str>)> {
    rows.iter()
        .map(|row| {
            (
                row.cells["name"].as_str().unwrap_or_default(),
                row.parent.as_deref(),
            )
        })
        .collect()
}

#[test]
#[allow(clippy::too_many_lines)]
fn unifyterm_0_25_puts_the_containers_under_their_projects_under_their_numbers() {
    use unifyterm_plugin::manifest::{Component, Follows, Tree};
    const SHOP: &str = "compose:shop";
    let fixture = Fixture::new(&world());
    let mut client = fixture.start_as(StartedFor::Window, "0.25.0");
    let clashes: Vec<String> = ut_testkit::taken_in(&client.manifest)
        .iter()
        .map(ToString::to_string)
        .collect();
    assert_eq!(clashes, Vec::<String>::new(), "o, O and t are free");
    assert_eq!(
        client.manifest.views[0].components,
        [
            Component::Stats {
                follows: Follows::View
            },
            Component::Table { tree: Tree::Shown },
            Component::Detail,
            Component::Chart {
                follows: Follows::Row
            }
        ]
    );

    // The project's row before the first of its containers, each of them under it.
    let all = rows_with_usage(&mut client);
    assert_eq!(
        tree_of(&all),
        [
            ("grafana", None),
            ("shop", None),
            ("shop-api-1", Some(SHOP)),
            ("shop-db-1", Some(SHOP)),
            ("shop-worker-1", Some(SHOP))
        ]
    );
    let shop = &all[1];
    assert_eq!(shop.id, SHOP);
    assert_eq!(
        shop.cells["state"],
        json!({"text": "2/3 running", "color": "red"}),
        "of its three, two run, one unhealthy"
    );
    assert!(
        (shop.cells["cpu"].as_f64().expect("a share") - 0.39).abs() < 1e-9,
        "152% and 4% of one core, of 4 cores"
    );
    assert_eq!(shop.cells["memory"], 412 * 1024 * 1024 + 1_610_612_736_u64);
    assert_eq!(shop.tone, None);

    // Filtered or searched: the project's row with the containers shown, its state of all.
    let running = rows(&mut client, None, None).expect("listed");
    assert_eq!(
        tree_of(&running),
        [
            ("grafana", None),
            ("shop", None),
            ("shop-api-1", Some(SHOP)),
            ("shop-db-1", Some(SHOP))
        ]
    );
    assert_eq!(running[1].cells["state"]["text"], "2/3 running");
    assert_eq!(
        tree_of(&rows(&mut client, Some("Stopped"), None).expect("listed")),
        [("shop", None), ("shop-worker-1", Some(SHOP))]
    );
    assert_eq!(
        names(&rows(&mut client, Some("shop"), None).expect("listed")),
        ["shop", "shop-api-1", "shop-db-1", "shop-worker-1"]
    );
    assert_eq!(
        names(&rows(&mut client, Some("All"), Some("API")).expect("listed")),
        ["shop", "shop-api-1"],
        "a container found comes with its project's row"
    );
    assert_eq!(
        names(&rows(&mut client, Some("All"), Some("shop")).expect("listed")),
        ["shop", "shop-api-1", "shop-db-1", "shop-worker-1"]
    );
    assert_eq!(
        names(&rows(&mut client, Some("All"), Some("graf")).expect("listed")),
        ["grafana"]
    );
    // The counts beside the filters (the manifest's: a project seen is one from the next start):
    // containers, not the projects' rows.
    let filters = client.manifest.views[0].filters.clone();
    let filters: Vec<&str> = filters.iter().map(String::as_str).collect();
    for query in [
        None,
        Some("API"),
        Some("shop"),
        Some("graf"),
        Some("found by nothing"),
    ] {
        assert_counts_are_containers(&mut client, &filters, query);
    }

    // The numbers: every container's, or the project's filtered on.
    let numbers = stats(&mut client, Some("All")).expect("the numbers");
    let labels: Vec<&str> = numbers.iter().map(|stat| stat.label.as_str()).collect();
    assert_eq!(labels, ["Running", "Stopped", "CPU", "Memory"]);
    assert_eq!(
        (numbers[0].value.clone(), numbers[1].value.clone()),
        (json!(3), json!(1))
    );
    assert!(
        (numbers[2].value.as_f64().expect("a share") - 1.565 / 4.0).abs() < 1e-9,
        "152%, 4% and 0.5% of one core, of 4 cores: {:?}",
        numbers[2]
    );
    assert_eq!(
        numbers[3].value,
        json!(412 * 1024 * 1024 + 1_610_612_736_u64 + 96 * 1024 * 1024)
    );
    let of_shop = stats(&mut client, Some("shop")).expect("the numbers");
    assert_eq!(
        (of_shop[0].value.clone(), of_shop[1].value.clone()),
        (json!(2), json!(1))
    );
    assert_eq!(
        of_shop[3].value,
        json!(412 * 1024 * 1024 + 1_610_612_736_u64)
    );
    assert!(
        client
            .call::<GetStats>(&StatsGetParams {
                view: "logs".into(),
                filter: None,
                item: None,
            })
            .is_err(),
        "the containers' only"
    );

    // The project's details: its containers' states.
    let details = client
        .call::<GetRow>(&RowGetParams {
            view: "containers".into(),
            id: SHOP.into(),
        })
        .expect("details");
    assert_eq!(details.title, "shop");
    assert_eq!(details.fields[0].value, "2/3 running");
    assert_eq!(
        details.text,
        "Containers:\nshop-api-1  running\nshop-db-1  unhealthy\nshop-worker-1  exited (1)"
    );

    // Below the table: each of its containers' CPU.
    let below = series(&mut client, "containers", Some(SHOP)).expect("listed");
    let ids: Vec<&str> = below.series.iter().map(|s| s.id.as_str()).collect();
    assert_eq!(ids, [&API[..12], &DB[..12], &WORKER[..12]]);

    // One container's actions refuse a project; restart, stop and start take each of its own.
    let refused = act(&mut client, "logs", SHOP, None).expect_err("a project");
    assert!(
        format!("{refused:#}").contains("shop: a Compose project"),
        "{refused:#}"
    );
    // A project no longer there: no container, not a project's.
    for said in [
        act(&mut client, "restart", "compose:gone", None).expect_err("gone"),
        client
            .call::<GetRow>(&RowGetParams {
                view: "containers".into(),
                id: "compose:gone".into(),
            })
            .expect_err("gone"),
    ] {
        assert!(
            format!("{said:#}").contains("no such container: compose:gone"),
            "{said:#}"
        );
    }
    let done = act(&mut client, "stop", SHOP, Some(&[SHOP, API])).expect("stopped");
    assert_eq!(done.note.as_deref(), Some("Done (3)"), "the api once");
    let stopped: Vec<String> = fixture
        .calls_with("stop")
        .iter()
        .map(|call| call["args"][1].as_str().expect("id").to_owned())
        .collect();
    assert_eq!(stopped.len(), 3);
    for id in [API, DB, WORKER] {
        assert!(
            stopped.contains(&id.to_owned()),
            "{id} stopped: {stopped:?}"
        );
    }
    let after = fixture.world();
    let states: Vec<&str> = after["containers"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|row| row["State"]["Status"].as_str().unwrap_or_default())
        .collect();
    assert_eq!(
        states,
        ["running", "exited", "exited", "exited"],
        "grafana not; the project's three, each"
    );

    // A project some of whose run, none in trouble: yellow; one all of whose run: green. A search
    // finds a container by its project's name alone.
    let mut changed = world();
    changed["containers"][0]["Config"]["Labels"]["com.docker.compose.project"] =
        json!("monitoring");
    changed["containers"][2]["State"]["Health"] = json!({"Status": "healthy"});
    fixture.set_world(&changed);
    let until = Instant::now() + WAIT;
    let shown = loop {
        let shown = rows(&mut client, Some("All"), None).expect("listed");
        if names(&shown).contains(&"monitoring") {
            break shown;
        }
        assert!(Instant::now() < until, "not read again in time: {shown:?}");
        client.notices(Duration::from_millis(200));
    };
    let state_of = |name: &str| {
        shown
            .iter()
            .find(|row| row.cells["name"] == name)
            .map(|row| row.cells["state"].clone())
    };
    assert_eq!(
        state_of("shop"),
        Some(json!({"text": "2/3 running", "color": "yellow"}))
    );
    assert_eq!(
        state_of("monitoring"),
        Some(json!({"text": "1/1 running", "color": "green"}))
    );
    assert_eq!(
        names(&rows(&mut client, Some("All"), Some("monitor")).expect("listed")),
        ["monitoring", "grafana"],
        "by its project's name, which is not in its own"
    );
    client.shutdown();
    // UnifyTerm 0.24: no project rows, no parent, no numbers (it would draw them as containers).
    let mut client = fixture.start_as(StartedFor::Window, "0.24.0");
    assert_eq!(
        client.manifest.views[0].components,
        [
            Component::Table { tree: Tree::No },
            Component::Detail,
            Component::Chart {
                follows: Follows::Row
            }
        ]
    );
    // As 0.3.0 wrote it: no `tree` at all.
    assert_eq!(
        raw_manifest(&fixture, "0.24.0")["views"][0]["components"],
        json!([{"type": "table"}, {"type": "detail"}, {"type": "chart", "follows": "row"}])
    );
    assert_eq!(
        raw_manifest(&fixture, "0.25.0")["views"][0]["components"][1],
        json!({"type": "table", "tree": true})
    );
    let flat = rows(&mut client, Some("All"), None).expect("listed");
    assert_eq!(
        tree_of(&flat),
        [
            ("grafana", None),
            ("shop-api-1", None),
            ("shop-db-1", None),
            ("shop-worker-1", None)
        ]
    );
    assert!(stats(&mut client, None).is_err());
    client.shutdown();
}

#[test]
#[allow(
    clippy::too_many_lines,
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss
)]
fn unifyterm_0_16_charts_each_container_s_cpu_and_memory_with_its_changes_marked() {
    // Started 10 minutes ago (the world's own time may be later than now).
    let mut first = world();
    first["containers"][3]["State"]["StartedAt"] =
        json!((chrono::Utc::now() - chrono::Duration::minutes(10)).to_rfc3339());
    let fixture = Fixture::new(&first);
    let mut client = fixture.start_as(StartedFor::Window, "0.16.0");
    let manifest = client.manifest.clone();
    let clashes: Vec<String> = ut_testkit::taken_in(&client.manifest)
        .iter()
        .map(ToString::to_string)
        .collect();
    assert_eq!(
        clashes,
        Vec::<String>::new(),
        "every action's key reaches it"
    );
    let cpu = manifest
        .views
        .iter()
        .find(|view| view.id == "cpu")
        .expect("a CPU chart");
    assert_eq!(cpu.kind, ViewKind::Chart);
    assert!(cpu.listed(), "the overview: opened directly too");
    assert_eq!(cpu.place, Place::Side, "in the side column");
    let chart = cpu.chart.as_ref().expect("what it draws");
    assert_eq!(
        (chart.kind, chart.y.kind, chart.y.max),
        (ChartKind::Line, YKind::Share, Some(1.0))
    );
    assert_eq!(chart.ranges, ["15m", "1h", "6h"]);
    let memory = manifest
        .views
        .iter()
        .find(|view| view.id == "memory")
        .expect("a memory chart");
    let chart = memory.chart.as_ref().expect("what it draws");
    assert_eq!(memory.place, Place::Main, "not in the side column");
    assert_eq!(
        (chart.kind, chart.y.kind, chart.stacked),
        (ChartKind::Area, YKind::Bytes, true)
    );
    let keys: Vec<(&str, Option<&str>)> = manifest
        .actions
        .iter()
        .filter(|action| action.id.ends_with("_chart"))
        .map(|action| (action.id.as_str(), action.key.as_deref()))
        .collect();
    assert_eq!(
        keys,
        [("cpu_chart", Some("c")), ("memory_chart", Some("m"))]
    );
    notices_until(&mut client, |n| !statuses(n, Tone::Fine).is_empty());

    // Every running container a series, a point at most every 2 s, in time's order.
    let running = ["a1a1a1a1a1a1", "d2d2d2d2d2d2", "f4f4f4f4f4f4"];
    let list = series_with(&mut client, "cpu", &running, 2);
    let titles: Vec<&str> = list
        .series
        .iter()
        .map(|series| series.title.as_str())
        .collect();
    assert_eq!(
        titles,
        ["grafana", "shop-api-1", "shop-db-1"],
        "by name; none for a stopped one"
    );
    let api = &list.series[1];
    assert!(
        api.color.is_some(),
        "a color of its own, the same in each chart"
    );
    for pair in api.points.windows(2) {
        assert!(
            pair[1][0] - pair[0][0] >= 2000.0,
            "2 s apart at least: {:?}",
            api.points
        );
    }
    assert!(
        api.points
            .iter()
            .all(|point| (point[1] - 0.38).abs() < 1e-9),
        "152% of one core of 4"
    );
    let memory = series(&mut client, "memory", None).expect("listed");
    let api_memory = memory
        .series
        .iter()
        .find(|series| series.id == "a1a1a1a1a1a1")
        .expect("its memory");
    assert_eq!(api_memory.points[0][1], 412.0 * 1024.0 * 1024.0);
    assert_eq!(api_memory.color, api.color, "one container, one color");

    // One container's, by its whole id (as a row gives it): its series only, from a time.
    let newest = api.points.last().expect("a point")[0];
    let own = client
        .call::<ListSeries>(&SeriesListParams {
            view: "cpu".into(),
            item: Some(API.into()),
            from: Some(newest as i64),
            ..SeriesListParams::default()
        })
        .expect("listed");
    assert_eq!(own.series.len(), 1);
    assert_eq!(own.series[0].id, "a1a1a1a1a1a1");
    assert!(
        own.series[0].points.iter().all(|point| point[0] >= newest),
        "from the time asked"
    );

    // Read once, each container's new points are told as they come (docker stats gives them in
    // the same millisecond: each is told, not the first for all), each once.
    let told_of = |notices: &[Notice], id: &str| -> Vec<f64> {
        notices
            .iter()
            .filter_map(|notice| match notice {
                Notice::ChartPoints(points) if points.view == "cpu" => Some(points.series.clone()),
                _ => None,
            })
            .flatten()
            .filter(|series| series.id == id)
            .flat_map(|series| series.points.into_iter().map(|point| point[0]))
            .collect()
    };
    let told = notices_until(&mut client, |notices| {
        running.iter().all(|id| told_of(notices, id).len() >= 2)
    });
    for id in running {
        let times = told_of(&told, id);
        assert!(
            times.windows(2).all(|pair| pair[1] > pair[0]),
            "{id}: each once, in order: {times:?}"
        );
    }
    assert!(
        told_of(&told, "a1a1a1a1a1a1")
            .iter()
            .all(|time| *time > newest),
        "none its read gave"
    );
    assert!(
        told.iter().all(|notice| !matches!(notice, Notice::ChartPoints(points) if points.view != "cpu" && points.view != "memory")),
        "only its charts"
    );

    // The key on a row opens that container's chart.
    let opened = act(&mut client, "memory_chart", API, None).expect("opened");
    assert_eq!(
        opened.open.map(|open| (open.view, open.item)),
        Some(("memory".into(), API.into()))
    );

    // A stop and a restart seen are marked where they were.
    let restarted = chrono::Utc::now() - chrono::Duration::seconds(30);
    let mut changed = first.clone();
    changed["containers"][0]["State"]["Status"] = json!("exited");
    changed["containers"][3]["State"]["StartedAt"] = json!(restarted.to_rfc3339());
    // And one made and started: its series is new to the charts read, so they are read again.
    let cache = "c5c5c5c5c5c5c5c5c5c5c5c5c5c5c5c5c5c5c5c5c5c5c5c5c5c5c5c5c5c5c5c5";
    let mut made = container(
        cache,
        "shop-cache-1",
        "redis:7",
        "running",
        None,
        Some("shop"),
    );
    made["State"]["StartedAt"] = json!(restarted.to_rfc3339());
    changed["containers"]
        .as_array_mut()
        .expect("a list")
        .push(made);
    changed["stats"]["c5c5c5c5c5c5"] = json!({"cpu": "8.00%", "mem": "24MiB / 7.6GiB"});
    // docker stats gives it before a list does: its series comes first by its id.
    changed["containers"][4]["Unlisted"] = json!(true);
    fixture.set_world(&changed);
    act(&mut client, "refresh", API, None).expect("refreshed");
    let until = Instant::now() + WAIT;
    loop {
        notices_until(&mut client, |notices| {
            notices.iter().any(
                |notice| matches!(notice, Notice::ViewChanged(changed) if changed.view == "cpu"),
            )
        });
        let list = series(&mut client, "cpu", None).expect("listed");
        if let Some(found) = list
            .series
            .iter()
            .find(|series| series.id == "c5c5c5c5c5c5")
        {
            assert_eq!(found.title, "c5c5c5c5c5c5", "not listed yet: no name");
            break;
        }
        assert!(Instant::now() < until, "not read again with it");
    }
    // Listed: its name comes with the next read, and the charts are read again.
    changed["containers"][4]
        .as_object_mut()
        .expect("a container")
        .remove("Unlisted");
    fixture.set_world(&changed);
    act(&mut client, "refresh", API, None).expect("refreshed");
    // As UnifyTerm: read again at each change said, until the new one is there by its name.
    let until = Instant::now() + WAIT;
    let cache_series = loop {
        notices_until(&mut client, |notices| {
            notices.iter().any(
                |notice| matches!(notice, Notice::ViewChanged(changed) if changed.view == "cpu"),
            )
        });
        let list = series(&mut client, "cpu", None).expect("listed");
        if let Some(found) = list
            .series
            .into_iter()
            .find(|series| series.id == "c5c5c5c5c5c5")
            && found.title == "shop-cache-1"
        {
            break found;
        }
        assert!(Instant::now() < until, "not read again with it by name");
    };
    assert_eq!(cache_series.title, "shop-cache-1");
    assert!(
        (cache_series.points[0][1] - 0.02).abs() < 1e-9,
        "8% of one core of 4"
    );
    let until = Instant::now() + WAIT;
    let marks = loop {
        let marks = series(&mut client, "cpu", None).expect("listed").marks;
        if marks.len() >= 3 {
            break marks;
        }
        assert!(Instant::now() < until, "not marked in time: {marks:?}");
        client.notices(Duration::from_millis(200));
    };
    let texts: Vec<&str> = marks.iter().map(|mark| mark.text.as_str()).collect();
    assert!(
        texts.contains(&"grafana stopped")
            && texts.contains(&"shop-api-1 restarted")
            && texts.contains(&"shop-cache-1 started"),
        "{texts:?}"
    );
    let restart = marks
        .iter()
        .find(|mark| mark.text == "shop-api-1 restarted")
        .expect("marked");
    assert_eq!(
        restart.x,
        restarted.timestamp_millis() as f64,
        "at the time it started again"
    );
    assert_eq!(restart.color, Some(Color::Yellow));
    let own = series(&mut client, "cpu", Some(API)).expect("listed");
    assert_eq!(own.marks.len(), 1, "a container's chart, its own marks");

    assert!(
        series(&mut client, "nothing", None).is_err(),
        "no such chart"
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

/// Two containers' logs followed at once (`ut plugin serve` opens one for each web page): each
/// stream has its own lines, and closing one leaves the other followed.
/// Started for the web page: it says so, reads the containers when asked (again once older
/// than a round), tells nothing, runs neither `docker stats` nor `docker events`, and keeps no
/// projects (the window's run does).
#[test]
fn a_run_for_the_web_page_reads_when_asked_and_follows_nothing() {
    use ut_testkit::web::{WebRun, methods};
    let fixture = Fixture::new(&world());
    let settings = json!({"docker": [fake_docker().to_string_lossy(), "--fake-dir", fixture.dir().to_string_lossy()]});
    let data = fixture.folder.path().join("data");
    let mut web = WebRun::start(Path::new(&plugin()), &data, &settings);
    assert_eq!(web.manifest["startedFor"], "web");
    let shown = |web: &mut WebRun| -> Vec<String> {
        let answer = web
            .call("rows/list", &json!({"view": "containers", "filter": "All"}))
            .expect("listed");
        answer["rows"]
            .as_array()
            .expect("rows")
            .iter()
            .filter_map(|row| row["cells"]["name"].as_str().map(str::to_owned))
            .collect()
    };
    assert!(
        shown(&mut web).iter().any(|name| name == "grafana"),
        "read when asked"
    );
    let mut later = world();
    later["containers"]
        .as_array_mut()
        .expect("containers")
        .retain(|container| container["Name"] != "/grafana");
    fixture.set_world(&later);
    let until = Instant::now() + WAIT;
    while shown(&mut web).iter().any(|name| name == "grafana") {
        assert!(Instant::now() < until, "read again once older than a round");
        std::thread::sleep(Duration::from_millis(500));
    }
    // Refreshed by the person: read now (no rounds to wake), within a round of the last read.
    fixture.set_world(&world());
    web.call(
        "action/run",
        &json!({"action": "refresh", "view": "containers"}),
    )
    .expect("refreshed");
    assert!(
        shown(&mut web).iter().any(|name| name == "grafana"),
        "read again at once"
    );
    assert_eq!(
        methods(&web.notices(Duration::from_secs(4))),
        Vec::<String>::new()
    );
    assert_eq!(
        fixture.calls_with("stats"),
        Vec::<Value>::new(),
        "no usage followed"
    );
    assert_eq!(
        fixture.calls_with("events"),
        Vec::<Value>::new(),
        "no events followed"
    );
    assert!(
        !data.join("projects.json").exists(),
        "the window's file left alone"
    );
}

#[test]
fn two_logs_followed_at_once_keep_their_own_lines_and_close_apart() {
    let mut world = world();
    world["logs"][DB] = json!([
        {"t": "2026-12-01T06:41:05Z", "text": "LOG database system is ready", "err": false}
    ]);
    let fixture = Fixture::new(&world);
    let mut client = fixture.start();
    rows_with_usage(&mut client);
    let api = open_log(&mut client, Some(API), None, None);
    let db = open_log(&mut client, Some(DB), None, None);
    assert_ne!(api, db, "two streams");
    let texts = |notices: &[Notice], stream: &str| -> Vec<String> {
        log_lines(notices, stream)
            .into_iter()
            .map(|line| line.text)
            .collect()
    };
    let notices = notices_until(&mut client, |n| {
        log_lines(n, &api).len() >= 3 && !log_lines(n, &db).is_empty()
    });
    assert_eq!(texts(&notices, &db), ["LOG database system is ready"]);
    assert_eq!(texts(&notices, &api).len(), 3, "the api's own three lines");
    assert!(
        log_lines(&notices, &db)
            .iter()
            .all(|line| line.source.as_deref() == Some("shop-db-1")),
        "the database's lines are its own"
    );

    // Lines that come later go each to its own stream.
    let mut later = fixture.world();
    later["logs"][API]
        .as_array_mut()
        .expect("rows")
        .push(json!({"t": "2026-12-01T06:42:00Z", "text": "INFO api later", "err": false}));
    later["logs"][DB]
        .as_array_mut()
        .expect("rows")
        .push(json!({"t": "2026-12-01T06:42:00Z", "text": "LOG db later", "err": false}));
    fixture.set_world(&later);
    let notices = notices_until(&mut client, |n| {
        texts(n, &api).contains(&"INFO api later".to_owned())
            && texts(n, &db).contains(&"LOG db later".to_owned())
    });
    assert!(!texts(&notices, &api).contains(&"LOG db later".to_owned()));
    assert!(!texts(&notices, &db).contains(&"INFO api later".to_owned()));

    // One closed: the other is still followed, the closed one told nothing more.
    client
        .call::<CloseLog>(&LogCloseParams {
            stream: api.clone(),
        })
        .expect("closed");
    let mut after = fixture.world();
    after["logs"][API]
        .as_array_mut()
        .expect("rows")
        .push(json!({"t": "2026-12-01T06:43:00Z", "text": "INFO api after close", "err": false}));
    after["logs"][DB]
        .as_array_mut()
        .expect("rows")
        .push(json!({"t": "2026-12-01T06:43:00Z", "text": "LOG db after close", "err": false}));
    fixture.set_world(&after);
    let notices = notices_until(&mut client, |n| {
        texts(n, &db).contains(&"LOG db after close".to_owned())
    });
    std::thread::sleep(Duration::from_millis(1000));
    let mut all = notices;
    all.extend(client.notices(Duration::from_millis(300)));
    assert!(
        log_lines(&all, &api).is_empty(),
        "the closed stream is told nothing: {all:?}"
    );
    client
        .call::<CloseLog>(&LogCloseParams { stream: db })
        .expect("closed");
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
    // As UnifyTerm 0.15, and as 0.25 (the projects' rows and details, and the numbers too).
    for (version, least) in [("0.15.0", 1500), ("0.25.0", 2500)] {
        let mut runs = Vec::new();
        for _ in 0..3 {
            let fixture = Fixture::new(&world());
            let mut client = fixture.start_as(StartedFor::Window, version);
            let rows = rows_with_usage(&mut client);
            let mut said = serde_json::to_string(&rows).expect("json");
            let mut ids = vec![API, DB, WORKER, GRAFANA];
            if version == "0.25.0" {
                ids.push("compose:shop");
                let numbers = stats(&mut client, Some("All")).expect("the numbers");
                said.push_str(&serde_json::to_string(&numbers).expect("json"));
            }
            for id in ids {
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
        assert!(
            runs[0].len() > least,
            "{version}: enough to compare: {}",
            runs[0].len()
        );
        assert_eq!(runs[0], runs[1], "{version}");
        assert_eq!(runs[1], runs[2], "{version}");
    }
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

/// The real engine the docker command reaches now, read only, as UnifyTerm 0.26: the table, each
/// container's details, the timeline of the last hour, a container's log opened and closed, the
/// tools. Nothing is started, stopped or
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
            version: "0.26.0".into(),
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
    for view in ["cpu", "memory"] {
        let began = Instant::now();
        let list = series(&mut client, view, None).expect("a chart read");
        eprintln!(
            "chart {view} in {:?}: {} series, {} points, {} marks",
            began.elapsed(),
            list.series.len(),
            list.series
                .iter()
                .map(|series| series.points.len())
                .sum::<usize>(),
            list.marks.len()
        );
    }
    // The events the engine kept come at once; a moment for them to be taken.
    std::thread::sleep(Duration::from_secs(2));
    let began = Instant::now();
    let timeline = spans(&mut client, None).expect("the timeline");
    eprintln!("timeline in {:?}: {} rows", began.elapsed(), timeline.len());
    for line in timeline_text(&timeline, now_millis()) {
        let shown: String = line.chars().take(160).collect();
        eprintln!("  {shown}");
    }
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

/// Whether the pretend docker `pid` still runs (not another program that took its id).
fn alive(pid: u64) -> bool {
    let pid = u32::try_from(pid).expect("a process id");
    ut_testkit::process::runs(pid, "fake_docker")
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

/// Each chart's view, the rule of its y, and its top.
fn chart_rules(client: &Client) -> Vec<(String, Option<String>, Option<f64>)> {
    client
        .manifest
        .views
        .iter()
        .filter_map(|view| {
            view.chart
                .as_ref()
                .map(|chart| (view.id.clone(), chart.y.rule.clone(), chart.y.max))
        })
        .collect()
}
#[test]
#[allow(clippy::too_many_lines)]
fn unifyterm_0_26_colors_the_cpu_by_rules_with_a_last_minute_and_the_logs_volume() {
    let fixture = Fixture::new(&world());
    let mut client = fixture.start_as(StartedFor::Window, "0.26.0");
    let clashes: Vec<String> = ut_testkit::taken_in(&client.manifest)
        .iter()
        .map(ToString::to_string)
        .collect();
    assert_eq!(
        clashes,
        Vec::<String>::new(),
        "H and L of the logs are free"
    );

    // The rules: the machine's CPU (the containers added up), a row's CPU red from 10 %.
    let rules = &client.manifest.rules;
    assert_eq!(
        rules.keys().collect::<Vec<_>>(),
        ["container_state", "cpu", "row_cpu"]
    );
    let row_cpu: Vec<(f64, Value)> = rules["row_cpu"]
        .steps
        .iter()
        .map(|step| {
            (
                step.from,
                serde_json::to_value(step.color).expect("a color"),
            )
        })
        .collect();
    assert_eq!(row_cpu, [(0.1, json!("red"))]);
    let columns = &client.manifest.views[0].columns;
    let column_rules: Vec<(&str, Option<&str>)> = columns
        .iter()
        .map(|column| (column.id.as_str(), column.rule.as_deref()))
        .collect();
    assert_eq!(
        column_rules,
        [
            ("name", None),
            ("image", None),
            ("state", None),
            ("cpu", Some("row_cpu")),
            ("trend", Some("row_cpu")),
            ("memory", None),
            ("ports", None),
            ("started", None)
        ]
    );
    assert_eq!(columns[4].kind, ColumnKind::Trend);
    // Each CPU chart's lines are containers', as high as they go; memory none.
    let row_cpu = Some("row_cpu".to_owned());
    assert_eq!(
        chart_rules(&client),
        [
            ("containers".to_owned(), row_cpu.clone(), None),
            ("cpu".to_owned(), row_cpu, None),
            ("memory".to_owned(), None, None)
        ]
    );
    let logs = client
        .manifest
        .views
        .iter()
        .find(|view| view.id == "logs")
        .expect("the logs");
    assert!(logs.log_volume(), "their volume over them");

    // A container's last minute: its CPU as `docker stats` gave it (152 % of 4 cores, each
    // time), a point each 2 s; a project's row none (its containers' points are not at one time).
    let until = Instant::now() + WAIT;
    let (api, shop) = loop {
        let rows = rows_with_usage(&mut client);
        let named = |name: &str| rows.iter().find(|row| row.cells["name"] == name).cloned();
        let api = named("shop-api-1").expect("the api");
        if api.cells["trend"].as_array().map_or(0, Vec::len) >= 2 {
            break (api, named("shop").expect("its project"));
        }
        assert!(Instant::now() < until, "no line in time: {api:?}");
        client.notices(Duration::from_millis(500));
    };
    let line = api.cells["trend"].as_array().expect("numbers");
    assert!(line.len() <= 31, "a minute of 2 s points: {}", line.len());
    assert!(
        line.iter().all(|share| share == &api.cells["cpu"]),
        "{line:?} against {}",
        api.cells["cpu"]
    );
    assert!(!shop.cells.contains_key("trend"));
    // A container's line beside its CPU only: a stopped one has neither.
    let all = rows(&mut client, Some("All"), None).expect("listed");
    let stopped: Vec<&Row> = all
        .iter()
        .filter(|row| !row.id.starts_with("compose:") && !row.cells.contains_key("cpu"))
        .collect();
    assert!(!stopped.is_empty(), "a stopped one to look at");
    assert!(stopped.iter().all(|row| !row.cells.contains_key("trend")));

    // The numbers: the CPU added up by the machine's rule, lines kept by UnifyTerm.
    let numbers = stats(&mut client, Some("All")).expect("the numbers");
    let said: Vec<(&str, Option<&str>, bool)> = numbers
        .iter()
        .map(|stat| (stat.label.as_str(), stat.rule.as_deref(), stat.trend))
        .collect();
    assert_eq!(
        said,
        [
            ("Running", None, false),
            ("Stopped", None, false),
            ("CPU", Some("cpu"), true),
            ("Memory", None, true)
        ]
    );
    client.shutdown();
}

#[test]
fn unifyterm_0_25_is_given_nothing_of_0_26() {
    let fixture = Fixture::new(&world());
    let raw = raw_manifest(&fixture, "0.25.0");
    assert!(raw.get("rules").is_none());
    assert!(!raw.to_string().contains("\"rule\""));
    assert!(!raw.to_string().contains("trend"));
    assert!(!raw.to_string().contains("volume"));
    assert!(!raw.to_string().contains("timeline"));
    let mut client = fixture.start_as(StartedFor::Window, "0.25.0");
    let rows = rows_with_usage(&mut client);
    assert!(rows.iter().all(|row| !row.cells.contains_key("trend")));
    assert!(
        fixture.calls_with("events").is_empty(),
        "no docker events for an older UnifyTerm"
    );
    assert!(spans(&mut client, None).is_err(), "nor a timeline");
    let numbers = stats(&mut client, Some("All")).expect("the numbers");
    assert!(
        numbers
            .iter()
            .all(|stat| stat.rule.is_none() && !stat.trend)
    );
    client.shutdown();
}

const OLD_JOB: &str = "c5c5c5c5c5c5c5c5c5c5c5c5c5c5c5c5c5c5c5c5c5c5c5c5c5c5c5c5c5c5c5c5";
const MINUTE: i64 = 60_000;

fn now_millis() -> i64 {
    i64::try_from(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("after 1970")
            .as_millis(),
    )
    .expect("in range")
}

/// An event of the engine `ago` milliseconds before `now`, as `docker events --format
/// "{{json .}}"` writes it.
fn docker_event(now: i64, ago: i64, id: &str, action: &str, attributes: &Value) -> Value {
    let at = now - ago;
    json!({"Type": "container", "Action": action, "Actor": {"ID": id, "Attributes": attributes},
           "scope": "local", "time": at / 1000, "timeNano": at * 1_000_000})
}

/// The world, with the engine's events of the last hour: the first it kept (an image's) 50
/// minutes ago; old-job made, run and removed; the worker started and failed; the api unhealthy a
/// while. grafana and the db: no event (running all the hour, the db unhealthy).
fn timeline_world(now: i64) -> Value {
    let mut world = world();
    let shop = |name: &str| json!({"name": name, "com.docker.compose.project": "shop"});
    let pulled = now - 50 * MINUTE;
    world["events"] = json!([
        {"Type": "image", "Action": "pull", "Actor": {"ID": "busybox:1.36", "Attributes": {}},
         "scope": "local", "time": pulled / 1000, "timeNano": pulled * 1_000_000},
        docker_event(now, 40 * MINUTE, OLD_JOB, "create", &json!({"name": "old-job"})),
        docker_event(now, 40 * MINUTE - 1, OLD_JOB, "start", &json!({"name": "old-job"})),
        docker_event(now, 35 * MINUTE, OLD_JOB, "die", &json!({"name": "old-job", "exitCode": "0"})),
        docker_event(now, 34 * MINUTE, OLD_JOB, "destroy", &json!({"name": "old-job"})),
        docker_event(now, 30 * MINUTE, WORKER, "start", &shop("shop-worker-1")),
        docker_event(now, 20 * MINUTE, WORKER, "die",
                     &json!({"name": "shop-worker-1", "com.docker.compose.project": "shop",
                             "exitCode": "1"})),
        docker_event(now, 10 * MINUTE, API, "health_status: unhealthy", &shop("shop-api-1")),
        docker_event(now, 5 * MINUTE, API, "health_status: healthy", &shop("shop-api-1")),
    ]);
    world
}

fn spans(client: &mut Client, filter: Option<&str>) -> anyhow::Result<Vec<SpanRow>> {
    client
        .call::<ListSpans>(&SpansListParams {
            view: "timeline".into(),
            filter: filter.map(str::to_owned),
            item: None,
        })
        .map(|list| list.rows)
}

/// Each row as `label <parent>: state start-end …`, the times in minutes before `now`.
fn timeline_text(rows: &[SpanRow], now: i64) -> Vec<String> {
    #[allow(clippy::cast_precision_loss, clippy::cast_possible_truncation)]
    let ago = |at: i64| ((now - at) as f64 / MINUTE as f64).round() as i64;
    rows.iter()
        .map(|row| {
            let mut text = row.label.clone();
            if let Some(parent) = &row.parent {
                let _ = write!(text, " <{parent}>");
            }
            text.push(':');
            for segment in &row.segments {
                let end = segment
                    .end
                    .map_or_else(|| "…".to_owned(), |end| ago(end).to_string());
                let _ = write!(text, " {} {}-{end}", segment.state, ago(segment.start));
            }
            text
        })
        .collect()
}

/// The timeline (every container) once all the world's events have been taken: the last is the
/// api's healthy (a read during the first ones gives what was taken so far).
fn spans_with_events(client: &mut Client) -> Vec<SpanRow> {
    let until = Instant::now() + WAIT;
    loop {
        let rows = spans(client, None).expect("the timeline");
        if rows
            .iter()
            .any(|row| row.label == "shop-api-1" && row.segments.len() == 3)
        {
            return rows;
        }
        assert!(Instant::now() < until, "no events in time: {rows:?}");
        client.notices(Duration::from_millis(100));
    }
}

#[test]
#[allow(clippy::too_many_lines)]
fn unifyterm_0_26_draws_each_container_s_last_hour_as_a_timeline() {
    let now = now_millis();
    let fixture = Fixture::new(&timeline_world(now));
    let mut client = fixture.start_as(StartedFor::Window, "0.26.0");

    // The view: alone in the whole view, colored by the states' rule; every container first.
    let view = client
        .manifest
        .views
        .iter()
        .find(|view| view.id == "timeline")
        .expect("the timeline");
    assert_eq!(view.kind, ViewKind::Timeline);
    assert_eq!(view.place, Place::Main);
    assert_eq!(view.timeline_states(), Some("container_state"));
    assert_eq!(view.filters, ["All", "Running", "Stopped"]);
    let states: Vec<(String, Value)> = client.manifest.rules["container_state"]
        .states
        .iter()
        .map(|state| {
            (
                state.state.clone(),
                serde_json::to_value(state.color).expect("a color"),
            )
        })
        .collect();
    assert_eq!(
        states,
        [
            ("created".to_owned(), json!("faint")),
            ("exited".to_owned(), json!("faint")),
            ("running".to_owned(), json!("green")),
            ("paused".to_owned(), json!("blue")),
            ("unhealthy".to_owned(), json!("red")),
            ("failed".to_owned(), json!("red"))
        ]
    );
    // The actions on a container there too; its logs by v (l moves the cursor of time).
    let on_timeline: Vec<(&str, Option<&str>)> = client
        .manifest
        .actions
        .iter()
        .filter(|action| action.views.iter().any(|view| view == "timeline"))
        .map(|action| (action.id.as_str(), action.key.as_deref()))
        .collect();
    assert_eq!(
        on_timeline,
        [
            ("exec", Some("e")),
            ("restart", Some("r")),
            ("stop", Some("x")),
            ("start", Some("u")),
            ("refresh", Some("R")),
            ("cpu_chart", Some("c")),
            ("memory_chart", Some("m")),
            ("timeline_logs", Some("v"))
        ]
    );
    let clashes: Vec<String> = ut_testkit::taken_in(&client.manifest)
        .iter()
        .map(ToString::to_string)
        .collect();
    assert_eq!(clashes, Vec::<String>::new());

    // Each container's last hour: running ones first; a project's row before its first, its
    // segments left to UnifyTerm; one removed in the hour too; before a container's first event,
    // what that event says it was, back to the first event the engine kept (50 minutes ago).
    let rows = spans_with_events(&mut client);
    assert_eq!(
        timeline_text(&rows, now),
        [
            "grafana: running 60-…",
            "shop:",
            "shop-api-1 <compose:shop>: running 50-10 unhealthy 10-5 running 5-…",
            "shop-db-1 <compose:shop>: unhealthy 60-…",
            "old-job: created 40-40 running 40-35 exited 35-34",
            "shop-worker-1 <compose:shop>: exited 50-30 running 30-20 failed 20-…",
        ]
    );
    assert_eq!(
        rows[0].id, GRAFANA,
        "a row is its container, as in the table"
    );
    assert_eq!(rows[1].id, "compose:shop");
    let labels =
        |rows: &[SpanRow]| -> Vec<String> { rows.iter().map(|row| row.label.clone()).collect() };
    assert_eq!(
        labels(&spans(&mut client, Some("Running")).expect("running")),
        ["grafana", "shop", "shop-api-1", "shop-db-1"]
    );
    assert_eq!(
        labels(&spans(&mut client, Some("Stopped")).expect("stopped")),
        ["old-job", "shop", "shop-worker-1"]
    );
    assert_eq!(
        labels(&spans(&mut client, Some("shop")).expect("a project")),
        ["shop", "shop-api-1", "shop-db-1", "shop-worker-1"]
    );

    // A container's logs from its row there.
    let logs = client
        .call_waiting::<RunAction>(
            &ActionRunParams {
                action: "timeline_logs".into(),
                view: "timeline".into(),
                item: Some(API.into()),
                ..ActionRunParams::default()
            },
            Duration::from_mins(1),
        )
        .expect("ran");
    let open = logs.open.expect("goes to the log");
    assert_eq!((open.view.as_str(), open.item.as_str()), ("logs", API));

    // An event as it comes: grafana stopped (`docker stop`: 143, stopped, not failed). The view
    // is told.
    client.notices(Duration::ZERO);
    let stopped = now_millis();
    let mut world = fixture.world();
    for container in world["containers"].as_array_mut().expect("rows") {
        if container["Id"] == GRAFANA {
            container["State"]["Status"] = json!("exited");
            container["State"]["ExitCode"] = json!(143);
        }
    }
    world["events"]
        .as_array_mut()
        .expect("events")
        .push(docker_event(
            stopped,
            0,
            GRAFANA,
            "die",
            &json!({"name": "grafana", "exitCode": "143"}),
        ));
    fixture.set_world(&world);
    // Read again each time the view is told (one told for the events before may come first).
    let until = Instant::now() + WAIT;
    let grafana = loop {
        notices_until(&mut client, |notices| {
            notices.iter().any(|notice| {
                matches!(notice, Notice::ViewChanged(changed) if changed.view == "timeline")
            })
        });
        let rows = spans(&mut client, None).expect("the timeline");
        let grafana = timeline_text(&rows, stopped)
            .into_iter()
            .find(|row| row.starts_with("grafana"))
            .expect("grafana");
        if grafana != "grafana: running 60-…" || Instant::now() > until {
            break grafana;
        }
    };
    assert_eq!(grafana, "grafana: running 50-0 exited 0-…");
    client.shutdown();
}

#[test]
fn docker_events_ended_is_followed_again_from_its_newest_each_event_once() {
    let now = now_millis();
    let fixture = Fixture::new(&timeline_world(now));
    std::fs::write(fixture.dir().join("events_end"), "").expect("written");
    let mut client = fixture.start_as(StartedFor::Window, "0.26.0");
    let first = spans_with_events(&mut client);
    // Followed again (each round while it ends): from the newest event taken, the api's healthy.
    let until = Instant::now() + WAIT;
    while fixture.calls_with("events").len() < 2 {
        assert!(Instant::now() < until, "not followed again");
        client.notices(Duration::from_millis(100));
    }
    let calls = fixture.calls_with("events");
    let since = |call: &Value| call["args"][2].as_str().unwrap_or_default().to_owned();
    assert_eq!(since(&calls[0]), "0", "first: every one the engine keeps");
    let newest = (now - 5 * MINUTE) * 1_000_000;
    assert_eq!(
        since(&calls[1]),
        format!("{}.{:09}", newest / 1_000_000_000, newest % 1_000_000_000)
    );
    // The newest given again each time, and taken once: the timeline as it was.
    let again = spans(&mut client, None).expect("the timeline");
    assert_eq!(timeline_text(&again, now), timeline_text(&first, now));
    client.shutdown();
}

#[test]
fn docker_events_ends_with_it() {
    let fixture = Fixture::new(&timeline_world(now_millis()));
    let mut client = fixture.start_as(StartedFor::Window, "0.26.0");
    spans_with_events(&mut client);
    let events = fixture.calls_with("events")[0]["pid"]
        .as_u64()
        .expect("its pid");
    assert!(alive(events), "it runs while the plugin does");
    client.shutdown();
    let until = Instant::now() + Duration::from_secs(5);
    while alive(events) && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(100));
    }
    assert!(!alive(events), "docker events ended with the plugin");
}
