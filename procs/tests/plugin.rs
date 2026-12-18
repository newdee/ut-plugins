//! The plugin as UnifyTerm 0.15 and 0.16 run it, against this machine's real processes: the tests start
//! processes of their own (`examples/spin.rs`), find them in the table, and end them.

use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use unifyterm_plugin::client::Client;
use unifyterm_plugin::host::Host;
use unifyterm_plugin::manifest::{ChartKind, ColumnKind, Place, ViewKind, YKind};
use unifyterm_plugin::types::{
    ActionRunParams, HostInfo, InitializeParams, ItemsListParams, Row, RowGetParams, SeriesList,
    SeriesListParams, StartedFor, Stat, StatsGetParams, Tone, ToolCallParams,
};
use unifyterm_plugin::wire::{CallTool, GetRow, GetStats, ListRows, ListSeries, Notice, RunAction};

const WAIT: Duration = Duration::from_secs(20);

fn spin_program() -> PathBuf {
    Path::new(env!("CARGO_BIN_EXE_unifyterm-procs"))
        .parent()
        .expect("its folder")
        .join("examples")
        .join(format!("spin{}", std::env::consts::EXE_SUFFIX))
}

/// A process of the test's own, ended when the test ends.
struct Spin(Child);

impl Spin {
    fn start(how: &str, mark: &str) -> Self {
        Self(
            Command::new(spin_program())
                .args([how, "60", mark])
                .spawn()
                .expect("spin started"),
        )
    }

    fn pid(&self) -> u32 {
        self.0.id()
    }

