//! The plugin with the real aws CLI, against a made-up AWS (moto) seeded as acceptance seeds it:
//! machines, the alarm api-cpu-high ringing, the function orders with logs and a secret-valued
//! variable. Ignored: run at acceptance, with the CLI pointed at moto by whoever runs it:
//!
//! ```text
//! AWS_CONFIG_FILE=<temporary config naming moto's endpoint_url>
//! AWS_SHARED_CREDENTIALS_FILE=<temporary made-up keys>
//! UT_AWS_MADE_UP=1   (the profile is made up: a log event is written to orders, a machine is
//!                     stopped and started)
//! cargo test -p unifyterm-aws --test real -- --ignored
//! ```

use std::time::{Duration, Instant};

use serde_json::{Value, json};
use unifyterm_plugin::client::Client;
use unifyterm_plugin::host::Host;
use unifyterm_plugin::types::{
    ActionRunParams, HostInfo, InitializeParams, ItemsListParams, Row, RowGetParams, StartedFor,
    ToolCallParams,
};
use unifyterm_plugin::wire::{CallTool, GetRow, ListRows, RunAction};

const WAIT: Duration = Duration::from_secs(60);
const SECRET_VALUE: &str = "made-up-secret";

fn start(folder: &tempfile::TempDir, started_for: StartedFor) -> Client {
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
        started_for,
    };
    let (client, left_out) = Client::start(
        &[env!("CARGO_BIN_EXE_unifyterm-aws").to_owned()],
        &params,
        Host::new("aws", None),
    )
    .expect("started");
    assert!(left_out.is_empty(), "{left_out:?}");
    client
}

fn rows(client: &mut Client, view: &str) -> Vec<Row> {
    client
        .call::<ListRows>(&ItemsListParams {
            view: view.into(),
            filter: None,
            query: None,
            cursor: None,
        })
        .expect("rows")
        .rows
}

fn rows_when(client: &mut Client, view: &str, done: impl Fn(&[Row]) -> bool) -> Vec<Row> {
    let until = Instant::now() + WAIT;
    loop {
        let rows = rows(client, view);
        if done(&rows) {
            return rows;
        }
        assert!(Instant::now() < until, "not read in time: {rows:?}");
        std::thread::sleep(Duration::from_millis(250));
    }
}

fn text_of(row: &Row, column: &str) -> String {
    let value = row.cells.get(column).cloned().unwrap_or(Value::Null);
    value
        .get("text")
        .and_then(Value::as_str)
        .or_else(|| value.as_str())
        .unwrap_or_default()
        .to_owned()
}

fn checked_setup() {
    let home = std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .unwrap_or_default();
    for name in ["AWS_CONFIG_FILE", "AWS_SHARED_CREDENTIALS_FILE"] {
        let file = std::env::var_os(name)
            .unwrap_or_else(|| panic!("{name} names the made-up AWS's file (see the top)"));
        assert!(
            !std::path::Path::new(&file).starts_with(std::path::Path::new(&home).join(".aws")),
            "{name}: not the person's own ~/.aws"
        );
    }
}

