//! The plugin as UnifyTerm 0.15 runs it, against this machine's real processes: the tests start
//! processes of their own (`examples/spin.rs`), find them in the table, and end them.

use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use unifyterm_plugin::client::Client;
use unifyterm_plugin::host::Host;
use unifyterm_plugin::manifest::{ColumnKind, Place, ViewKind};
use unifyterm_plugin::types::{
    ActionRunParams, HostInfo, InitializeParams, ItemsListParams, Row, RowGetParams, StartedFor,
    Tone, ToolCallParams,
};
use unifyterm_plugin::wire::{CallTool, GetRow, ListRows, Notice, RunAction};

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
    let folder = tempfile::tempdir().expect("a folder");
    let params = InitializeParams {
        protocol: unifyterm_plugin::PROTOCOL,
        host: HostInfo {
            name: "UnifyTerm".into(),
            version: "0.15.0".into(),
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

#[test]
#[allow(clippy::too_many_lines)]
fn the_processes_are_a_table_the_busiest_first() {
    let busy = Spin::start("busy", "ut-procs-test-busy");
    let idle = Spin::start("idle", "ut-procs-test-idle");
    let mut client = start(StartedFor::Window);
    let manifest = client.manifest.clone();
    let view = &manifest.views[0];
    assert_eq!(
        (view.kind, view.place, view.refresh, view.details),
        (ViewKind::Table, Place::Side, Some(2), true)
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
        status.starts_with("CPU ") && status.contains(" GiB · ") && status.ends_with(" processes"),
        "{status}"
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
    let mine = rows(&mut client, Some("Mine"), Some(&busy.pid().to_string()));
    assert_eq!(mine.len(), 1, "the test's own process is the person's");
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
            assert!(!before.contains(&format!("{}  ", spin.pid())));
            break;
        }
        assert!(
            Instant::now() < until,
            "the later process never shown: {after}"
        );
        std::thread::sleep(Duration::from_millis(1000));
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
