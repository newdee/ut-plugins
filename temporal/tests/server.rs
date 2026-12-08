//! The plugin against a real Temporal: the `temporal` CLI that `TEMPORAL_TEST_CLI` names and the
//! server at `TEMPORAL_TEST_ADDRESS` (default `127.0.0.1:7233`, as `temporal server start-dev`
//! serves). Skipped when `TEMPORAL_TEST_CLI` is not set. The workflows it starts have no worker:
//! they run until the test signals, cancels and terminates them; their IDs start with
//! `ut-test-` and the time. With `TEMPORAL_TEST_STUCK` naming a workflow whose activity keeps
//! failing (a worker retrying it), its timeline and details are checked too.

use std::process::Command;
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use unifyterm_plugin::client::Client;
use unifyterm_plugin::host::Host;
use unifyterm_plugin::types::{
    ActionRunParams, HostInfo, InitializeParams, ItemsListParams, Row, RowGetParams,
    SpansListParams, StartedFor, ToolCallParams,
};
use unifyterm_plugin::wire::{CallTool, GetRow, ListRows, ListSpans, RunAction};

const WAIT: Duration = Duration::from_secs(30);

struct Real {
    cli: String,
    address: String,
    folder: tempfile::TempDir,
}

impl Real {
    fn new() -> Option<Self> {
        let cli = std::env::var("TEMPORAL_TEST_CLI").ok()?;
        let address =
            std::env::var("TEMPORAL_TEST_ADDRESS").unwrap_or_else(|_| "127.0.0.1:7233".to_owned());
        Some(Self {
            cli,
            address,
            folder: tempfile::tempdir().expect("a folder"),
        })
    }