    /// It has ended, within the wait.
    fn ended(&mut self) -> bool {
        let until = Instant::now() + WAIT;
        while Instant::now() < until {
            if self.0.try_wait().expect("looked at").is_some() {
                return true;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        false
    }
}

impl Drop for Spin {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn start(started_for: StartedFor) -> Client {
    start_as(started_for, "0.15.0")
}

/// Started by UnifyTerm `version` (0.16 draws charts).
fn start_as(started_for: StartedFor, version: &str) -> Client {
    let folder = tempfile::tempdir().expect("a folder");
    let params = InitializeParams {
        protocol: unifyterm_plugin::PROTOCOL,
        host: HostInfo {
            name: "UnifyTerm".into(),
            version: version.into(),
            os: std::env::consts::OS.into(),
        },
        data_dir: folder.path().join("data"),
        settings: json!({"refresh_seconds": 2}),
        proxy: None,
        locale: "en".into(),
        started_for,
    };
    let (client, left_out) = Client::start(
        &[env!("CARGO_BIN_EXE_unifyterm-procs").to_owned()],
        &params,
        Host::new("procs", None),
    )
    .expect("started");
    assert!(
        left_out.is_empty(),
        "UnifyTerm leaves nothing out: {left_out:?}"
    );
    client
}

fn rows(client: &mut Client, filter: Option<&str>, query: Option<&str>) -> Vec<Row> {
    client
        .call::<ListRows>(&ItemsListParams {
            view: "processes".into(),
            filter: filter.map(str::to_owned),
            query: query.map(str::to_owned),
            cursor: None,
        })
        .expect("listed")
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

/// The counts beside `view`'s filters, with `query`.
fn counts(client: &mut Client, view: &str, query: Option<&str>) -> Value {
    client
        .call::<RowsAsSent>(&ItemsListParams {
            view: view.into(),
            filter: None,
            query: query.map(str::to_owned),
            cursor: None,
        })
        .expect("listed")["counts"]
        .clone()
}

/// Each filter's count, with `query`, is the number of rows that filter gives with it: read
/// from one sample (the counts the same before and after the rows; the machine changes between
/// samples, so a change reads again).
fn assert_counts_are_rows(client: &mut Client, view: &str, filters: &[&str], query: Option<&str>) {
    for _ in 0..5 {
        let before = counts(client, view, query);
        let given: Vec<usize> = filters
            .iter()
            .map(|filter| rows_in(client, view, Some(filter), query).len())
            .collect();
        if counts(client, view, query) != before {
            continue;
        }
        let counted: Vec<u64> = filters
            .iter()
            .map(|filter| before[*filter].as_u64().unwrap_or(u64::MAX))
            .collect();
        let given: Vec<u64> = given.into_iter().map(|n| n as u64).collect();
        assert_eq!(counted, given, "{view} {query:?}: {before}");
        assert_eq!(
            before.as_object().map(serde_json::Map::len),
            Some(filters.len())
        );
        return;
    }
    panic!("{view}: the sample changed between each try");
}

/// The row of a process, once it is in the table.
fn row_of(client: &mut Client, pid: u32) -> Row {
    let until = Instant::now() + WAIT;
    loop {
        if let Some(row) = rows(client, Some("All"), None)
            .into_iter()
            .find(|row| row.cells["pid"] == pid)
        {
            return row;
        }
        assert!(Instant::now() < until, "process {pid} not in the table");
        client.notices(Duration::from_millis(300));
    }
}

fn act(client: &mut Client, action: &str, items: &[String]) -> anyhow::Result<Option<String>> {
    client
        .call::<RunAction>(&ActionRunParams {
            action: action.into(),
            view: "processes".into(),
            item: items.first().cloned(),
            items: Some(items.to_vec()),
            ..ActionRunParams::default()
        })
        .map(|done| done.note)
}

fn series(client: &mut Client, view: &str, item: Option<&str>) -> SeriesList {
    client
        .call::<ListSeries>(&SeriesListParams {
            view: view.into(),
            item: item.map(str::to_owned),
            ..SeriesListParams::default()
        })
        .expect("listed")
}

/// The `chart/points` told of `view` within `wait`: each series id with its points' times.
/// The longest the chart's points are waited for: a busy machine samples late.
const TOLD_WITHIN: Duration = Duration::from_secs(20);

/// The points told of `view` until `enough` of them came (or [`TOLD_WITHIN`] passed).
fn points_told(
    client: &mut Client,
    view: &str,
    enough: impl Fn(&[(String, Vec<f64>)]) -> bool,
) -> Vec<(String, Vec<f64>)> {
    let until = Instant::now() + TOLD_WITHIN;
    let mut told = Vec::new();
    while Instant::now() < until && !enough(&told) {
        for notice in client.notices(Duration::from_millis(300)) {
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
fn unifyterm_0_23_draws_the_machine_and_the_process_at_the_cursor_below_the_table() {
    use unifyterm_plugin::manifest::{Component, Follows, Tree};
    let busy = Spin::start("busy", "ut-procs-test-below");
    let other = Spin::start("sleep", "ut-procs-test-below-other");
    let mut client = start_as(StartedFor::Window, "0.23.0");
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
            Component::Table { tree: Tree::Flat },
            Component::Detail,
            Component::Chart {
                follows: Follows::Row
            }
        ]
    );
    assert_eq!(view.chart_below(), Some(Follows::Row));
    let chart = view.chart.as_ref().expect("its chart");
    assert_eq!((chart.kind, chart.y.kind), (ChartKind::Line, YKind::Share));
    assert_eq!(
        view.place,
        Place::Side,
        "the side column draws its rows only"
    );

    // The row at the cursor: its process before the machine, listed at once.
    let row = row_of(&mut client, busy.pid());
    let first = series(&mut client, "processes", Some(&row.id));
    let ids: Vec<&str> = first.series.iter().map(|s| s.id.as_str()).collect();
    assert_eq!(ids, [row.id.as_str(), "machine"]);
    let last = first
        .series
        .iter()
        .flat_map(|s| s.points.iter().map(|p| p[0]))
        .fold(f64::MIN, f64::max);
    client.notices(Duration::ZERO);
    let told = points_told(&mut client, "processes", |told| {
        told.iter().any(|(id, _)| *id == row.id) && told.iter().any(|(id, _)| id == "machine")
    });
    let of = |id: &str| -> Vec<f64> {
        told.iter()
            .filter(|(told_id, _)| told_id == id)
            .flat_map(|(_, times)| times.clone())
            .collect()
    };
    assert!(
        !of(&row.id).is_empty() && !of("machine").is_empty(),
        "both told: {told:?}"
    );
    for id in [row.id.as_str(), "machine"] {
        let times = of(id);
        assert!(
            times.iter().all(|t| *t > last),
            "{id}: none it had: {times:?} after {last}"
        );
        assert!(
            times.windows(2).all(|p| p[1] > p[0]),
            "{id}: each once: {times:?}"
        );
    }

    // The cursor moves: the other process now, the first told no more.
    let moved = row_of(&mut client, other.pid());
    let second = series(&mut client, "processes", Some(&moved.id));
    assert_eq!(second.series[0].id, moved.id);
    client.notices(Duration::ZERO);
    let told = points_told(&mut client, "processes", |told| {
        told.iter().any(|(id, _)| *id == moved.id)
    });
    assert!(
        told.iter().all(|(id, _)| *id != row.id),
        "the row left is told no more: {told:?}"
    );
    assert!(told.iter().any(|(id, _)| *id == moved.id), "{told:?}");
    client.shutdown();

    // UnifyTerm 0.22: the table alone, as before.
    let client = start_as(StartedFor::Window, "0.22.0");
    assert_eq!(client.manifest.views[0].components, Vec::new());
    assert_eq!(client.manifest.views[0].chart_below(), None);
    client.shutdown();
}

#[test]
#[allow(clippy::too_many_lines)]
fn unifyterm_0_16_charts_the_machine_and_a_process_beside_it() {
    let busy = Spin::start("busy", "ut-procs-test-chart");
    let mut client = start_as(StartedFor::Window, "0.16.0");
    let manifest = client.manifest.clone();
    let clashes: Vec<String> = ut_testkit::taken_in(&manifest)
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
    let chart = cpu.chart.as_ref().expect("what it draws");
    assert_eq!(
        (cpu.kind, cpu.place),
        (ViewKind::Chart, Place::Side),
        "in the side column"
    );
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
    assert_eq!(memory.place, Place::Main);
    assert_eq!(
        memory.chart.as_ref().map(|chart| chart.y.kind),
        Some(YKind::Bytes)
    );
    let charts: Vec<&str> = manifest
        .views
        .iter()
        .filter(|view| view.kind == ViewKind::Chart)
        .map(|view| view.id.as_str())
        .collect();
    assert_eq!(charts, ["cpu", "memory", "network", "disk"]);
    for id in ["network", "disk"] {
        let view = manifest
            .views
            .iter()
            .find(|view| view.id == id)
            .expect("a chart");
        let chart = view.chart.as_ref().expect("what it draws");
        assert_eq!(
            (
                view.place,
                chart.kind,
                chart.y.kind,
                chart.y.title.as_str(),
                chart.y.min
            ),
            (
                Place::Main,
                ChartKind::Line,
                YKind::Bytes,
                "A second",
                Some(0.0)
            ),
            "{id}: bytes a second, from 0"
        );
    }
    let keys: Vec<(&str, Option<&str>)> = manifest
        .actions
        .iter()
        .map(|action| (action.id.as_str(), action.key.as_deref()))
        .collect();
    assert_eq!(
        keys,
        [
            ("end", Some("x")),
            ("force", Some("X")),
            ("cpu_chart", Some("c")),
            ("memory_chart", Some("m"))
        ]
    );
    for action in &manifest.actions {
        let tables: &[&str] = if action.id.ends_with("_chart") {
            &["processes"]
        } else {
            &["processes", "connections", "listening"]
        };
        assert_eq!(
            action.views, tables,
            "{}: only on the tables, not the charts",
            action.id
        );
    }

    // The machine's CPU, a point a sample (every 2 s here).
    let until = Instant::now() + WAIT;
    let machine = loop {
        let list = series(&mut client, "cpu", None);
        if list
            .series
            .first()
            .is_some_and(|series| series.points.len() >= 2)
        {
            break list;
        }
        assert!(Instant::now() < until, "too few points in time: {list:?}");
        client.notices(Duration::from_millis(300));
    };
    assert_eq!(machine.series.len(), 1, "the machine's only");
    assert_eq!(
        (
            machine.series[0].id.as_str(),
            machine.series[0].title.as_str()
        ),
        ("machine", "This machine")
    );
    let points = &machine.series[0].points;
    assert!(
        points
            .windows(2)
            .all(|pair| pair[1][0] - pair[0][0] >= 1000.0),
        "a sample apart: {points:?}"
    );
    assert!(points.iter().all(|point| (0.0..=1.0).contains(&point[1])));

    // A process's chart from its row: its series before the machine's.
    let row = row_of(&mut client, busy.pid());
    let opened = client
        .call::<RunAction>(&ActionRunParams {
            action: "cpu_chart".into(),
            view: "processes".into(),
            item: Some(row.id.clone()),
            ..ActionRunParams::default()
        })
        .expect("opened");
    assert_eq!(
        opened.open.map(|open| (open.view, open.item)),
        Some(("cpu".into(), row.id.clone()))
    );
    let until = Instant::now() + WAIT;
    let own = loop {
        let own = series(&mut client, "cpu", Some(&row.id));
        if own
            .series
            .first()
            .is_some_and(|series| series.points.iter().any(|point| point[1] > 0.0))
        {
            break own;
        }
        assert!(Instant::now() < until, "no CPU seen: {own:?}");
        client.notices(Duration::from_millis(300));
    };
    assert_eq!(own.series.len(), 2);
    assert_eq!(own.series[0].id, row.id);
    assert_eq!(
        own.series[0].title,
        format!(
            "{} ({})",
            row.cells["name"].as_str().expect("a name"),
            busy.pid()
        )
    );
    assert_eq!(own.series[1].id, "machine");
    assert_ne!(own.series[0].color, own.series[1].color);
    // What was told before that read's answer is kept by the client: not after it.
    client.notices(Duration::ZERO);
    let last = own.series[0].points.last().expect("a point")[0];
    let memory = series(&mut client, "memory", Some(&row.id));
    assert!(
        memory.series[0].points.iter().all(|point| point[1] > 0.0),
        "it uses memory"
    );

    // Opened, its new points are told with the machine's, each once.
    let until = Instant::now() + WAIT;
    let mut told: Vec<f64> = Vec::new();
    while told.len() < 2 {
        for notice in client.notices(Duration::from_millis(300)) {
            if let Notice::ChartPoints(points) = notice
                && points.view == "cpu"
            {
                assert_eq!(points.series[0].id, "machine");
                if let Some(its) = points.series.iter().find(|series| series.id == row.id) {
                    told.extend(its.points.iter().map(|point| point[0]));
                }
            }
        }
        assert!(Instant::now() < until, "not told in time: {told:?}");
    }
    assert!(
        told.iter().all(|time| *time > last),
        "none it had: {told:?} after {last}"
    );
    assert!(
        told.windows(2).all(|pair| pair[1] > pair[0]),
        "each once, in order: {told:?}"
    );

    // The network and the disks: the machine's two series each, bytes a second, and told after.
    for (view, ids) in [("network", ["down", "up"]), ("disk", ["read", "write"])] {
        let until = Instant::now() + WAIT;
        let answer = loop {
            let answer = series(&mut client, view, Some(&row.id));
            if answer.series.iter().all(|series| !series.points.is_empty()) {
                break answer;
            }
            assert!(
                Instant::now() < until,
                "{view}: no points in time: {answer:?}"
            );
            client.notices(Duration::from_millis(300));
        };
        let got: Vec<&str> = answer
            .series
            .iter()
            .map(|series| series.id.as_str())
            .collect();
        assert_eq!(got, ids, "{view}: the machine's two, no process's");
        assert_ne!(answer.series[0].color, answer.series[1].color);
        for series in &answer.series {
            assert!(
                series
                    .points
                    .iter()
                    .all(|point| point[1].is_finite() && point[1] >= 0.0),
                "{view}: {series:?}"
            );
        }
        client.notices(Duration::ZERO);
        let last = answer.series[0].points.last().expect("a point")[0];
        let until = Instant::now() + WAIT;
        'told: loop {
            for notice in client.notices(Duration::from_millis(300)) {
                if let Notice::ChartPoints(points) = notice
                    && points.view == view
                {
                    let its = points.series.iter().find(|series| series.id == ids[0]);
                    assert!(
                        its.is_some_and(|its| its.points.iter().all(|point| point[0] > last)),
                        "{view}: only what is newer than {last}: {points:?}"
                    );
                    break 'told;
                }
            }
            assert!(Instant::now() < until, "{view}: not told in time");
        }
    }
    client.shutdown();
}
#[test]
#[allow(clippy::too_many_lines)]
fn the_processes_are_a_table_the_busiest_first() {
    let busy = Spin::start("busy", "ut-procs-test-busy");
    let idle = Spin::start("idle", "ut-procs-test-idle");
    let mut client = start(StartedFor::Window);
    let manifest = client.manifest.clone();
    let view = &manifest.views[0];
    let clashes: Vec<String> = ut_testkit::taken_in(&client.manifest)
        .iter()
        .map(ToString::to_string)
        .collect();
    assert_eq!(
        clashes,
        Vec::<String>::new(),
        "every action's key reaches it"
    );
    assert_eq!(
        (view.kind, view.place, view.refresh, view.details),
        (ViewKind::Table, Place::Side, Some(2), true)
    );
    let ids: Vec<&str> = manifest.views.iter().map(|view| view.id.as_str()).collect();
    assert_eq!(
        ids,
        ["processes", "connections", "listening"],
        "UnifyTerm 0.15 is offered no chart"
    );
    assert!(
        manifest
            .views
            .iter()
            .all(|view| view.kind == ViewKind::Table && view.components.is_empty()),
        "nor components (0.21)"
    );
    assert!(
        client
            .call::<ListSeries>(&SeriesListParams {
                view: "cpu".into(),
                ..SeriesListParams::default()
            })
            .is_err(),
        "nor answers a chart's read"
    );
    let kinds: Vec<ColumnKind> = view.columns.iter().map(|column| column.kind).collect();
    assert_eq!(
        kinds,
        [
            ColumnKind::Text,
            ColumnKind::Number,
            ColumnKind::Share,
            ColumnKind::Bytes,
            ColumnKind::Text,
            ColumnKind::Time,
            ColumnKind::Tag
        ]
    );
    assert!(
        manifest
            .actions
            .iter()
            .all(|action| action.many && action.confirm.is_some())
    );
    assert!(manifest.tools.iter().all(|tool| tool.read_only));
    let notices = {
        let until = Instant::now() + WAIT;
        let mut all = Vec::new();
        while !all
            .iter()
            .any(|n| matches!(n, Notice::Status(s) if s.tone == Tone::Fine))
        {
            assert!(Instant::now() < until, "no status: {all:?}");
            all.extend(client.notices(Duration::from_millis(200)));
        }
        all
    };
    let status = notices
        .iter()
        .find_map(|n| match n {
            Notice::Status(s) if s.tone == Tone::Fine => Some(s.text.clone()),
            _ => None,
        })
        .expect("a status");
    assert!(
        status.starts_with("CPU ")
            && status.contains(" GiB · ")
            && status.contains(" processes · ")
            && status.ends_with(" connections"),
        "{status}"
    );
    // A sample later (two readings of the network and the disks), their rates too.
    let until = Instant::now() + WAIT;
    let rated = 'rated: loop {
        for notice in client.notices(Duration::from_millis(200)) {
            if let Notice::Status(s) = notice
                && s.text.contains(" · ↓ ")
            {
                break 'rated s.text;
            }
        }
        assert!(Instant::now() < until, "no rates in the status");
    };
    let (_, after) = rated.split_once(" GiB · ↓ ").expect("after the memory");
    let parts: Vec<&str> = after.split(" · ").collect();
    assert!(
        parts.len() == 4
            && parts[0].contains("/s ↑ ")
            && parts[0].ends_with("/s")
            && parts[1].starts_with("disks read ")
            && parts[1].contains("/s written ")
            && parts[2].ends_with(" processes")
            && parts[3].ends_with(" connections"),
        "{rated}"
    );

    // A sample or two later, the busy one uses CPU and comes before the idle one.
    let until = Instant::now() + WAIT;
    let (busy_row, idle_row) = loop {
        let busy_row = row_of(&mut client, busy.pid());
        let idle_row = row_of(&mut client, idle.pid());
        if busy_row.cells["cpu"].as_f64().unwrap_or(0.0) > 0.0 {
            break (busy_row, idle_row);
        }
        assert!(Instant::now() < until, "no CPU seen: {busy_row:?}");
        client.notices(Duration::from_millis(500));
    };
    let all = rows(&mut client, Some("All"), None);
    let place = |pid: u32| {
        all.iter()
            .position(|row| row.cells["pid"] == pid)
            .expect("listed")
    };
    assert!(place(busy.pid()) < place(idle.pid()), "busiest first");
    assert!(busy_row.cells["memory"].as_u64().expect("bytes") > 0);
    assert!(busy_row.cells["started"].as_i64().expect("a time") > 1_700_000_000_000);
    assert!(
        busy_row.id.starts_with(&format!("{}:", busy.pid())),
        "pid and start: {}",
        busy_row.id
    );
    assert_eq!(
        idle_row.cells["cpu"].as_f64().map(|cpu| cpu < 0.05),
        Some(true)
    );
    let name = busy_row.cells["name"].as_str().expect("a name").to_owned();
    assert!(name.starts_with("spin"), "{name}");
    let busy_list = rows(&mut client, Some("Busy"), None);
    assert!(
        !busy_list.iter().any(|row| row.cells["pid"] == idle.pid()),
        "an idle process is not busy"
    );
    // Found with the processes above it that are the person's too (0.25's tree: see below).
    let mine = rows(&mut client, Some("Mine"), Some(&busy.pid().to_string()));
    assert!(
        mine.iter().any(|row| row.id == busy_row.id),
        "the test's own process is the person's"
    );
    let mut shown: Vec<&str> = mine.iter().map(|row| row.id.as_str()).collect();
    shown.sort_unstable();
    assert_eq!(
        shown,
        line_of(&mine, &busy_row.id),
        "anything more is the line above it"
    );
    // The counts beside the filters count the processes found, not the line above them. Busy
    // or not is the machine's (one spinning thread is a small share of many cores): as the
    // Busy filter's own rows say.
    for spin in [&busy, &idle] {
        let pid = spin.pid().to_string();
        let busy_rows = rows(&mut client, Some("Busy"), Some(&pid))
            .iter()
            .filter(|row| row.cells["pid"] == spin.pid())
            .count();
        assert_eq!(
            counts(&mut client, "processes", Some(&pid)),
            json!({"All": 1, "Mine": 1, "Busy": busy_rows}),
            "{pid}"
        );
    }
    assert_eq!(
        counts(
            &mut client,
            "processes",
            Some("surely-no-such-process-name")
        ),
        json!({"All": 0, "Mine": 0, "Busy": 0})
    );
    assert_eq!(
        rows(
            &mut client,
            Some("All"),
            Some("surely-no-such-process-name")
        )
        .len(),
        0
    );

    let details = client
        .call::<GetRow>(&RowGetParams {
            view: "processes".into(),
            id: busy_row.id.clone(),
        })
        .expect("details");
    assert!(
        details.text.contains("ut-procs-test-busy"),
        "the command line: {}",
        details.text
    );
    let path = details
        .fields
        .iter()
        .find(|f| f.label == "Path")
        .map(|f| f.value.clone())
        .unwrap_or_default();
    assert!(path.contains("spin"), "{path}");
    client.shutdown();
}

#[test]
fn the_marked_processes_are_ended_but_never_unifyterm() {
    let mut first = Spin::start("idle", "ut-procs-end-1");
    let mut second = Spin::start("idle", "ut-procs-end-2");
    let mut client = start(StartedFor::Window);
    let one = row_of(&mut client, first.pid()).id;
    let two = row_of(&mut client, second.pid()).id;
    assert_eq!(
        act(&mut client, "end", std::slice::from_ref(&one))
            .expect("ended")
            .as_deref(),
        Some("Ended (1)")
    );
    assert!(first.ended(), "asked to end, it ended");
    act(&mut client, "force", &[two]).expect("forced");
    assert!(second.ended(), "forced, it ended");
    let again = act(&mut client, "end", &[one]).expect_err("gone");
    assert!(
        format!("{again:#}").contains("that process is gone"),
        "{again:#}"
    );

    // The test runs UnifyTerm's side: it is above the plugin, and is not ended.
    let me = row_of(&mut client, std::process::id()).id;
    let refused = act(&mut client, "force", &[me]).expect_err("refused");
    assert!(
        format!("{refused:#}").contains("UnifyTerm itself"),
        "{refused:#}"
    );
    // Windows's System process (pid 4) cannot be ended by anyone: the system's refusal is said.
    if cfg!(windows) {
        let system = row_of(&mut client, 4).id;
        let refused = act(&mut client, "force", &[system]).expect_err("refused");
        assert!(
            format!("{refused:#}").contains("refused by the system"),
            "{refused:#}"
        );
    }
    // A pid given to a later process is not the one shown.
    let mut third = Spin::start("idle", "ut-procs-end-3");
    let real = row_of(&mut client, third.pid()).id;
    let (pid, start) = real.split_once(':').expect("pid:start");
    let stale = format!("{pid}:{}", start.parse::<u64>().expect("a time") - 5);
    assert!(act(&mut client, "end", &[stale]).is_err());
    assert!(!third.ended_soon(), "the real one goes on");
    client.shutdown();
}

#[test]
fn agents_read_the_busiest_without_command_lines() {
    let _busy = Spin::start("busy", "ut-procs-tool-secret-token");
    let mut client = start(StartedFor::Tools);
    let call = |client: &mut Client, arguments: Value| {
        let done = client
            .call::<CallTool>(&ToolCallParams {
                name: "top".into(),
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
    let (text, failed) = call(&mut client, json!({"limit": 5}));
    assert!(!failed, "{text}");
    assert_eq!(text.lines().count(), 5);
    assert!(
        text.lines()
            .all(|line| line.contains("cpu ") && line.contains("mem ")),
        "{text}"
    );
    let (all, _) = call(&mut client, json!({"limit": 50, "by": "memory"}));
    assert!(
        !all.contains("ut-procs-tool-secret-token"),
        "no command line given"
    );
    let (bad, failed) = call(&mut client, json!({"by": "name"}));
    assert!(failed && bad.contains("cpu or memory"));
    client.shutdown();
}

impl Spin {
    /// It ended within two seconds (it should not have).
    fn ended_soon(&mut self) -> bool {
        let until = Instant::now() + Duration::from_secs(2);
        while Instant::now() < until {
            if self.0.try_wait().expect("looked at").is_some() {
                return true;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        false
    }
}

/// Started for the web page: it says so, watches nothing (no notices while the window's run
/// tells its changes), shows a process started later once asked again, and ends it as the window
/// does.
#[test]
fn a_run_for_the_web_page_reads_when_asked_and_tells_nothing() {
    use ut_testkit::web::{WebRun, methods};
    let folder = tempfile::tempdir().expect("a folder");
    let program = Path::new(env!("CARGO_BIN_EXE_unifyterm-procs"));
    let settings = json!({"refresh_seconds": 2});
    let mut web = WebRun::start(program, &folder.path().join("data"), &settings);
    assert_eq!(web.manifest["startedFor"], "web");
    // Each process's pid and row id.
    let listed = |web: &mut WebRun| -> Vec<(u64, String)> {
        let answer = web
            .call("rows/list", &json!({"view": "processes", "filter": "All"}))
            .expect("listed");
        answer["rows"]
            .as_array()
            .expect("rows")
            .iter()
            .filter_map(|row| {
                Some((
                    row["cells"]["pid"].as_u64()?,
                    row["id"].as_str()?.to_owned(),
                ))
            })
            .collect()
    };
    assert!(!listed(&mut web).is_empty(), "processes read when asked");
    let mut spin = Spin::start("idle", "ut-procs-web");
    let pid = u64::from(spin.pid());
    let until = Instant::now() + WAIT;
    let item = loop {
        if let Some((_, id)) = listed(&mut web).into_iter().find(|(one, _)| *one == pid) {
            break id;
        }
        assert!(Instant::now() < until, "the later process never shown");
        std::thread::sleep(Duration::from_millis(500));
    };
    // The window's run tells what it watches within two refreshes; the web page's tells nothing.
    let mut window = WebRun::start_for(program, "window", &folder.path().join("w"), &settings);
    assert_eq!(
        window.manifest.get("startedFor"),
        None,
        "said to the web page only"
    );
    let window_told = methods(&window.notices(Duration::from_secs(5)));
    assert!(!window_told.is_empty(), "the window's run watches");
    assert_eq!(methods(&web.notices(Duration::ZERO)), Vec::<String>::new());
    // Ended from the web page as from the window.
    let done = web
        .call(
            "action/run",
            &json!({"action": "end", "view": "processes", "item": item, "items": [item]}),
        )
        .expect("ended");
    assert_eq!(done["note"], "Ended (1)");
    assert!(spin.ended(), "the process ended");
}

#[test]
fn a_run_for_tools_samples_again() {
    let mut client = start(StartedFor::Tools);
    let call = |client: &mut Client| {
        let done = client
            .call::<CallTool>(&ToolCallParams {
                name: "top".into(),
                arguments: json!({"limit": 50, "by": "cpu"}),
            })
            .expect("answered");
        done.content
            .iter()
            .map(|piece| piece.text.as_str())
            .collect::<String>()
    };
    let before = call(&mut client);
    let spin = Spin::start("busy", "ut-procs-later");
    std::thread::sleep(Duration::from_millis(2600));
    let until = Instant::now() + WAIT;
    loop {
        let after = call(&mut client);
        let found = after
            .lines()
            .any(|line| line.starts_with(&format!("{}  ", spin.pid())));
        if found {
            // By the line's start, as found: a pid is also part of a longer one.
            assert!(
                !before
                    .lines()
                    .any(|line| line.starts_with(&format!("{}  ", spin.pid())))
            );
            break;
        }
        assert!(
            Instant::now() < until,
            "the later process never shown: {after}"
        );
        std::thread::sleep(Duration::from_secs(1));
    }
    client.shutdown();
}

#[test]
fn odd_ids_and_every_process_listed_quickly() {
    let mut client = start(StartedFor::Window);
    for bad in ["", "abc", "1:2:3", "999999999:0"] {
        assert!(
            client
                .call::<GetRow>(&RowGetParams {
                    view: "processes".into(),
                    id: bad.into()
                })
                .is_err(),
            "{bad:?} taken"
        );
        assert!(
            act(&mut client, "end", &[bad.to_owned()]).is_err(),
            "{bad:?} ended"
        );
    }
    let nothing = client
        .call::<RunAction>(&ActionRunParams {
            action: "end".into(),
            view: "processes".into(),
            ..ActionRunParams::default()
        })
        .expect_err("nothing named");
    assert!(format!("{nothing:#}").contains("no item"));
    rows(&mut client, Some("All"), None);
    let began = Instant::now();
    let all = rows(&mut client, Some("All"), None);
    let took = began.elapsed();
    assert!(all.len() > 10, "{} processes", all.len());
    assert!(
        took < Duration::from_secs(2),
        "{} processes in {took:?}",
        all.len()
    );
    eprintln!("{} processes listed in {took:?}", all.len());
    client.shutdown();
}

/// The connection `spin` makes to `listener`, within the wait. A spin that ends first (it found no
/// port, or could not connect) fails the test with how it ended, instead of the test waiting for ever.
fn connection_from(
    listener: &std::net::TcpListener,
    spin: &mut Spin,
) -> (std::net::TcpStream, std::net::SocketAddr) {
    listener.set_nonblocking(true).expect("not blocking");
    let until = Instant::now() + WAIT;
    loop {
        match listener.accept() {
            Ok((stream, from)) => {
                stream.set_nonblocking(false).expect("blocking");
                return (stream, from);
            }
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {}
            Err(error) => panic!("accepting: {error}"),
        }
        if let Some(ended) = spin.0.try_wait().expect("looked at") {
            panic!("the spin ended before it connected: {ended}");
        }
        assert!(Instant::now() < until, "the spin did not connect in time");
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn rows_in(client: &mut Client, view: &str, filter: Option<&str>, query: Option<&str>) -> Vec<Row> {
    client
        .call::<ListRows>(&ItemsListParams {
            view: view.into(),
            filter: filter.map(str::to_owned),
            query: query.map(str::to_owned),
            cursor: None,
        })
        .expect("listed")
        .rows
}

/// The row of `view` with this id, once the plugin has sampled it.
fn socket_row(client: &mut Client, view: &str, id: &str) -> Row {
    let until = Instant::now() + WAIT;
    loop {
        if let Some(row) = rows_in(client, view, None, None)
            .into_iter()
            .find(|row| row.id == id)
        {
            return row;
        }
        assert!(Instant::now() < until, "{id} not in {view}");
        client.notices(Duration::from_millis(300));
    }
}

fn act_in(
    client: &mut Client,
    view: &str,
    action: &str,
    items: &[String],
) -> anyhow::Result<Option<String>> {
    client
        .call::<RunAction>(&ActionRunParams {
            action: action.into(),
            view: view.into(),
            item: items.first().cloned(),
            items: Some(items.to_vec()),
            ..ActionRunParams::default()
        })
        .map(|done| done.note)
}

fn field(details: &unifyterm_plugin::types::RowDetails, label: &str) -> String {
    details
        .fields
        .iter()
        .find(|field| field.label == label)
        .map(|field| field.value.clone())
        .unwrap_or_default()
}

fn ids(rows: &[Row]) -> Vec<&str> {
    rows.iter().map(|row| row.id.as_str()).collect()
}

#[test]
#[allow(clippy::too_many_lines)]
fn the_connections_and_the_listening_name_their_processes_and_end_them() {
    use unifyterm_plugin::manifest::{Component, Follows, Tree, ViewAgents};
    // The test is UnifyTerm's side: it listens, and a process of its own connects to it.
    let ours = std::net::TcpListener::bind("127.0.0.1:0").expect("a port");
    let ours_port = ours.local_addr().expect("its address").port();
    let mut spin = Spin(
        Command::new(spin_program())
            .args([
                "listen",
                "60",
                "ut-procs-net-secret",
                &ours_port.to_string(),
            ])
            .stdout(std::process::Stdio::piped())
            .spawn()
            .expect("spin started"),
    );
    // The port the spin found free and holds (TCP and UDP), said first on its output.
    let port: u16 = {
        use std::io::BufRead as _;
        let out = spin.0.stdout.take().expect("its output");
        let mut line = String::new();
        std::io::BufReader::new(out)
            .read_line(&mut line)
            .expect("read");
        line.trim()
            .strip_prefix("port ")
            .and_then(|port| port.parse().ok())
            .unwrap_or_else(|| panic!("the spin said {line:?}"))
    };
    let (accepted, spin_end) = connection_from(&ours, &mut spin);
    let spin_end = spin_end.port();
    let mut client = start_as(StartedFor::Window, "0.23.0");
    let clashes: Vec<String> = ut_testkit::taken_in(&client.manifest)
        .iter()
        .map(ToString::to_string)
        .collect();
    assert_eq!(clashes, Vec::<String>::new());

    // The views: two tables more, read by agents; the connections with a chart below.
    let manifest = client.manifest.clone();
    let view = |id: &str| {
        manifest
            .views
            .iter()
            .find(|view| view.id == id)
            .expect("a view")
    };
    let (connections, listening) = (view("connections"), view("listening"));
    assert_eq!(
        (
            view("processes").agents,
            connections.agents,
            listening.agents
        ),
        (ViewAgents::None, ViewAgents::Read, ViewAgents::Read),
        "never the processes: their details hold command lines"
    );
    assert_eq!(
        connections.components,
        [
            Component::Table { tree: Tree::No },
            Component::Detail,
            Component::Chart {
                follows: Follows::Row
            }
        ]
    );
    assert_eq!(
        listening.components,
        Vec::new(),
        "a table and its details, as before"
    );
    assert!(connections.details && listening.details);
    assert_eq!(
        connections.filters,
        ["All", "Established", "Mine", "Outside"]
    );
    assert_eq!(listening.filters, ["All", "TCP", "UDP", "Mine", "Open"]);
    let kinds = |view: &unifyterm_plugin::manifest::View| -> Vec<ColumnKind> {
        view.columns.iter().map(|column| column.kind).collect()
    };
    assert_eq!(
        kinds(connections),
        [
            ColumnKind::Text,
            ColumnKind::Number,
            ColumnKind::Text,
            ColumnKind::Text,
            ColumnKind::Tag,
            ColumnKind::Text
        ]
    );
    assert_eq!(
        kinds(listening),
        [
            ColumnKind::Text,
            ColumnKind::Number,
            ColumnKind::Text,
            ColumnKind::Text,
            ColumnKind::Number,
            ColumnKind::Text,
            ColumnKind::Tag
        ]
    );

    // The listening: the spin's TCP and UDP on its port, this test's TCP.
    let tcp = socket_row(&mut client, "listening", &format!("tcp:127.0.0.1:{port}"));
    let udp = socket_row(&mut client, "listening", &format!("udp:127.0.0.1:{port}"));
    let mine = socket_row(
        &mut client,
        "listening",
        &format!("tcp:127.0.0.1:{ours_port}"),
    );
    assert_eq!(tcp.cells["pid"], spin.pid());
    assert_eq!(udp.cells["pid"], spin.pid());
    assert_eq!(mine.cells["pid"], std::process::id());
    assert_eq!(
        (
            &tcp.cells["protocol"],
            &tcp.cells["address"],
            &tcp.cells["port"]
        ),
        (&json!("TCP"), &json!("127.0.0.1"), &json!(port))
    );
    assert_eq!(udp.cells["protocol"], "UDP");
    assert!(
        tcp.cells["process"]
            .as_str()
            .is_some_and(|name| name.starts_with("spin")),
        "{tcp:?}"
    );
    assert!(
        !tcp.cells.contains_key("reach"),
        "loopback is not open to other machines"
    );
    // Of the test's own sockets only: a search finds a part of any address, and another
    // program's socket may hold the same digits (`:14321` for 4321).
    let ours = [tcp.id.clone(), udp.id.clone()];
    let found = |client: &mut Client, filter: &str, query: &str| -> Vec<String> {
        rows_in(client, "listening", Some(filter), Some(query))
            .into_iter()
            .map(|row| row.id)
            .filter(|id| ours.contains(id))
            .collect()
    };
    let port_text = port.to_string();
    assert_eq!(
        found(&mut client, "All", &port_text),
        [tcp.id.clone(), udp.id.clone()],
        "by port, TCP first"
    );
    assert_eq!(
        found(&mut client, "TCP", &port_text),
        std::slice::from_ref(&tcp.id)
    );
    assert_eq!(
        found(&mut client, "UDP", &port_text),
        std::slice::from_ref(&udp.id)
    );
    assert_eq!(
        found(&mut client, "Mine", &port_text),
        [tcp.id.clone(), udp.id.clone()]
    );
    assert_eq!(found(&mut client, "Open", &port_text), Vec::<String>::new());
    assert_eq!(
        found(&mut client, "All", "surely-no-such-process"),
        Vec::<String>::new()
    );
    let listening = ["All", "TCP", "UDP", "Mine", "Open"];
    for query in [
        None,
        Some(port_text.as_str()),
        Some("surely-no-such-process"),
    ] {
        assert_counts_are_rows(&mut client, "listening", &listening, query);
    }

    // The connections: the spin's to the test, and the test's end of it.
    let theirs = format!("tcp:127.0.0.1:{spin_end}-127.0.0.1:{ours_port}");
    let ours_end = format!("tcp:127.0.0.1:{ours_port}-127.0.0.1:{spin_end}");
    let row = socket_row(&mut client, "connections", &theirs);
    assert_eq!(row.cells["pid"], spin.pid());
    assert_eq!(row.cells["state"]["text"], "ESTABLISHED");
    assert_eq!(row.cells["remote"], format!("127.0.0.1:{ours_port}"));
    assert_eq!(row.tone, None, "an open connection is not faint");
    assert_eq!(
        socket_row(&mut client, "connections", &ours_end).cells["pid"],
        std::process::id()
    );
    // The spin's rows only: its pid's digits may be in another connection's address too.
    let spin_pid = spin.pid().to_string();
    let spins = |client: &mut Client, filter: &str| -> Vec<Row> {
        rows_in(client, "connections", Some(filter), Some(&spin_pid))
            .into_iter()
            .filter(|row| row.cells["pid"] == spin.pid())
            .collect()
    };
    assert_eq!(
        ids(&spins(&mut client, "Established")),
        [theirs.as_str()],
        "found by its pid"
    );
    assert_eq!(
        ids(&spins(&mut client, "Outside")),
        Vec::<&str>::new(),
        "the machine speaking to itself is not outside"
    );
    let connections = ["All", "Established", "Mine", "Outside"];
    for query in [None, Some(spin_pid.as_str())] {
        assert_counts_are_rows(&mut client, "connections", &connections, query);
    }

    // Its details: the ends, the process, its path; never its command line.
    let details = client
        .call::<GetRow>(&RowGetParams {
            view: "connections".into(),
            id: theirs.clone(),
        })
        .expect("details");
    assert_eq!(
        details.title,
        format!("TCP 127.0.0.1:{spin_end} → 127.0.0.1:{ours_port}")
    );
    assert_eq!(field(&details, "State"), "ESTABLISHED");
    assert_eq!(field(&details, "Remote"), format!("127.0.0.1:{ours_port}"));
    assert!(
        field(&details, "Process").ends_with(&format!(" ({})", spin.pid())),
        "{details:?}"
    );
    assert!(field(&details, "Path").contains("spin"), "{details:?}");
    assert!(
        !format!("{details:?}").contains("ut-procs-net-secret"),
        "no command line: {details:?}"
    );
    let listen_details = client
        .call::<GetRow>(&RowGetParams {
            view: "listening".into(),
            id: tcp.id.clone(),
        })
        .expect("details");
    assert_eq!(field(&listen_details, "Reach"), "this machine only");
    assert_eq!(field(&listen_details, "Remote"), "", "none: not written");
    // The process's details count its sockets.
    let process = row_of(&mut client, spin.pid());
    let its = client
        .call::<GetRow>(&RowGetParams {
            view: "processes".into(),
            id: process.id.clone(),
        })
        .expect("details");
    assert_eq!(field(&its, "Sockets"), "3 (2 listening)");

    // The chart below a connection: its process's CPU before the machine's.
    let chart = series(&mut client, "connections", Some(&theirs));
    let series_ids: Vec<&str> = chart
        .series
        .iter()
        .map(|series| series.id.as_str())
        .collect();
    assert_eq!(series_ids, [process.id.as_str(), "machine"]);
    let alone = series(
        &mut client,
        "connections",
        Some("tcp:127.0.0.1:1-127.0.0.1:2"),
    );
    assert_eq!(
        alone.series.len(),
        1,
        "a socket not there: the machine's only"
    );

    // Ending from a socket ends its process; never the test's (UnifyTerm's side).
    let refused = act_in(
        &mut client,
        "listening",
        "force",
        std::slice::from_ref(&mine.id),
    )
    .expect_err("refused");
    assert!(
        format!("{refused:#}").contains("UnifyTerm itself"),
        "{refused:#}"
    );
    let gone = act_in(
        &mut client,
        "connections",
        "end",
        &["tcp:127.0.0.1:1-127.0.0.1:2".into()],
    )
    .expect_err("not there");
    assert!(
        format!("{gone:#}").contains("that socket is gone"),
        "{gone:#}"
    );
    assert_eq!(
        act_in(
            &mut client,
            "listening",
            "force",
            &[tcp.id.clone(), udp.id.clone()]
        )
        .expect("ended")
        .as_deref(),
        Some("Ended (1)"),
        "two sockets of one process: it is ended once"
    );
    assert!(spin.ended(), "its process ended");
    let until = Instant::now() + WAIT;
    while rows_in(&mut client, "listening", None, Some(&port_text))
        .iter()
        .any(|row| row.id == tcp.id)
    {
        assert!(Instant::now() < until, "its socket stays listed");
        client.notices(Duration::from_millis(300));
    }
    drop(accepted);
    client.shutdown();

    // UnifyTerm 0.21: the views, no agents (UnifyTerm makes their tool from 0.22).
    let client = start_as(StartedFor::Window, "0.21.0");
    assert!(
        client
            .manifest
            .views
            .iter()
            .all(|view| view.agents == ViewAgents::None)
    );
    client.shutdown();
}

#[test]
fn a_run_for_agents_lists_the_sockets() {
    let ours = std::net::TcpListener::bind("127.0.0.1:0").expect("a port");
    let port = ours.local_addr().expect("its address").port();
    let mut client = start_as(StartedFor::Tools, "0.22.0");
    let names: Vec<&str> = client
        .manifest
        .tools
        .iter()
        .map(|tool| tool.name.as_str())
        .collect();
    assert_eq!(names, ["top"], "its own tool, not named read");
    let id = format!("tcp:127.0.0.1:{port}");
    let row = socket_row(&mut client, "listening", &id);
    assert_eq!(row.cells["pid"], std::process::id());
    let details = client
        .call::<GetRow>(&RowGetParams {
            view: "listening".into(),
            id,
        })
        .expect("details");
    assert_eq!(field(&details, "Protocol"), "TCP");
    for bad in ["", "tcp:", "udp:999.1.1.1:5", "nonsense"] {
        for view in ["connections", "listening"] {
            let refused =
                act_in(&mut client, view, "force", &[bad.to_owned()]).expect_err("nothing ended");
            assert!(
                format!("{refused:#}").contains("that socket is gone"),
                "{view} {bad:?}: {refused:#}"
            );
        }
        assert!(
            client
                .call::<GetRow>(&RowGetParams {
                    view: "connections".into(),
                    id: bad.into()
                })
                .is_err(),
            "{bad:?}"
        );
    }
    client.shutdown();
}

/// The row `id` and the rows above it among `rows` (by `parent`, a loop ended), sorted.
fn line_of<'a>(rows: &'a [Row], id: &'a str) -> Vec<&'a str> {
    let by_id: std::collections::HashMap<&str, &Row> =
        rows.iter().map(|row| (row.id.as_str(), row)).collect();
    let mut line = vec![id];
    while let Some(parent) = by_id
        .get(line[line.len() - 1])
        .and_then(|row| row.parent.as_deref())
    {
        if !by_id.contains_key(parent) || line.contains(&parent) {
            break;
        }
        line.push(parent);
    }
    line.sort_unstable();
    line
}

/// `stats/get` of `view`.
fn stats(client: &mut Client, view: &str) -> anyhow::Result<Vec<Stat>> {
    client
        .call::<GetStats>(&StatsGetParams {
            view: view.into(),
            filter: None,
            item: None,
        })
        .map(|list| list.stats)
}

#[test]
fn unifyterm_0_25_draws_the_processes_as_a_tree_under_the_machines_numbers() {
    use unifyterm_plugin::manifest::{Component, Follows, Tree};
    let spin = Spin::start("idle", "ut-procs-test-tree");
    let mut client = start_as(StartedFor::Window, "0.25.0");
    let clashes: Vec<String> = ut_testkit::taken_in(&client.manifest)
        .iter()
        .map(ToString::to_string)
        .collect();
    assert_eq!(clashes, Vec::<String>::new(), "o, O and t are free");
    let view = &client.manifest.views[0];
    assert_eq!(
        view.components,
        [
            Component::Stats {
                follows: Follows::View
            },
            Component::Table { tree: Tree::Flat },
            Component::Detail,
            Component::Chart {
                follows: Follows::Row
            }
        ]
    );
    assert!(view.tree() && view.opens_flat(), "a tree, opened flat");
    assert_eq!(view.stats(), Some(Follows::View));
    let connections = &client.manifest.views[1];
    assert!(!connections.tree() && connections.stats().is_none());

    // The spin is under this test, the process that started it.
    let row = row_of(&mut client, spin.pid());
    let all = rows(&mut client, Some("All"), None);
    let me = all
        .iter()
        .find(|row| row.cells["pid"] == std::process::id())
        .expect("this test's row");
    assert_eq!(row.parent.as_deref(), Some(me.id.as_str()));
    let ids: std::collections::HashSet<&str> = all.iter().map(|row| row.id.as_str()).collect();
    let under_one = all
        .iter()
        .filter(|row| {
            row.parent
                .as_deref()
                .is_some_and(|parent| ids.contains(parent))
        })
        .count();
    assert!(
        under_one * 2 > all.len(),
        "most are under one: {under_one} of {}",
        all.len()
    );
    if cfg!(target_os = "macos") {
        // The kernel gives every process its parent, another user's too: only launchd and the
        // kernel's own have none (and one whose parent ended between two reads).
        let tops = all.len() - under_one;
        assert!(tops <= 5, "at the top: {tops} of {}", all.len());
        // And its start, by which its row is named: none is named `pid:0`.
        let unstarted: Vec<&str> = all
            .iter()
            .filter(|row| row.id.ends_with(":0"))
            .map(|row| row.id.as_str())
            .collect();
        assert!(unstarted.len() <= 1, "with no start: {unstarted:?}");
    }

    // Found by its pid: the spin and the line above it, nothing else.
    let found = rows(&mut client, Some("All"), Some(&spin.pid().to_string()));
    let line = line_of(&found, &row.id);
    assert!(
        line.contains(&row.id.as_str()) && line.contains(&me.id.as_str()),
        "the spin and this test at least: {line:?}"
    );
    let mut shown: Vec<&str> = found.iter().map(|row| row.id.as_str()).collect();
    shown.sort_unstable();
    assert_eq!(shown, line, "the found one and its line only");

    // The machine's numbers, whatever the filter.
    let numbers = stats(&mut client, "processes").expect("the numbers");
    let labels: Vec<&str> = numbers.iter().map(|stat| stat.label.as_str()).collect();
    assert_eq!(
        labels,
        ["CPU", "Memory", "Memory used", "Processes", "Connections"]
    );
    let cpu = numbers[0].value.as_f64().expect("a number");
    assert!((0.0..=1.0).contains(&cpu), "a share: {cpu}");
    assert!(numbers[2].value.as_u64().expect("bytes") > 0);
    let count = numbers[3].value.as_u64().expect("a count");
    assert!(count >= 2, "this test and its spin at least: {count}");
    assert!(
        stats(&mut client, "connections").is_err(),
        "the processes only"
    );
    client.shutdown();

    // UnifyTerm 0.24: no numbers asked for nor given; the parent sent all the same.
    let mut client = start_as(StartedFor::Window, "0.24.0");
    let view = &client.manifest.views[0];
    assert!(view.stats().is_none());
    assert!(stats(&mut client, "processes").is_err());
    let row = row_of(&mut client, spin.pid());
    assert!(row.parent.is_some(), "an older one does not read it");
    client.shutdown();
}

/// A row's numbers in its `trend` cell, once it has `least` of them.
fn trend_of(client: &mut Client, pid: u32, least: usize) -> Vec<f64> {
    let until = Instant::now() + WAIT;
    loop {
        let row = row_of(client, pid);
        let numbers: Vec<f64> = row.cells["trend"]
            .as_array()
            .expect("a trend cell")
            .iter()
            .map(|number| number.as_f64().expect("a number"))
            .collect();
        if numbers.len() >= least {
            return numbers;
        }
        assert!(Instant::now() < until, "{} numbers only", numbers.len());
        client.notices(Duration::from_millis(500));
    }
}

/// Each chart's view, the rule of its y and its top.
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
fn unifyterm_0_26_colors_the_cpu_and_memory_by_rules() {
    let mut client = start_as(StartedFor::Window, "0.26.0");
    let clashes: Vec<String> = ut_testkit::taken_in(&client.manifest)
        .iter()
        .map(ToString::to_string)
        .collect();
    assert_eq!(clashes, Vec::<String>::new());

    // The rules: the machine's CPU and memory shares, and a row's CPU red from 10 %.
    let rules = &client.manifest.rules;
    let steps = |name: &str| -> Vec<(f64, Value)> {
        rules[name]
            .steps
            .iter()
            .map(|step| {
                (
                    step.from,
                    serde_json::to_value(step.color).expect("a color"),
                )
            })
            .collect()
    };
    assert_eq!(
        rules.keys().collect::<Vec<_>>(),
        ["cpu", "memory", "row_cpu"]
    );
    assert_eq!(steps("cpu"), [(0.6, json!("yellow")), (0.85, json!("red"))]);
    assert_eq!(
        steps("memory"),
        [(0.8, json!("yellow")), (0.9, json!("red"))]
    );
    assert_eq!(steps("row_cpu"), [(0.1, json!("red"))]);
    assert!(
        rules.values().all(|rule| rule.base.is_none()),
        "below: plain"
    );

    // The processes: the CPU by the rule of rows, its last minute beside it; bytes none.
    let columns = &client.manifest.views[0].columns;
    let column_rules: Vec<(&str, Option<&str>)> = columns
        .iter()
        .map(|column| (column.id.as_str(), column.rule.as_deref()))
        .collect();
    assert_eq!(
        column_rules,
        [
            ("name", None),
            ("pid", None),
            ("cpu", Some("row_cpu")),
            ("trend", Some("row_cpu")),
            ("memory", None),
            ("user", None),
            ("started", None),
            ("load", None)
        ]
    );
    assert_eq!(columns[3].kind, ColumnKind::Trend);
    assert_eq!(columns[3].title, "Last minute");

    // The CPU view on the machine's steps; the charts below a row (its process alone) on a row's,
    // their height by the line; the bytes' charts none.
    let row = Some("row_cpu".to_owned());
    assert_eq!(
        chart_rules(&client),
        [
            ("processes".to_owned(), row.clone(), None),
            ("connections".to_owned(), row, None),
            ("cpu".to_owned(), Some("cpu".to_owned()), Some(1.0)),
            ("memory".to_owned(), None, None),
            ("network".to_owned(), None, None),
            ("disk".to_owned(), None, None)
        ]
    );

    // The machine's numbers: the shares by their rules, lines kept by UnifyTerm.
    let numbers = stats(&mut client, "processes").expect("the numbers");
    let said: Vec<(&str, Option<&str>, bool)> = numbers
        .iter()
        .map(|stat| (stat.label.as_str(), stat.rule.as_deref(), stat.trend))
        .collect();
    assert_eq!(
        said,
        [
            ("CPU", Some("cpu"), true),
            ("Memory", Some("memory"), true),
            ("Memory used", None, true),
            ("Processes", None, false),
            ("Connections", None, false)
        ]
    );
    client.shutdown();
}

#[test]
fn unifyterm_0_26_gives_each_process_its_last_minute_of_cpu() {
    let busy = Spin::start("busy", "ut-procs-test-trend-busy");
    let idle = Spin::start("idle", "ut-procs-test-trend-idle");
    let mut client = start_as(StartedFor::Window, "0.26.0");
    // Shares, a point each sample (2 s), the busy one above the idle one.
    let busy_line = trend_of(&mut client, busy.pid(), 3);
    let idle_line = trend_of(&mut client, idle.pid(), 3);
    for line in [&busy_line, &idle_line] {
        assert!(line.len() <= 31, "a minute of 2 s samples: {}", line.len());
        assert!(
            line.iter().all(|share| (0.0..=1.0).contains(share)),
            "{line:?}"
        );
    }
    let most = |line: &[f64]| line.iter().copied().fold(0.0, f64::max);
    assert!(
        most(&busy_line) > most(&idle_line),
        "busy {busy_line:?}, idle {idle_line:?}"
    );
    // The chart below the table: the process at the cursor alone, and only it told after.
    let row = row_of(&mut client, busy.pid());
    let below = series(&mut client, "processes", Some(&row.id));
    let ids: Vec<&str> = below.series.iter().map(|s| s.id.as_str()).collect();
    assert_eq!(ids, [row.id.as_str()]);
    let told = points_told(&mut client, "processes", |told| !told.is_empty());
    assert!(!told.is_empty(), "its points told");
    assert!(told.iter().all(|(id, _)| *id == row.id), "{told:?}");
    client.shutdown();
}

#[test]
fn unifyterm_0_25_is_given_nothing_of_0_26() {
    let spin = Spin::start("idle", "ut-procs-test-before-rules");
    let mut client = start_as(StartedFor::Window, "0.25.0");
    assert!(client.manifest.rules.is_empty());
    let columns = &client.manifest.views[0].columns;
    assert!(
        columns
            .iter()
            .all(|column| column.rule.is_none() && column.kind != ColumnKind::Trend)
    );
    assert!(
        chart_rules(&client)
            .iter()
            .all(|(_, rule, _)| rule.is_none())
    );
    let row = row_of(&mut client, spin.pid());
    assert!(!row.cells.contains_key("trend"));
    let below = series(&mut client, "processes", Some(&row.id));
    let ids: Vec<&str> = below.series.iter().map(|s| s.id.as_str()).collect();
    assert_eq!(
        ids,
        [row.id.as_str(), "machine"],
        "the machine's line as before"
    );
    let numbers = stats(&mut client, "processes").expect("the numbers");
    assert!(
        numbers
            .iter()
            .all(|stat| stat.rule.is_none() && !stat.trend)
    );
    client.shutdown();
}