/// Runs the real `aws` with `args` on the first profile; its standard output.
fn aws(args: &[&str]) -> String {
    let profiles = std::process::Command::new("aws")
        .args(["configure", "list-profiles"])
        .output()
        .expect("aws runs");
    let profile = String::from_utf8_lossy(&profiles.stdout)
        .lines()
        .next()
        .expect("a profile")
        .trim()
        .to_owned();
    let out = std::process::Command::new("aws")
        .args(["--profile", &profile, "--output", "json"])
        .args(args)
        .env("AWS_PAGER", "")
        .output()
        .expect("aws runs");
    assert!(
        out.status.success(),
        "aws {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).into_owned()
}

/// A log event of `orders` written now (the made-up AWS's seeded ones age out of the last hour).
fn fresh_log_event() {
    let stream = format!("made-up-{}", std::process::id());
    let group = "/aws/lambda/orders";
    aws(&[
        "logs",
        "create-log-stream",
        "--log-group-name",
        group,
        "--log-stream-name",
        &stream,
    ]);
    let now = chrono::Utc::now().timestamp_millis();
    let events = format!(r#"[{{"timestamp":{now},"message":"[ERROR] KeyError: 'id' (made up)"}}]"#);
    aws(&[
        "logs",
        "put-log-events",
        "--log-group-name",
        group,
        "--log-stream-name",
        &stream,
        "--log-events",
        &events,
    ]);
}

#[test]
#[ignore = "needs the aws CLI and a made-up AWS (moto); run at acceptance"]
fn the_real_cli_against_a_made_up_aws() {
    checked_setup();
    if std::env::var_os("UT_AWS_MADE_UP").is_some() {
        fresh_log_event();
    }
    let folder = tempfile::tempdir().expect("a folder");
    let mut client = start(&folder, StartedFor::Window);

    let machines = rows_when(&mut client, "machines", |rows| {
        rows.iter().any(|row| row.id.starts_with("m\u{1f}"))
    });
    let running: Vec<&Row> = machines
        .iter()
        .filter(|row| row.id.starts_with("m\u{1f}") && text_of(row, "state") == "running")
        .collect();
    assert!(!running.is_empty(), "a running machine: {machines:?}");

    let alarms = rows(&mut client, "alarms");
    let ringing = alarms
        .iter()
        .find(|row| row.id.ends_with("\u{1f}api-cpu-high"))
        .expect("api-cpu-high");
    assert_eq!(text_of(ringing, "state"), "ALARM");
    let shown = client
        .call::<GetRow>(&RowGetParams {
            view: "alarms".into(),
            id: ringing.id.clone(),
        })
        .expect("details");
    assert!(shown.text.contains("Threshold Crossed"), "{}", shown.text);

    let functions = rows(&mut client, "functions");
    let orders = functions
        .iter()
        .find(|row| row.id.ends_with("\u{1f}orders"))
        .expect("orders");
    let details = client
        .call::<GetRow>(&RowGetParams {
            view: "functions".into(),
            id: orders.id.clone(),
        })
        .expect("details");
    assert!(details.text.contains("DB_PASSWORD"), "{}", details.text);
    assert!(
        details.text.contains("KeyError"),
        "the last hour's logs: {}",
        details.text
    );
    assert!(!format!("{functions:?}{details:?}").contains(SECRET_VALUE));

    if std::env::var_os("UT_AWS_MADE_UP").is_some() {
        let id = running[0].id.clone();
        let done = client
            .call::<RunAction>(&ActionRunParams {
                action: "stop".into(),
                view: "machines".into(),
                item: Some(id.clone()),
                message: None,
                compose: None,
                form: None,
                items: None,
            })
            .expect("stopped");
        assert!(done.note.unwrap_or_default().starts_with("Stopping: "));
        rows_when(&mut client, "machines", |rows| {
            rows.iter()
                .any(|row| row.id == id && text_of(row, "state") != "running")
        });
        client
            .call::<RunAction>(&ActionRunParams {
                action: "start".into(),
                view: "machines".into(),
                item: Some(id.clone()),
                message: None,
                compose: None,
                form: None,
                items: None,
            })
            .expect("started again");
        rows_when(&mut client, "machines", |rows| {
            rows.iter()
                .any(|row| row.id == id && text_of(row, "state") == "running")
        });
    }
    client.shutdown();

    // For agents: the logs tool, through the real `filter-log-events`.
    let mut agents = start(&folder, StartedFor::Tools);
    let done = agents
        .call::<CallTool>(&ToolCallParams {
            name: "logs".into(),
            arguments: json!({"function": "orders", "minutes": 1440}),
        })
        .expect("answered");
    let said = format!("{:?}", done.content);
    assert!(!done.is_error, "{said}");
    assert!(said.contains("KeyError"), "{said}");
    agents.shutdown();
}