    /// Runs the CLI itself (to start and look at workflows the plugin did not).
    fn temporal(&self, args: &[&str]) -> Value {
        let output = Command::new(&self.cli)
            .args(args)
            .args(["--address", &self.address, "-o", "json"])
            .output()
            .expect("the CLI ran");
        assert!(
            output.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        serde_json::from_slice(&output.stdout).unwrap_or(Value::Null)
    }

    fn start(&self, started_for: StartedFor) -> Client {
        let params = InitializeParams {
            protocol: unifyterm_plugin::PROTOCOL,
            host: HostInfo {
                name: "UnifyTerm".into(),
                version: "0.32.0".into(),
                os: std::env::consts::OS.into(),
            },
            data_dir: self.folder.path().join("data"),
            settings: json!({"temporal": self.cli, "connections": [{"name": "dev", "address": self.address,
                             "web": "http://localhost:8233"}]}),
            proxy: None,
            locale: "en".into(),
            started_for,
        };
        let (client, left_out) = Client::start(
            &[env!("CARGO_BIN_EXE_unifyterm-temporal").to_owned()],
            &params,
            Host::new("temporal", None),
        )
        .expect("started");
        assert_eq!(left_out, Vec::<String>::new());
        client
    }
}

fn rows_until(
    client: &mut Client,
    view: &str,
    query: Option<&str>,
    done: impl Fn(&[Row]) -> bool,
) -> Vec<Row> {
    let until = Instant::now() + WAIT;
    loop {
        let answer = client.call::<ListRows>(&ItemsListParams {
            view: view.into(),
            filter: Some("All".into()),
            query: query.map(str::to_owned),
            cursor: None,
        });
        if let Ok(answer) = answer
            && (done(&answer.rows) || Instant::now() > until)
        {
            return answer.rows;
        }
        assert!(Instant::now() < until, "{view} never had the rows");
        client.notices(Duration::from_millis(500));
    }
}

fn act(
    client: &mut Client,
    view: &str,
    action: &str,
    item: &str,
    form: &Value,
) -> anyhow::Result<String> {
    let params: ActionRunParams =
        serde_json::from_value(json!({"action": action, "view": view, "item": item, "form": form}))
            .expect("params");
    Ok(client
        .call_waiting::<RunAction>(&params, Duration::from_secs(60))?
        .note
        .unwrap_or_default())
}

#[test]
fn a_real_server_is_read_and_written_as_the_person_asks() {
    let Some(real) = Real::new() else {
        eprintln!("TEMPORAL_TEST_CLI is not set: the real server is not tried");
        return;
    };
    let stamp = chrono::Utc::now().timestamp_millis();
    let prefix = format!("ut-test-{stamp}");
    let queue = format!("ut-test-queue-{stamp}");
    for n in 1..=3 {
        real.temporal(&[
            "workflow",
            "start",
            "--type",
            "UtTestWaits",
            "--task-queue",
            &queue,
            "--workflow-id",
            &format!("{prefix}-{n}"),
            "--input",
            "{\"n\": 1}",
        ]);
    }
    let mut client = real.start(StartedFor::Window);
    let found = rows_until(&mut client, "workflows", Some(&prefix), |rows| {
        rows.len() == 3
    });
    let ids: Vec<String> = found.iter().map(|row| row.id.clone()).collect();
    assert_eq!(ids.len(), 3, "{ids:?}");
    let item = |n: u32| {
        ids.iter()
            .find(|id| id.ends_with(&format!("{prefix}-{n}")))
            .expect("listed")
            .clone()
    };
    let details = client
        .call::<GetRow>(&RowGetParams {
            view: "workflows".into(),
            id: item(1),
        })
        .expect("details");
    assert_eq!(
        details
            .fields
            .iter()
            .find(|f| f.label == "Type")
            .map(|f| f.value.as_str()),
        Some("UtTestWaits")
    );
    let spans = client
        .call::<ListSpans>(&SpansListParams {
            view: "timeline".into(),
            filter: None,
            item: Some(item(1)),
        })
        .expect("a timeline");
    let rows = serde_json::to_value(&spans.rows).expect("JSON");
    assert_eq!(rows[0]["segments"][0]["state"], "running", "{rows}");
    queue_waits_with_no_worker(&mut client, &queue);
    writes_as_asked(&real, &mut client, &prefix, &item);
    client.shutdown();
    // Agents read the terminated one's reason.
    let mut tools = real.start(StartedFor::Tools);
    let done = tools
        .call_waiting::<CallTool>(
            &ToolCallParams {
                name: "workflow".into(),
                arguments: json!({"workflow_id": format!("{prefix}-3")}),
            },
            Duration::from_secs(60),
        )
        .expect("answered");
    let text = done
        .content
        .iter()
        .map(|part| part.text.clone())
        .collect::<String>();
    assert!(
        !done.is_error && text.contains("\"reason\": \"test over\""),
        "{text}"
    );
    tools.shutdown();
    // What is left running ends.
    for n in [1, 2] {
        real.temporal(&[
            "workflow",
            "terminate",
            "--workflow-id",
            &format!("{prefix}-{n}"),
            "--reason",
            "test cleanup",
        ]);
    }
    if let Ok(stuck) = std::env::var("TEMPORAL_TEST_STUCK") {
        stuck_one(&real, &stuck);
    }
}

/// Signal, cancel and terminate through the window: refused while writes are off; each lands.
fn writes_as_asked(real: &Real, client: &mut Client, prefix: &str, item: &dyn Fn(u32) -> String) {
    let refused =
        act(client, "workflows", "cancel", &item(2), &Value::Null).expect_err("writes are off");
    assert!(
        format!("{refused:#}").contains("Writes are off"),
        "{refused:#}"
    );
    act(client, "connections", "writes", "dev", &Value::Null).expect("writes on");
    let note = act(
        client,
        "workflows",
        "signal",
        &item(1),
        &json!({"name": "approve", "input": "{\"by\": \"test\"}"}),
    )
    .expect("signaled");
    assert!(note.starts_with("Signal sent"), "{note}");
    act(client, "workflows", "cancel", &item(2), &Value::Null).expect("cancel asked");
    act(
        client,
        "workflows",
        "terminate",
        &item(3),
        &json!({"reason": "test over"}),
    )
    .expect("terminated");
    let shown = real.temporal(&["workflow", "show", "--workflow-id", &format!("{prefix}-1")]);
    let kinds: Vec<&str> = shown["events"]
        .as_array()
        .expect("events")
        .iter()
        .filter_map(|e| e["eventType"].as_str())
        .collect();
    assert!(
        kinds.contains(&"EVENT_TYPE_WORKFLOW_EXECUTION_SIGNALED"),
        "{kinds:?}"
    );
    let shown = real.temporal(&["workflow", "show", "--workflow-id", &format!("{prefix}-2")]);
    let kinds: Vec<&str> = shown["events"]
        .as_array()
        .expect("events")
        .iter()
        .filter_map(|e| e["eventType"].as_str())
        .collect();
    assert!(
        kinds.contains(&"EVENT_TYPE_WORKFLOW_EXECUTION_CANCEL_REQUESTED"),
        "{kinds:?}"
    );
    let described = real.temporal(&[
        "workflow",
        "describe",
        "--workflow-id",
        &format!("{prefix}-3"),
    ]);
    assert_eq!(
        described["workflowExecutionInfo"]["status"],
        "WORKFLOW_EXECUTION_STATUS_TERMINATED"
    );
    let again = act(client, "workflows", "cancel", &item(3), &Value::Null).expect_err("it ended");
    assert!(format!("{again:#}").contains("not running"), "{again:#}");
}

/// A workflow whose activity a worker keeps retrying: one lane for it, `retrying`, its attempt
/// and failure in the label and in the details.
fn stuck_one(real: &Real, id: &str) {
    let described = real.temporal(&["workflow", "describe", "--workflow-id", id]);
    let run = described["workflowExecutionInfo"]["execution"]["runId"]
        .as_str()
        .expect("a run")
        .to_owned();
    let item = format!("dev/{run}/{id}");
    let mut client = real.start(StartedFor::Window);
    rows_until(&mut client, "workflows", None, |rows| {
        rows.iter().any(|row| row.id == item)
    });
    let spans = client
        .call::<ListSpans>(&SpansListParams {
            view: "timeline".into(),
            filter: None,
            item: Some(item.clone()),
        })
        .expect("a timeline");
    let rows = serde_json::to_value(&spans.rows).expect("JSON");
    let activity = rows
        .as_array()
        .expect("rows")
        .iter()
        .find(|row| {
            row["id"]
                .as_str()
                .is_some_and(|id| id.starts_with("activity:"))
        })
        .expect("an activity lane");
    let label = activity["label"].as_str().unwrap_or_default();
    assert!(
        label.contains("· attempt ") && label.contains("card_declined"),
        "{label}"
    );
    assert_eq!(activity["segments"][0]["state"], "retrying", "{activity}");
    let details = client
        .call::<GetRow>(&RowGetParams {
            view: "workflows".into(),
            id: item,
        })
        .expect("details");
    assert!(
        details.text.contains("last failure: card_declined"),
        "{}",
        details.text
    );
    client.shutdown();
}

/// Our queue: red, its three workflow tasks waiting, and their age (the CLI writes it as
/// "1m 2.5s").
fn queue_waits_with_no_worker(client: &mut Client, queue: &str) {
    let queues = rows_until(client, "queues", None, |rows| {
        rows.iter().any(|row| row.id == format!("dev/{queue}"))
    });
    let ours = queues
        .iter()
        .find(|row| row.id == format!("dev/{queue}"))
        .expect("our queue");
    let cells = serde_json::to_value(&ours.cells).expect("JSON");
    assert_eq!(
        cells["state"],
        json!({"text": "no worker in 5 min", "color": "red"})
    );
    assert_eq!(cells["backlog"], json!(3), "{cells}");
    assert_ne!(cells["age"], json!(""), "{cells}");
}
