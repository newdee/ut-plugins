//! The plugin as UnifyTerm runs it: started and spoken to by UnifyTerm's own client
//! (`unifyterm-plugin`), with a pretend AWS CLI behind it (`examples/fake_aws.rs`, answering as
//! the CLI v2 answers moto and AWS: the shapes were read from a real CLI). Every account, name
//! and key here is made up.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use unifyterm_plugin::client::Client;
use unifyterm_plugin::host::{Host, Open};
use unifyterm_plugin::types::{
    ActionDone, ActionRunParams, HostInfo, InitializeParams, ItemsListParams, LogCloseParams,
    LogOpenParams, Row, RowDetails, RowGetParams, SeriesListParams, StartedFor, StatsGetParams,
    ToolCallParams,
};
use unifyterm_plugin::wire::{
    CallTool, CloseLog, GetRow, GetStats, ListRows, ListSeries, Notice, OpenLog, RunAction,
};

const WAIT: Duration = Duration::from_secs(20);
const SEP: char = '\u{1f}';
const SECRET_VALUE: &str = "made-up-secret-value";
const MINUTE: i64 = 60_000;

fn plugin() -> String {
    env!("CARGO_BIN_EXE_unifyterm-aws").to_owned()
}

fn fake_aws() -> PathBuf {
    Path::new(env!("CARGO_BIN_EXE_unifyterm-aws"))
        .parent()
        .expect("its folder")
        .join("examples")
        .join(format!("fake_aws{}", std::env::consts::EXE_SUFFIX))
}

fn id(parts: &[&str]) -> String {
    parts.join(&SEP.to_string())
}

fn now() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

fn iso(millis: i64) -> String {
    chrono::DateTime::from_timestamp_millis(millis)
        .expect("a time")
        .format("%Y-%m-%dT%H:%M:%S+00:00")
        .to_string()
}

fn instance(id: &str, name: Option<&str>, state: &str, kind: &str) -> Value {
    let mut tags = vec![json!({"Key": "team", "Value": "web"})];
    if let Some(name) = name {
        tags.push(json!({"Key": "Name", "Value": name}));
    }
    json!({"InstanceId": id, "State": {"Code": 16, "Name": state}, "InstanceType": kind,
           "PrivateIpAddress": "10.0.1.12", "PublicIpAddress": if state == "running" { json!("203.0.113.7") } else { Value::Null },
           "Placement": {"AvailabilityZone": "eu-west-1a"}, "LaunchTime": iso(now() - 12 * 24 * 60 * MINUTE),
           "ImageId": "ami-0made0up", "VpcId": "vpc-1", "SubnetId": "subnet-1",
           "SecurityGroups": [{"GroupName": "web", "GroupId": "sg-1"}], "Tags": tags,
           "PlatformDetails": "Linux/UNIX"})
}

fn status(id: &str, system: &str, instance: &str) -> Value {
    json!({"InstanceId": id, "InstanceState": {"Name": "running"},
           "SystemStatus": {"Status": system}, "InstanceStatus": {"Status": instance}})
}

fn alarm(name: &str, state: &str, machine: Option<&str>) -> Value {
    let dimensions = machine.map_or_else(
        || json!([{"Name": "FunctionName", "Value": "orders"}]),
        |id| json!([{"Name": "InstanceId", "Value": id}]),
    );
    json!({"AlarmName": name, "StateValue": state, "ActionsEnabled": true,
           "StateReason": format!("Threshold Crossed for {name} (made up)"),
           "StateUpdatedTimestamp": iso(now() - 5 * MINUTE),
           "Namespace": if machine.is_some() { "AWS/EC2" } else { "AWS/Lambda" },
           "MetricName": if machine.is_some() { "CPUUtilization" } else { "Errors" },
           "Statistic": "Average", "Dimensions": dimensions, "Period": 300,
           "EvaluationPeriods": 2, "Threshold": 80.0, "ComparisonOperator": "GreaterThanThreshold",
           "AlarmActions": ["arn:aws:sns:eu-west-1:123456789012:ops"], "OKActions": [],
           "InsufficientDataActions": []})
}

fn function(name: &str, runtime: &str) -> Value {
    json!({"FunctionName": name, "Runtime": runtime, "Handler": "index.handler",
           "Role": "arn:aws:iam::123456789012:role/made-up", "MemorySize": 256, "Timeout": 30,
           "CodeSize": 2048, "LastModified": "2026-12-10T18:55:19.367+0000", "PackageType": "Zip",
           "Environment": {"Variables": {"STAGE": "test", "DB_PASSWORD": SECRET_VALUE}},
           "Layers": [], "Architectures": ["x86_64"]})
}

fn event(ago_minutes: i64, message: &str) -> Value {
    json!({"logStreamName": "2026/12/10/[$LATEST]abc", "timestamp": now() - ago_minutes * MINUTE,
           "message": message, "eventId": ago_minutes.to_string()})
}

/// `default` (keys, eu-west-1): api (running; its CPU alarm rings), worker (running; a status
/// check failed), batch (stopped, no name); alarms api-cpu-high (ALARM), worker-cpu (OK),
/// orders-errors (no data); functions orders (python3.12, 3 errors of 40), thumbnails
/// (nodejs16.x, old), quiet (no log group). `work` (SSO, us-east-1): signed in, one machine.
/// `expired` (SSO): its token expired. `nokeys`: no credentials.
fn world() -> Value {
    json!({
        "profiles": {
            "default": {"config": {"region": "eu-west-1"},
                        "identity": {"Account": "123456789012", "Arn": "arn:aws:iam::123456789012:user/ana"}},
            "work": {"config": {"region": "us-east-1", "sso_session": "corp"},
                     "identity": {"Account": "210987654321", "Arn": "arn:aws:sts::210987654321:assumed-role/Admin/ana"}},
            "expired": {"config": {"region": "us-east-1", "sso_session": "corp"},
                        "identity": {"Account": "1", "Arn": "x"}},
            "nokeys": {"config": {"region": "eu-west-1"}}
        },
        "signed_out": ["expired"],
        "places": {
            "default eu-west-1": {
                "instances": [instance("i-0api", Some("api"), "running", "t3.medium"),
                              instance("i-0worker", Some("worker"), "running", "t3.small"),
                              instance("i-0batch", None, "stopped", "c6i.large")],
                "statuses": [status("i-0api", "ok", "ok"), status("i-0worker", "ok", "impaired")],
                "alarms": [alarm("api-cpu-high", "ALARM", Some("i-0api")),
                           alarm("worker-cpu", "OK", Some("i-0worker")),
                           alarm("orders-errors", "INSUFFICIENT_DATA", None)],
                "history": {"api-cpu-high": [
                    {"Timestamp": iso(now() - 5 * MINUTE), "HistorySummary": "Alarm updated from OK to ALARM"}]},
                "functions": [function("orders", "python3.12"), function("thumbnails", "nodejs16.x"),
                              function("quiet", "python3.13")],
                "metrics": {
                    "orders": {"Errors": [[iso(now() - 60 * MINUTE), 3.0]],
                               "Invocations": [[iso(now() - 60 * MINUTE), 40.0]]},
                    "i-0api": {"CPUUtilization": [[iso(now() - 10 * MINUTE), 34.5],
                                                  [iso(now() - 15 * MINUTE), 20.0]]}
                },
                "logs": {"orders": [event(30, "START RequestId: made-up-1"),
                                    event(29, "[ERROR] KeyError: 'id'")],
                         "thumbnails": []},
                "managed": ["i-0api"]
            },
            "work us-east-1": {
                "instances": [instance("i-0work", Some("jump"), "running", "t3.micro")],
                "statuses": [], "alarms": [], "functions": []
            }
        }
    })
}

struct Fixture {
    folder: tempfile::TempDir,
}

impl Fixture {
    fn new(world: &Value) -> Self {
        let folder = tempfile::tempdir().expect("a folder");
        std::fs::create_dir_all(folder.path().join("aws")).expect("its folder");
        let fixture = Self { folder };
        fixture.set_world(world);
        fixture
    }

    fn dir(&self) -> PathBuf {
        self.folder.path().join("aws")
    }

    /// Written beside, then moved over: the fake's calls running meanwhile read the old world or
    /// the new one, never half of one.
    fn set_world(&self, world: &Value) {
        let beside = self.dir().join("world.next.json");
        std::fs::write(&beside, serde_json::to_string_pretty(world).expect("JSON"))
            .expect("written");
        std::fs::rename(&beside, self.dir().join("world.json")).expect("moved");
    }

    fn world(&self) -> Value {
        serde_json::from_str(&std::fs::read_to_string(self.dir().join("world.json")).expect("read"))
            .expect("JSON")
    }

    /// Each call the plugin made, its arguments joined by spaces.
    fn calls(&self) -> Vec<String> {
        std::fs::read_to_string(self.dir().join("calls.jsonl"))
            .unwrap_or_default()
            .lines()
            .filter_map(|line| serde_json::from_str::<Vec<String>>(line).ok())
            .map(|args| args.join(" "))
            .collect()
    }

    fn settings(&self, more: Value) -> Value {
        let mut settings = json!({"aws": [fake_aws().to_string_lossy(), "--fake-dir",
                                          self.dir().to_string_lossy()]});
        if let (Some(settings), Value::Object(more)) = (settings.as_object_mut(), more) {
            settings.extend(more);
        }
        settings
    }

    fn params(
        &self,
        started_for: StartedFor,
        settings: Value,
        locale: &str,
        proxy: Option<&str>,
    ) -> InitializeParams {
        InitializeParams {
            protocol: unifyterm_plugin::PROTOCOL,
            host: HostInfo {
                name: "UnifyTerm".into(),
                version: "0.40.0".into(),
                os: std::env::consts::OS.into(),
                nerd_font: None,
                settings: serde_json::Map::new(),
            },
            data_dir: self.folder.path().join("data"),
            settings,
            proxy: proxy.map(str::to_owned),
            locale: locale.into(),
            started_for,
        }
    }

    fn start(&self, started_for: StartedFor, more: Value) -> (Client, Host) {
        self.start_in(started_for, more, "en")
    }

    fn start_in(&self, started_for: StartedFor, more: Value, locale: &str) -> (Client, Host) {
        self.start_through(started_for, more, locale, None)
    }

    fn start_through(
        &self,
        started_for: StartedFor,
        more: Value,
        locale: &str,
        proxy: Option<&str>,
    ) -> (Client, Host) {
        let host = Host::new("aws", None);
        let (client, left_out) = Client::start(
            &[plugin()],
            &self.params(started_for, self.settings(more), locale, proxy),
            host.clone(),
        )
        .expect("started");
        assert!(
            left_out.is_empty(),
            "UnifyTerm leaves nothing out: {left_out:?}"
        );
        (client, host)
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

fn row<'a>(rows: &'a [Row], id: &str) -> &'a Row {
    rows.iter()
        .find(|row| row.id == id)
        .unwrap_or_else(|| panic!("no row {id:?} in {rows:?}"))
}

fn cell(row: &Row, column: &str) -> Value {
    row.cells.get(column).cloned().unwrap_or(Value::Null)
}

/// A tag cell's words.
fn word(row: &Row, column: &str) -> String {
    let value = cell(row, column);
    value
        .get("text")
        .and_then(Value::as_str)
        .or_else(|| value.as_str())
        .unwrap_or_default()
        .to_owned()
}

fn tone(row: &Row) -> Option<String> {
    serde_json::to_value(row).expect("JSON")["tone"]
        .as_str()
        .map(str::to_owned)
}

fn parent(row: &Row) -> Option<String> {
    row.parent.clone()
}

/// Waits until `done` holds of the view's rows.
fn rows_when(client: &mut Client, view: &str, done: impl Fn(&[Row]) -> bool) -> Vec<Row> {
    let until = Instant::now() + WAIT;
    loop {
        let (rows, _) = list(client, view, None);
        if done(&rows) {
            return rows;
        }
        assert!(
            Instant::now() < until,
            "not read in time: {rows:?}; {:?}",
            client.said()
        );
        std::thread::sleep(Duration::from_millis(100));
    }
}

fn act(
    client: &mut Client,
    view: &str,
    action: &str,
    items: &[&str],
) -> anyhow::Result<ActionDone> {
    client.call::<RunAction>(&ActionRunParams {
        action: action.into(),
        view: view.into(),
        item: items.first().map(|item| (*item).to_owned()),
        message: None,
        compose: None,
        form: None,
        items: (items.len() > 1).then(|| items.iter().map(|item| (*item).to_owned()).collect()),
    })
}

fn details(client: &mut Client, view: &str, id: &str) -> RowDetails {
    client
        .call::<GetRow>(&RowGetParams {
            view: view.into(),
            id: id.to_owned(),
        })
        .expect("details")
}

fn field(details: &RowDetails, label: &str) -> Option<String> {
    details
        .fields
        .iter()
        .find(|field| field.label == label)
        .map(|field| field.value.clone())
}

fn stats(client: &mut Client, view: &str) -> Vec<(String, Value)> {
    let got = client
        .call::<GetStats>(&StatsGetParams {
            view: view.into(),
            filter: None,
            item: None,
        })
        .expect("numbers");
    serde_json::to_value(&got.stats)
        .expect("JSON")
        .as_array()
        .expect("a list")
        .iter()
        .map(|stat| {
            (
                stat["label"].as_str().unwrap_or_default().to_owned(),
                stat["value"].clone(),
            )
        })
        .collect()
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
        .map(|part| {
            serde_json::to_value(part).expect("JSON")["text"]
                .as_str()
                .unwrap_or_default()
                .to_owned()
        })
        .collect::<Vec<_>>()
        .join("\n");
    (done.is_error, text)
}

fn machine(name: &str) -> String {
    id(&["m", "default", "eu-west-1", name])
}

/// Started for a window, the default profile read.
fn started(fixture: &Fixture) -> (Client, Host) {
    let (mut client, host) = fixture.start(StartedFor::Window, json!({}));
    rows_when(&mut client, "machines", |rows| rows.len() == 3);
    (client, host)
}

#[test]
fn the_manifest_s_keys_are_free_and_its_views_read_by_agents() {
    let fixture = Fixture::new(&world());
    let (client, _) = fixture.start(StartedFor::Window, json!({}));
    let clashes = ut_testkit::taken_in(&client.manifest);
    assert_eq!(clashes, Vec::<String>::new(), "no key taken first");
    let manifest = serde_json::to_value(&client.manifest).expect("JSON");
    assert_eq!(manifest["accent"], "yellow");
    let views: Vec<&str> = manifest["views"]
        .as_array()
        .expect("views")
        .iter()
        .filter_map(|view| view["id"].as_str())
        .collect();
    assert_eq!(
        views,
        ["machines", "alarms", "functions", "profiles", "logs"]
    );
    for view in &manifest["views"].as_array().expect("views")[..3] {
        assert_eq!(view["agents"], "read", "{}", view["id"]);
        assert_eq!(view["detailsShare"], 0.5, "{}", view["id"]);
    }
    client.shutdown();
}

#[test]
fn one_profile_and_region_its_machines_are_the_top_rows() {
    let fixture = Fixture::new(&world());
    let (mut client, _) = started(&fixture);
    let (rows, counts) = list(&mut client, "machines", None);
    assert_eq!(
        ids(&rows),
        [machine("i-0api"), machine("i-0worker"), machine("i-0batch")]
    );
    assert!(
        rows.iter().all(|row| parent(row).is_none()),
        "no profile or region rows: {rows:?}"
    );
    let api = row(&rows, &machine("i-0api"));
    assert_eq!(cell(api, "name"), "api");
    assert_eq!(word(api, "state"), "running");
    assert_eq!(cell(api, "type"), "t3.medium");
    assert_eq!(cell(api, "public_ip"), "203.0.113.7");
    assert_eq!(word(api, "checks"), "passed");
    assert_eq!(tone(api).as_deref(), Some("red"), "its alarm rings");
    let worker = row(&rows, &machine("i-0worker"));
    assert_eq!(word(worker, "checks"), "failed");
    assert_eq!(
        tone(worker).as_deref(),
        Some("red"),
        "a status check failed"
    );
    let batch = row(&rows, &machine("i-0batch"));
    assert_eq!(cell(batch, "name"), "i-0batch", "no Name tag: its id");
    assert_eq!(tone(batch).as_deref(), Some("faint"));
    assert_eq!(
        cell(batch, "checks"),
        Value::Null,
        "a stopped machine has none"
    );
    assert_eq!(
        counts,
        BTreeMap::from([
            ("All".into(), 3),
            ("Trouble".into(), 2),
            ("Running".into(), 2),
            ("Stopped".into(), 1)
        ])
    );
    let (trouble, _) = list(&mut client, "machines", Some("Trouble"));
    assert_eq!(ids(&trouble), [machine("i-0api"), machine("i-0worker")]);
    let (unknown, _) = list(&mut client, "machines", Some("trouble"));
    assert_eq!(unknown.len(), 3, "an unknown filter is All");
    assert_eq!(
        stats(&mut client, "machines"),
        [
            ("Trouble".into(), json!(2)),
            ("Running".into(), json!(2)),
            ("Stopped".into(), json!(1))
        ]
    );

    let api = details(&mut client, "machines", &machine("i-0api"));
    assert_eq!(api.title, "api");
    assert_eq!(field(&api, "Id").as_deref(), Some("i-0api"));
    assert_eq!(field(&api, "Profile").as_deref(), Some("default"));
    assert_eq!(field(&api, "Security groups").as_deref(), Some("web"));
    assert!(field(&api, "State").is_some_and(|state| state.starts_with("running, since ")));
    let text = api.text;
    assert!(
        text.contains("team=web") && text.contains("Name=api"),
        "{text}"
    );
    assert!(text.contains("api-cpu-high  ALARM"), "its alarms: {text}");

    // The CPU below: shares of 1, oldest first.
    let series = client
        .call::<ListSeries>(&SeriesListParams {
            view: "machines".into(),
            filter: None,
            item: Some(machine("i-0api")),
            from: None,
            to: None,
        })
        .expect("series");
    let points = &series.series[0].points;
    assert_eq!(points.len(), 2);
    assert!(points[0][0] < points[1][0]);
    assert!(
        (points[0][1] - 0.2).abs() < 1e-9 && (points[1][1] - 0.345).abs() < 1e-9,
        "{points:?}"
    );
    let none = client
        .call::<ListSeries>(&SeriesListParams {
            view: "machines".into(),
            filter: None,
            item: Some(machine("i-0batch")),
            from: None,
            to: None,
        })
        .expect("series");
    assert!(
        none.series.iter().all(|one| one.points.is_empty()),
        "no CPU read: no points"
    );
    client.shutdown();
}

#[test]
fn alarms_ringing_first_to_see_with_reason_and_history() {
    let fixture = Fixture::new(&world());
    let (mut client, _) = started(&fixture);
    let (rows, counts) = list(&mut client, "alarms", None);
    let names: Vec<Value> = rows.iter().map(|row| cell(row, "name")).collect();
    assert_eq!(
        names,
        ["api-cpu-high", "orders-errors", "worker-cpu"],
        "ringing first, then without data"
    );
    assert_eq!(
        counts,
        BTreeMap::from([
            ("All".into(), 3),
            ("Ringing".into(), 1),
            ("No data".into(), 1),
            ("OK".into(), 1)
        ])
    );
    let (ringing, _) = list(&mut client, "alarms", Some("Ringing"));
    let high = id(&["a", "default", "eu-west-1", "api-cpu-high"]);
    assert_eq!(ids(&ringing), std::slice::from_ref(&high));
    let high_row = &ringing[0];
    assert_eq!(word(high_row, "state"), "ALARM");
    assert_eq!(cell(high_row, "metric"), "AWS/EC2 CPUUtilization");
    assert_eq!(cell(high_row, "resource"), "InstanceId=i-0api");
    assert_eq!(tone(high_row).as_deref(), Some("red"));
    let shown = details(&mut client, "alarms", &high);
    assert_eq!(field(&shown, "Condition").as_deref(), Some("Average > 80"));
    assert_eq!(
        field(&shown, "Evaluation").as_deref(),
        Some("2 periods of 300 s")
    );
    let text = shown.text;
    assert!(
        text.contains("Threshold Crossed for api-cpu-high (made up)"),
        "{text}"
    );
    assert!(
        text.contains("arn:aws:sns:eu-west-1:123456789012:ops"),
        "{text}"
    );
    assert!(
        text.contains("Alarm updated from OK to ALARM"),
        "its history: {text}"
    );
    // A history that cannot be read says why, and the rest is shown.
    let mut world = fixture.world();
    world["failing"] = json!({"default eu-west-1 cloudwatch describe-alarm-history":
        "An error occurred (AccessDenied) when calling the DescribeAlarmHistory operation: not for AKIAIOSFODNN7EXAMPLE"});
    fixture.set_world(&world);
    let text = details(&mut client, "alarms", &high).text;
    assert!(
        text.contains("not read: AccessDenied: not for AKIA…"),
        "the key id cut: {text}"
    );
    assert!(!text.contains("AKIAIOSFODNN7EXAMPLE"));
    assert_eq!(
        stats(&mut client, "alarms"),
        [
            ("Ringing".into(), json!(1)),
            ("No data".into(), json!(1)),
            ("OK".into(), json!(1))
        ]
    );
    client.shutdown();
}

#[test]
fn functions_with_their_errors_old_runtimes_and_never_a_variable_s_value() {
    let fixture = Fixture::new(&world());
    let (mut client, _) = started(&fixture);
    let (rows, counts) = rows_when_counted(&mut client);
    let orders = id(&["f", "default", "eu-west-1", "orders"]);
    let thumbnails = id(&["f", "default", "eu-west-1", "thumbnails"]);
    let quiet = id(&["f", "default", "eu-west-1", "quiet"]);
    assert_eq!(
        ids(&rows),
        [orders.clone(), thumbnails.clone(), quiet.clone()]
    );
    let row_of_orders = row(&rows, &orders);
    assert_eq!(cell(row_of_orders, "invocations"), 40.0);
    assert_eq!(cell(row_of_orders, "errors"), 3.0);
    assert_eq!(cell(row_of_orders, "error_rate"), 0.075);
    assert_eq!(cell(row_of_orders, "memory"), "256 MB");
    assert_eq!(tone(row_of_orders).as_deref(), Some("red"));
    assert_eq!(cell(row(&rows, &quiet), "errors"), 0.0, "none in a day: 0");
    assert_eq!(word(row(&rows, &thumbnails), "runtime"), "nodejs16.x");
    assert_eq!(cell(row(&rows, &thumbnails), "runtime")["color"], "yellow");
    assert_eq!(
        counts,
        BTreeMap::from([
            ("All".into(), 3),
            ("Failing".into(), 1),
            ("Old runtimes".into(), 1)
        ])
    );
    let (old, _) = list(&mut client, "functions", Some("Old runtimes"));
    assert_eq!(ids(&old), std::slice::from_ref(&thumbnails));

    let shown = details(&mut client, "functions", &orders);
    assert_eq!(
        field(&shown, "Last 24 h").as_deref(),
        Some("40 invocations, 3 errors")
    );
    let text = shown.text.clone();
    assert!(text.contains("DB_PASSWORD, STAGE"), "the names: {text}");
    assert!(
        text.contains("[ERROR] KeyError: 'id'"),
        "the last hour's logs: {text}"
    );
    let old_one = details(&mut client, "functions", &thumbnails);
    assert_eq!(
        field(&old_one, "Runtime").as_deref(),
        Some("nodejs16.x (deprecated 2024-06-12)")
    );
    assert!(old_one.text.ends_with("none\n"), "an empty log: none");
    let no_group = details(&mut client, "functions", &quiet).text;
    assert!(
        no_group.contains("Logs of the last hour\n  none"),
        "no log group: none, not an error: {no_group}"
    );
    // The value is in no row, no details and no tool answer.
    let mut everything = format!("{rows:?}{shown:?}");
    for view in ["machines", "alarms", "functions", "profiles"] {
        let _ = write!(everything, "{:?}", list(&mut client, view, None));
    }
    assert!(!everything.contains(SECRET_VALUE));
    client.shutdown();
}

fn rows_when_counted(client: &mut Client) -> (Vec<Row>, BTreeMap<String, u64>) {
    rows_when(client, "functions", |rows| rows.len() == 3);
    list(client, "functions", None)
}

#[test]
fn several_profiles_show_as_a_tree_and_a_signed_out_one_says_how_to_sign_in() {
    let fixture = Fixture::new(&world());
    let (mut client, _) = started(&fixture);
    let (profiles, counts) = list(&mut client, "profiles", None);
    assert_eq!(
        ids(&profiles),
        ["default", "expired", "nokeys", "work"],
        "default first"
    );
    assert_eq!(word(row(&profiles, "default"), "shown"), "yes");
    assert_eq!(word(row(&profiles, "default"), "state"), "signed in");
    assert_eq!(cell(row(&profiles, "default"), "account"), "123456789012");
    assert_eq!(cell(row(&profiles, "default"), "identity"), "user/ana");
    assert_eq!(cell(row(&profiles, "work"), "sign_in"), "SSO");
    assert_eq!(cell(row(&profiles, "default"), "sign_in"), "keys");
    assert_eq!(
        word(row(&profiles, "work"), "state"),
        "not shown (w shows it)"
    );
    assert_eq!(counts["Shown"], 1);

    for name in ["work", "expired", "nokeys"] {
        let done = act(&mut client, "profiles", "show", &[name]).expect("shown");
        assert_eq!(done.note.as_deref(), Some(&*format!("{name} is shown")));
    }
    let kept: Vec<String> = serde_json::from_str(
        &std::fs::read_to_string(fixture.folder.path().join("data").join("shown.json"))
            .expect("kept"),
    )
    .expect("JSON");
    assert_eq!(
        kept,
        ["default", "expired", "work", "nokeys"],
        "in the CLI's order, then the newest"
    );
    let rows = rows_when(&mut client, "machines", |rows| {
        rows.iter()
            .any(|row| row.id == id(&["m", "work", "us-east-1", "i-0work"]))
            && rows
                .iter()
                .any(|row| row.id == id(&["p", "expired"]) && word(row, "state").contains("SSO"))
    });
    let default_row = row(&rows, &id(&["p", "default"]));
    assert_eq!(cell(default_row, "name"), "default (123456789012)");
    let region = row(&rows, &id(&["g", "default", "eu-west-1"]));
    assert_eq!(parent(region), Some(id(&["p", "default"])));
    assert_eq!(
        parent(row(&rows, &machine("i-0api"))),
        Some(id(&["g", "default", "eu-west-1"]))
    );
    let expired = row(&rows, &id(&["p", "expired"]));
    assert_eq!(
        word(expired, "state"),
        "SSO signed out: press l in Profiles to sign in"
    );
    assert_eq!(tone(expired).as_deref(), Some("red"));
    let nokeys = row(&rows, &id(&["p", "nokeys"]));
    assert_eq!(
        word(nokeys, "state"),
        "no credentials for this profile (aws configure)"
    );
    let (profiles, counts) = list(&mut client, "profiles", None);
    assert_eq!(counts["Signed out"], 1);
    assert_eq!(
        cell(row(&profiles, "work"), "identity"),
        "assumed-role/Admin/ana"
    );
    let (signed_out, _) = list(&mut client, "profiles", Some("Signed out"));
    assert_eq!(ids(&signed_out), ["expired"]);
    let hint = details(&mut client, "profiles", "expired").text;
    assert!(hint.contains("aws sso login"), "{hint}");

    // l: aws sso login in a tab, for an SSO profile only.
    let tab = act(&mut client, "profiles", "login", &["expired"])
        .expect("a tab")
        .tab
        .expect("tab");
    assert_eq!(tab.title, "Sign in: expired");
    assert!(
        tab.command.ends_with(&[
            "--profile".into(),
            "expired".into(),
            "sso".into(),
            "login".into()
        ]),
        "{:?}",
        tab.command
    );
    let refused = act(&mut client, "profiles", "login", &["default"]).expect_err("keys");
    assert!(format!("{refused:#}").contains("default does not sign in with SSO"));

    // Hidden again: its rows go.
    act(&mut client, "profiles", "show", &["work"]).expect("hidden");
    rows_when(&mut client, "machines", |rows| {
        rows.iter()
            .all(|row| row.id.split(SEP).nth(1) != Some("work"))
    });
    client.shutdown();
}

#[test]
fn start_stop_and_reboot_go_to_each_machine_s_profile_and_region_once() {
    let fixture = Fixture::new(&world());
    let (mut client, _) = started(&fixture);
    act(&mut client, "profiles", "show", &["work"]).expect("shown");
    rows_when(&mut client, "machines", |rows| {
        rows.iter()
            .any(|row| row.id == id(&["m", "work", "us-east-1", "i-0work"]))
    });
    let work = id(&["m", "work", "us-east-1", "i-0work"]);
    let region_row = id(&["g", "default", "eu-west-1"]);
    let done = act(
        &mut client,
        "machines",
        "stop",
        &[&machine("i-0api"), &machine("i-0batch"), &work, &region_row],
    )
    .expect("stopped");
    let note = done.note.unwrap_or_default();
    assert!(note.starts_with("Stopping: "), "{note}");
    assert!(
        note.contains("api (i-0api), i-0batch (default, eu-west-1)"),
        "{note}"
    );
    assert!(note.contains("jump (i-0work) (work, us-east-1)"), "{note}");
    let stops: Vec<String> = fixture
        .calls()
        .into_iter()
        .filter(|call| call.contains("stop-instances"))
        .collect();
    assert_eq!(stops.len(), 2, "one call a place: {stops:?}");
    assert!(
        stops.iter().any(
            |call| call.starts_with("--profile default --region eu-west-1")
                && call.ends_with("--instance-ids i-0api i-0batch")
        ),
        "{stops:?}"
    );
    assert!(
        stops
            .iter()
            .any(|call| call.starts_with("--profile work --region us-east-1")
                && call.ends_with("--instance-ids i-0work")),
        "{stops:?}"
    );
    let rows = rows_when(&mut client, "machines", |rows| {
        rows.iter()
            .any(|row| row.id == machine("i-0api") && word(row, "state") == "stopping")
    });
    assert_eq!(
        cell(row(&rows, &machine("i-0api")), "state")["color"],
        "yellow"
    );

    act(&mut client, "machines", "start", &[&machine("i-0batch")]).expect("started");
    act(&mut client, "machines", "reboot", &[&machine("i-0worker")]).expect("rebooted");
    let calls = fixture.calls();
    assert!(
        calls
            .iter()
            .any(|call| call.ends_with("start-instances --instance-ids i-0batch"))
    );
    assert!(
        calls
            .iter()
            .any(|call| call.ends_with("reboot-instances --instance-ids i-0worker"))
    );
    let refused = act(&mut client, "machines", "start", &[&region_row]).expect_err("no machine");
    assert!(format!("{refused:#}").contains("Put the cursor on a machine"));

    // AWS refusing says why, and nothing else is claimed.
    let mut world = fixture.world();
    world["failing"] = json!({"default eu-west-1 ec2 start-instances":
        "An error occurred (UnauthorizedOperation) when calling the StartInstances operation: You are not authorized to perform this operation."});
    fixture.set_world(&world);
    let refused =
        act(&mut client, "machines", "start", &[&machine("i-0batch")]).expect_err("refused");
    assert!(
        format!("{refused:#}").contains(
            "i-0batch (default, eu-west-1): UnauthorizedOperation: You are not authorized"
        ),
        "{refused:#}"
    );
    client.shutdown();
}

#[test]
fn a_shell_needs_a_running_machine_and_the_console_opens_each_row_s_page() {
    let fixture = Fixture::new(&world());
    let (mut client, host) = started(&fixture);
    let refused =
        act(&mut client, "machines", "shell", &[&machine("i-0batch")]).expect_err("stopped");
    assert!(format!("{refused:#}").contains("i-0batch is not running"));
    // Whether it opens depends on the Session Manager plugin on this machine: either a tab with
    // the session, or the words saying what is missing.
    match act(&mut client, "machines", "shell", &[&machine("i-0api")]) {
        Ok(done) => {
            let tab = done.tab.expect("a tab");
            assert!(tab.command.ends_with(&[
                "ssm".into(),
                "start-session".into(),
                "--target".into(),
                "i-0api".into()
            ]));
        }
        Err(error) => assert!(
            format!("{error:#}").contains("session-manager-plugin"),
            "{error:#}"
        ),
    }
    // Each as the person presses T (UnifyTerm opens a page just after the person's action).
    host.acted();
    act(&mut client, "machines", "console", &[&machine("i-0api")]).expect("opened");
    host.acted();
    act(
        &mut client,
        "alarms",
        "console",
        &[&id(&["a", "default", "eu-west-1", "api-cpu-high"])],
    )
    .expect("opened");
    host.acted();
    act(
        &mut client,
        "functions",
        "console",
        &[&id(&["f", "default", "eu-west-1", "orders"])],
    )
    .expect("opened");
    let opened: Vec<String> = host
        .opens()
        .into_iter()
        .filter_map(|open| match open {
            Open::Url(url) => Some(url),
            Open::Path(_) => None,
        })
        .collect();
    assert_eq!(
        opened,
        [
            "https://eu-west-1.console.aws.amazon.com/ec2/home?region=eu-west-1#InstanceDetails:instanceId=i-0api",
            "https://eu-west-1.console.aws.amazon.com/cloudwatch/home?region=eu-west-1#alarmsV2:alarm/api-cpu-high",
            "https://eu-west-1.console.aws.amazon.com/lambda/home?region=eu-west-1#/functions/orders",
        ]
    );
    client.shutdown();
}

#[test]
fn a_function_s_logs_come_as_they_are_written_until_closed() {
    let fixture = Fixture::new(&world());
    let (mut client, _) = started(&fixture);
    let orders = id(&["f", "default", "eu-west-1", "orders"]);
    let done = act(&mut client, "functions", "logs", &[&orders]).expect("opened");
    assert_eq!(
        done.open.map(|open| (open.view, open.item)),
        Some(("logs".into(), orders.clone()))
    );
    let opened = client
        .call::<OpenLog>(&LogOpenParams {
            view: "logs".into(),
            item: Some(orders.clone()),
            filter: None,
            since: None,
        })
        .expect("opened");
    assert_eq!(opened.title, "orders");
    std::fs::write(
        fixture.dir().join("tail-more"),
        "2026-12-10T19:00:00.000000+00:00 2026/12/10/[$LATEST]abc WARN slow made-up call\n",
    )
    .expect("written");
    let mut lines = Vec::new();
    let until = Instant::now() + WAIT;
    while lines.len() < 3 && Instant::now() < until {
        for notice in client.notices(Duration::from_millis(200)) {
            if let Notice::LogLines(told) = notice {
                assert_eq!(told.stream, opened.stream);
                lines.extend(told.lines);
            }
        }
    }
    let texts: Vec<&str> = lines.iter().map(|line| line.text.as_str()).collect();
    assert_eq!(
        texts,
        [
            "START RequestId: made-up-1",
            "[ERROR] KeyError: 'id'",
            "WARN slow made-up call"
        ]
    );
    let levels: Vec<String> = lines
        .iter()
        .map(|line| format!("{:?}", line.level))
        .collect();
    assert_eq!(levels[0], "None");
    assert!(
        levels[1].contains("Error") && levels[2].contains("Warn"),
        "{levels:?}"
    );
    client
        .call::<CloseLog>(&LogCloseParams {
            stream: opened.stream,
        })
        .expect("closed");
    let refused =
        act(&mut client, "functions", "logs", &[&machine("i-0api")]).expect_err("a machine");
    assert!(format!("{refused:#}").contains("Put the cursor on a function"));

    // A function never run has no log group: the log ends, saying so in AWS's words.
    let opened = client
        .call::<OpenLog>(&LogOpenParams {
            view: "logs".into(),
            item: Some(id(&["f", "default", "eu-west-1", "quiet"])),
            filter: None,
            since: None,
        })
        .expect("opened");
    let until = Instant::now() + WAIT;
    let why = loop {
        let ended = client
            .notices(Duration::from_millis(200))
            .into_iter()
            .find_map(|notice| match notice {
                Notice::LogEnded(ended) if ended.stream == opened.stream => Some(ended.why),
                _ => None,
            });
        if let Some(why) = ended {
            break why;
        }
        assert!(Instant::now() < until, "no end told");
    };
    assert_eq!(
        why,
        "The log ended: ResourceNotFoundException: The specified log group does not exist."
    );
    client.shutdown();
}

/// Two functions' logs followed at once (`ut plugin serve` opens one for each web page): each
/// stream has its own function's lines, and closing one leaves the other followed.
/// Started for the web page beside the window: it says so, shares the shown profiles with
/// the window (each run's change kept, none lost to the other's copy), reads a profile the window
/// showed, reads again on refresh, follows a log from after `since`, and tells nothing but the log.
#[test]
#[allow(clippy::too_many_lines)]
fn a_run_for_the_web_page_shares_the_shown_profiles_and_reads_when_asked() {
    use ut_testkit::web::{WebRun, methods};
    let fixture = Fixture::new(&world());
    let (mut window, _) = started(&fixture);
    let settings = fixture.settings(json!({"refresh_seconds": 600}));
    let mut web = WebRun::start(
        Path::new(&plugin()),
        &fixture.folder.path().join("data"),
        &settings,
    );
    assert_eq!(web.manifest["startedFor"], "web");
    let web_ids = |web: &mut WebRun, view: &str| -> Vec<String> {
        web.call("rows/list", &json!({"view": view}))
            .expect("listed")["rows"]
            .as_array()
            .expect("rows")
            .iter()
            .filter_map(|row| row["id"].as_str().map(str::to_owned))
            .collect()
    };
    assert_eq!(web_ids(&mut web, "machines").len(), 3, "read when asked");

    // Shown in turn by the window, the web page, the window: every one kept.
    act(&mut window, "profiles", "show", &["work"]).expect("shown");
    // A profile the window showed: read by the web page at once, though within its refresh.
    assert!(
        web_ids(&mut web, "machines").contains(&id(&["m", "work", "us-east-1", "i-0work"])),
        "a profile the window showed is read"
    );
    let done = web
        .call(
            "action/run",
            &json!({"action": "show", "view": "profiles", "item": "nokeys"}),
        )
        .expect("shown from the web page");
    assert_eq!(done["note"], "nokeys is shown");
    act(&mut window, "profiles", "show", &["expired"]).expect("shown");
    let kept: BTreeSet<String> = serde_json::from_str(
        &std::fs::read_to_string(fixture.folder.path().join("data").join("shown.json"))
            .expect("kept"),
    )
    .expect("JSON");
    assert_eq!(
        kept,
        BTreeSet::from(["default", "work", "nokeys", "expired"].map(str::to_owned))
    );

    // A machine started meanwhile: kept within the refresh, read on refresh. (Listed first: the
    // profile the window showed last is read now.)
    web_ids(&mut web, "machines");
    let mut later = world();
    later["places"]["default eu-west-1"]["instances"]
        .as_array_mut()
        .expect("instances")
        .push(instance("i-0later", Some("later"), "running", "t3.micro"));
    fixture.set_world(&later);
    assert!(
        !web_ids(&mut web, "machines").contains(&machine("i-0later")),
        "kept within the refresh"
    );
    web.call(
        "action/run",
        &json!({"action": "refresh", "view": "profiles"}),
    )
    .expect("refreshed");
    assert!(
        web_ids(&mut web, "machines").contains(&machine("i-0later")),
        "read again on refresh"
    );

    // A log opened again after its first line: only the lines after it.
    let first = world()["places"]["default eu-west-1"]["logs"]["orders"][0]["timestamp"]
        .as_i64()
        .expect("its time");
    let opened = web
        .call(
            "log/open",
            &json!({"view": "logs", "item": id(&["f", "default", "eu-west-1", "orders"]),
                    "since": first}),
        )
        .expect("opened");
    let stream = opened["stream"].clone();
    let mut texts = Vec::new();
    let until = Instant::now() + WAIT;
    while texts.is_empty() {
        assert!(Instant::now() < until, "the log told nothing");
        for notice in web.notices(Duration::from_millis(200)) {
            assert_eq!(notice["method"], "log/lines", "only the log is told");
            if notice["params"]["stream"] == stream {
                for line in notice["params"]["lines"].as_array().expect("lines") {
                    texts.push(line["text"].as_str().unwrap_or_default().to_owned());
                }
            }
        }
    }
    assert_eq!(texts, ["[ERROR] KeyError: 'id'"]);
    assert!(
        fixture
            .calls()
            .iter()
            .any(|call| call.contains("--since 20") && call.contains("logs tail")),
        "the CLI asked from that time"
    );
    web.call("log/close", &json!({"stream": stream}))
        .expect("closed");
    assert_eq!(
        methods(&web.notices(Duration::from_secs(1))),
        Vec::<String>::new()
    );
    window.shutdown();
}

#[test]
fn two_logs_followed_at_once_keep_their_own_lines_and_close_apart() {
    let mut world = world();
    world["places"]["default eu-west-1"]["logs"]["thumbnails"] =
        json!([event(28, "thumbnail made")]);
    let fixture = Fixture::new(&world);
    let (mut client, _) = started(&fixture);
    let open = |client: &mut Client, name: &str| {
        client
            .call::<OpenLog>(&LogOpenParams {
                view: "logs".into(),
                item: Some(id(&["f", "default", "eu-west-1", name])),
                filter: None,
                since: None,
            })
            .expect("opened")
            .stream
    };
    let orders = open(&mut client, "orders");
    let thumbnails = open(&mut client, "thumbnails");
    assert_ne!(orders, thumbnails, "two streams");
    let mut told: std::collections::BTreeMap<String, Vec<String>> =
        std::collections::BTreeMap::new();
    let take = |client: &mut Client, told: &mut std::collections::BTreeMap<String, Vec<String>>| {
        for notice in client.notices(Duration::from_millis(200)) {
            if let Notice::LogLines(lines) = notice {
                told.entry(lines.stream)
                    .or_default()
                    .extend(lines.lines.into_iter().map(|line| line.text));
            }
        }
    };
    let has = |told: &std::collections::BTreeMap<String, Vec<String>>, stream: &str, text: &str| {
        told.get(stream)
            .is_some_and(|texts| texts.iter().any(|told| told == text))
    };
    let until = Instant::now() + WAIT;
    while !(has(&told, &orders, "[ERROR] KeyError: 'id'")
        && has(&told, &thumbnails, "thumbnail made"))
    {
        assert!(Instant::now() < until, "both read in time: {told:?}");
        take(&mut client, &mut told);
    }
    assert!(!has(&told, &orders, "thumbnail made"), "{told:?}");
    assert!(
        !has(&told, &thumbnails, "START RequestId: made-up-1"),
        "{told:?}"
    );

    // A line both tails print later comes to each stream once.
    let line =
        |text: &str| format!("2026-12-10T19:00:00.000000+00:00 2026/12/10/[$LATEST]abc {text}\n");
    std::fs::write(fixture.dir().join("tail-more"), line("both later")).expect("written");
    let until = Instant::now() + WAIT;
    while !(has(&told, &orders, "both later") && has(&told, &thumbnails, "both later")) {
        assert!(Instant::now() < until, "both told in time: {told:?}");
        take(&mut client, &mut told);
    }

    // One closed: the other is still followed, the closed one told nothing more.
    client
        .call::<CloseLog>(&LogCloseParams {
            stream: orders.clone(),
        })
        .expect("closed");
    take(&mut client, &mut told);
    let orders_before = told.get(&orders).map_or(0, Vec::len);
    std::fs::write(
        fixture.dir().join("tail-more"),
        format!("{}{}", line("both later"), line("after close")),
    )
    .expect("written");
    let until = Instant::now() + WAIT;
    while !has(&told, &thumbnails, "after close") {
        assert!(Instant::now() < until, "the open one still told: {told:?}");
        take(&mut client, &mut told);
    }
    std::thread::sleep(Duration::from_millis(500));
    take(&mut client, &mut told);
    assert_eq!(
        told.get(&orders).map_or(0, Vec::len),
        orders_before,
        "the closed stream told nothing more: {told:?}"
    );
    client
        .call::<CloseLog>(&LogCloseParams { stream: thumbnails })
        .expect("closed");
    client.shutdown();
}

#[test]
fn agents_read_and_get_logs_but_change_nothing() {
    let fixture = Fixture::new(&world());
    let (mut client, _) = fixture.start(StartedFor::Tools, json!({}));
    let (rows, _) = list(&mut client, "machines", None);
    assert_eq!(rows.len(), 3, "read when asked: {rows:?}");
    let (failed, text) = tool(
        &mut client,
        "logs",
        json!({"function": "orders", "minutes": "45"}),
    );
    assert!(!failed, "{text}");
    assert!(
        text.starts_with("Log events of orders (default, eu-west-1), the last 45 minutes"),
        "{text}"
    );
    assert!(text.contains("[ERROR] KeyError: 'id'"));
    let (failed, text) = tool(&mut client, "logs", json!({"function": "missing"}));
    assert!(failed);
    assert!(
        text.contains("No function missing in the profiles shown"),
        "{text}"
    );
    let (failed, text) = tool(&mut client, "logs", json!({}));
    assert!(failed && text.contains("Name the function"), "{text}");
    let refused = act(&mut client, "machines", "stop", &[&machine("i-0api")]).expect_err("agents");
    assert!(format!("{refused:#}").contains("Agents only read here"));
    assert!(
        !fixture
            .calls()
            .iter()
            .any(|call| call.contains("stop-instances"))
    );
    let detail = details(
        &mut client,
        "functions",
        &id(&["f", "default", "eu-west-1", "orders"]),
    );
    assert!(!format!("{detail:?}").contains(SECRET_VALUE));
    assert!(
        !fixture
            .folder
            .path()
            .join("data")
            .join("shown.json")
            .exists(),
        "nothing written"
    );
    client.shutdown();
}

#[test]
fn a_region_that_fails_or_is_cut_says_so_and_the_others_are_shown() {
    let mut world = world();
    world["places"]["default eu-west-1"]["cut"] = json!(true);
    world["failing"] = json!({"default us-east-1 ec2 describe-instances":
        "Could not connect to the endpoint URL: \"https://ec2.us-east-1.amazonaws.com/\""});
    world["places"]["default us-east-1"] = json!({"instances": [], "alarms": [], "functions": []});
    let fixture = Fixture::new(&world);
    let (mut client, _) = fixture.start(StartedFor::Window, json!({"regions": ["us-east-1"]}));
    let rows = rows_when(&mut client, "machines", |rows| rows.len() >= 4);
    let failing = row(&rows, &id(&["g", "default", "us-east-1"]));
    assert_eq!(
        word(failing, "state"),
        "Could not connect to the endpoint URL: \"https://ec2.us-east-1.amazonaws.com/\""
    );
    assert_eq!(tone(failing).as_deref(), Some("red"));
    let cut = row(&rows, &id(&["g", "default", "eu-west-1"]));
    assert_eq!(word(cut, "state"), "the first 1000 only");
    assert_eq!(
        parent(row(&rows, &machine("i-0api"))),
        Some(id(&["g", "default", "eu-west-1"]))
    );
    // The other lists of the failing region are read.
    let (alarms, _) = list(&mut client, "alarms", None);
    assert!(
        alarms
            .iter()
            .all(|row| !row.id.contains("us-east-1") || parent(row).is_none()),
        "{alarms:?}"
    );
    client.shutdown();
}

#[test]
fn no_aws_cli_says_where_to_get_it() {
    let fixture = Fixture::new(&world());
    // Named in the settings but not there: said as the profiles are listed.
    let (mut client, _) = fixture.start(
        StartedFor::Window,
        json!({"aws": "surely-no-such-aws-here"}),
    );
    let until = Instant::now() + WAIT;
    let error = loop {
        let asked = client.call::<ListRows>(&ItemsListParams {
            view: "profiles".into(),
            filter: None,
            query: None,
            cursor: None,
        });
        match asked {
            Err(error) => break format!("{error:#}"),
            Ok(_) if Instant::now() < until => std::thread::sleep(Duration::from_millis(100)),
            Ok(rows) => panic!("no error: {rows:?}"),
        }
    };
    assert!(error.contains("surely-no-such-aws-here"), "{error}");
    client.shutdown();
    // No program found (here: the setting names none; PATH without aws reads the same): where
    // to get it, on every view and in the status line.
    let (mut client, _) = fixture.start(StartedFor::Window, json!({"aws": []}));
    for view in ["machines", "profiles"] {
        let error = client
            .call::<ListRows>(&ItemsListParams {
                view: view.into(),
                filter: None,
                query: None,
                cursor: None,
            })
            .map(|_| ())
            .expect_err("no CLI");
        assert!(
            format!("{error:#}").contains("https://aws.amazon.com/cli/"),
            "{error:#}"
        );
    }
    client.shutdown();
}

#[test]
fn words_in_chinese() {
    let fixture = Fixture::new(&world());
    let (mut client, _) = fixture.start_in(StartedFor::Window, json!({}), "zh-CN");
    let rows = rows_when(&mut client, "machines", |rows| rows.len() == 3);
    assert_eq!(word(row(&rows, &machine("i-0api")), "state"), "运行中");
    assert_eq!(word(row(&rows, &machine("i-0batch")), "state"), "已停止");
    let (_, counts) = list(&mut client, "machines", Some("有问题"));
    assert_eq!(counts["有问题"], 2);
    let (failed, text) = tool(&mut client, "logs", json!({}));
    assert!(failed && text.contains("说明是哪个函数"), "{text}");
    let (alarms, _) = list(&mut client, "alarms", Some("告警中"));
    assert_eq!(word(&alarms[0], "state"), "告警");
    client.shutdown();
}

#[test]
fn regions_all_reads_each_region_the_account_has() {
    let mut world = world();
    world["places"]["default us-east-1"] = json!({
        "instances": [instance("i-0east", Some("east"), "running", "t3.micro")],
        "statuses": [], "alarms": [], "functions": []
    });
    let fixture = Fixture::new(&world);
    let (mut client, _) = fixture.start(StartedFor::Window, json!({"regions": "all"}));
    let rows = rows_when(&mut client, "machines", |rows| {
        rows.iter()
            .any(|row| row.id == id(&["m", "default", "us-east-1", "i-0east"]))
    });
    // One profile, two regions: the regions are the top rows, the machines under them.
    assert_eq!(
        parent(row(&rows, &id(&["g", "default", "us-east-1"]))),
        None
    );
    assert_eq!(
        parent(row(&rows, &machine("i-0api"))),
        Some(id(&["g", "default", "eu-west-1"]))
    );
    assert!(
        fixture
            .calls()
            .iter()
            .any(|call| call.contains("ec2 describe-regions")),
        "asked the account"
    );
    client.shutdown();
}

#[test]
fn a_slow_aws_holds_the_details_no_longer_than_their_bound() {
    let fixture = Fixture::new(&world());
    let (mut client, _) = started(&fixture);
    std::fs::write(fixture.dir().join("slow"), "9000").expect("written");
    let began = Instant::now();
    let shown = details(
        &mut client,
        "alarms",
        &id(&["a", "default", "eu-west-1", "api-cpu-high"]),
    );
    let took = began.elapsed();
    assert!(took < Duration::from_millis(8_500), "took {took:?}");
    assert!(
        shown
            .text
            .contains("Threshold Crossed for api-cpu-high (made up)"),
        "what was read is shown: {}",
        shown.text
    );
    assert!(
        shown.text.contains("not read"),
        "the history says why: {}",
        shown.text
    );
    client.shutdown();
}

#[test]
fn the_cli_gets_an_http_proxy_no_pager_and_no_prompt() {
    let fixture = Fixture::new(&world());
    let told = |fixture: &Fixture| -> Value {
        serde_json::from_str(
            &std::fs::read_to_string(fixture.dir().join("env.json")).expect("told"),
        )
        .expect("JSON")
    };
    let (mut client, _) = fixture.start_through(
        StartedFor::Window,
        json!({}),
        "en",
        Some("http://proxy.example:3128"),
    );
    rows_when(&mut client, "machines", |rows| rows.len() == 3);
    let env = told(&fixture);
    assert_eq!(env["HTTPS_PROXY"], "http://proxy.example:3128");
    assert_eq!(env["AWS_PAGER"], "");
    assert_eq!(env["AWS_CLI_AUTO_PROMPT"], "off");
    client.shutdown();
    // A SOCKS proxy the CLI cannot use: the environment's own is left as it is.
    let fixture = Fixture::new(&world());
    let (mut client, _) = fixture.start_through(
        StartedFor::Window,
        json!({}),
        "en",
        Some("socks5://proxy.example:1080"),
    );
    rows_when(&mut client, "machines", |rows| rows.len() == 3);
    let inherited = std::env::var("HTTPS_PROXY").ok();
    assert_eq!(told(&fixture)["HTTPS_PROXY"].as_str(), inherited.as_deref());
    client.shutdown();
}

#[test]
fn the_profiles_shown_are_kept_for_the_next_start() {
    let fixture = Fixture::new(&world());
    let (mut client, _) = started(&fixture);
    act(&mut client, "profiles", "show", &["work"]).expect("shown");
    act(&mut client, "profiles", "show", &["default"]).expect("hidden");
    client.shutdown();
    let (mut client, _) = fixture.start(StartedFor::Window, json!({}));
    let rows = rows_when(&mut client, "machines", |rows| {
        rows.iter()
            .any(|row| row.id == id(&["m", "work", "us-east-1", "i-0work"]))
    });
    assert!(
        rows.iter()
            .all(|row| row.id.split(SEP).nth(1) != Some("default")),
        "default hidden: {rows:?}"
    );
    let (_, counts) = list(&mut client, "profiles", None);
    assert_eq!(counts["Shown"], 1);
    client.shutdown();
}

#[test]
fn an_agent_names_the_place_when_a_function_is_in_two() {
    let mut world = world();
    world["places"]["work us-east-1"]["functions"] = json!([function("orders", "python3.12")]);
    world["places"]["work us-east-1"]["logs"] = json!({"orders": [event(3, "from work")]});
    let fixture = Fixture::new(&world);
    let data = fixture.folder.path().join("data");
    std::fs::create_dir_all(&data).expect("its folder");
    std::fs::write(data.join("shown.json"), r#"["default", "work"]"#).expect("written");
    let (mut client, _) = fixture.start(StartedFor::Tools, json!({}));
    let (failed, text) = tool(&mut client, "logs", json!({"function": "orders"}));
    assert!(failed, "{text}");
    assert!(
        text.contains("default eu-west-1, work us-east-1"),
        "both places named: {text}"
    );
    let (failed, text) = tool(
        &mut client,
        "logs",
        json!({"function": "orders", "profile": "work"}),
    );
    assert!(!failed, "{text}");
    assert!(
        text.contains("from work") && !text.contains("KeyError"),
        "{text}"
    );
    client.shutdown();
}

#[test]
fn one_profile_stays_shown() {
    let fixture = Fixture::new(&world());
    let (mut client, _) = started(&fixture);
    // The last shown is not hidden: the views would show nothing, and the next start show it
    // again.
    let refused = act(&mut client, "profiles", "show", &["default"]).expect_err("the last");
    assert!(
        format!("{refused:#}").contains("default is the only profile shown"),
        "{refused:#}"
    );
    let (_, counts) = list(&mut client, "profiles", None);
    assert_eq!(counts["Shown"], 1);
    client.shutdown();

    // Kept names no profile listed now (renamed in the CLI's files): the first rule again.
    let fixture = Fixture::new(&world());
    let data = fixture.folder.path().join("data");
    std::fs::create_dir_all(&data).expect("its folder");
    std::fs::write(data.join("shown.json"), r#"["gone-since"]"#).expect("written");
    let (mut client, _) = started(&fixture);
    let (profiles, counts) = list(&mut client, "profiles", None);
    assert_eq!(counts["Shown"], 1);
    assert_eq!(word(row(&profiles, "default"), "shown"), "yes");
    client.shutdown();
}

#[test]
fn no_profiles_says_what_to_run() {
    let fixture = Fixture::new(&json!({"profiles": {}}));
    let (mut client, _) = fixture.start(StartedFor::Window, json!({}));
    let until = Instant::now() + WAIT;
    let status = loop {
        let told = client
            .notices(Duration::from_millis(200))
            .into_iter()
            .filter_map(|notice| match notice {
                Notice::Status(status) => Some(status.text),
                _ => None,
            })
            .next_back();
        if let Some(text) = told.filter(|text| !text.starts_with("Reading")) {
            break text;
        }
        assert!(Instant::now() < until, "no status told");
    };
    assert_eq!(
        status,
        "No AWS profiles: run aws configure or aws configure sso"
    );
    let (rows, _) = list(&mut client, "machines", None);
    assert!(rows.is_empty(), "{rows:?}");
    let (profiles, counts) = list(&mut client, "profiles", None);
    assert_eq!(profiles.len(), 0);
    assert_eq!(counts["All"], 0);
    client.shutdown();
}

#[test]
fn the_same_world_reads_the_same_every_time() {
    let fixture = Fixture::new(&world());
    let mut runs = Vec::new();
    for _ in 0..2 {
        let (mut client, _) = started(&fixture);
        rows_when(&mut client, "functions", |rows| rows.len() == 3);
        let mut seen = String::new();
        for view in ["machines", "alarms", "functions", "profiles"] {
            for filter in [None, Some("All")] {
                let (rows, counts) = list(&mut client, view, filter);
                let _ = write!(
                    seen,
                    "{}{:?}",
                    serde_json::to_string(&rows).expect("JSON"),
                    counts
                );
            }
            if view != "profiles" {
                let _ = write!(seen, "{:?}", stats(&mut client, view));
            }
        }
        let _ = write!(
            seen,
            "{:?}",
            details(&mut client, "machines", &machine("i-0api"))
        );
        runs.push(seen);
        client.shutdown();
    }
    assert_eq!(runs[0], runs[1]);
}

/// Waits for the alarms' badge to say `count`.
fn badge_when(client: &mut Client, count: u32) {
    let until = Instant::now() + WAIT;
    loop {
        let told = client
            .notices(Duration::from_millis(200))
            .into_iter()
            .filter_map(|notice| match notice {
                Notice::Badge(badge) if badge.view == "alarms" => Some(badge.count),
                _ => None,
            })
            .next_back();
        if told == Some(count) {
            return;
        }
        assert!(Instant::now() < until, "no badge {count} (last {told:?})");
    }
}

#[test]
fn the_alarms_tab_counts_those_ringing() {
    let fixture = Fixture::new(&world());
    let (mut client, _) = fixture.start(StartedFor::Window, json!({}));
    badge_when(&mut client, 1);
    let mut world = fixture.world();
    world["places"]["default eu-west-1"]["alarms"][0]["StateValue"] = json!("OK");
    fixture.set_world(&world);
    act(&mut client, "alarms", "refresh", &[]).expect("read again");
    badge_when(&mut client, 0);
    client.shutdown();
}

#[test]
fn the_cpu_chart_s_range_picks_its_points() {
    let mut world = world();
    world["places"]["default eu-west-1"]["metrics"]["i-0api"]["CPUUtilization"] = json!([
        [iso(now() - 120 * MINUTE), 50.0],
        [iso(now() - 10 * MINUTE), 34.5]
    ]);
    let fixture = Fixture::new(&world);
    let (mut client, _) = started(&fixture);
    let mut points_from = |from: Option<i64>| {
        client
            .call::<ListSeries>(&SeriesListParams {
                view: "machines".into(),
                filter: None,
                item: Some(machine("i-0api")),
                from,
                to: None,
            })
            .expect("series")
            .series[0]
            .points
            .clone()
    };
    assert_eq!(points_from(None).len(), 2, "3 hours");
    let last_hour = points_from(Some(now() - 60 * MINUTE));
    assert_eq!(last_hour.len(), 1, "1 hour: {last_hour:?}");
    assert!((last_hour[0][1] - 0.345).abs() < 1e-9);
    let reads = fixture
        .calls()
        .iter()
        .filter(|call| call.contains("get-metric-data") && call.contains("CPUUtilization"))
        .count();
    assert_eq!(reads, 1, "read once, kept for both ranges");
    // The periods asked: 5 minutes for the CPU, one day for the functions' sums.
    let calls = fixture.calls();
    assert!(
        calls
            .iter()
            .any(|call| call.contains("CPUUtilization") && call.contains(r#""Period":300"#))
    );
    assert!(
        calls
            .iter()
            .any(|call| call.contains("Invocations") && call.contains(r#""Period":86400"#))
    );
    client.shutdown();
}

#[test]
fn background_reads_run_eight_aws_at_most() {
    let mut world = world();
    let mut shown = vec![json!("default")];
    for n in 1..=6 {
        let name = format!("team{n}");
        world["profiles"][&name] = json!({"config": {"region": "eu-west-1"},
            "identity": {"Account": format!("10000000000{n}"), "Arn": "arn:aws:iam::1:user/made-up"}});
        world["places"][format!("{name} eu-west-1")] =
            json!({"instances": [instance(&format!("i-0t{n}"), None, "running", "t3.micro")]});
        shown.push(json!(name));
    }
    let fixture = Fixture::new(&world);
    let data = fixture.folder.path().join("data");
    std::fs::create_dir_all(&data).expect("its folder");
    std::fs::write(data.join("shown.json"), Value::Array(shown).to_string()).expect("written");
    std::fs::write(fixture.dir().join("slow"), "300").expect("written");
    let (mut client, _) = fixture.start(StartedFor::Window, json!({}));
    rows_when(&mut client, "machines", |rows| {
        (1..=6).all(|n| rows.iter().any(|row| row.id.ends_with(&format!("i-0t{n}"))))
    });
    let at_once: Vec<usize> = std::fs::read_to_string(fixture.dir().join("at-once.log"))
        .expect("counted")
        .lines()
        .filter_map(|line| line.trim().parse().ok())
        .collect();
    let most = at_once.iter().copied().max().unwrap_or_default();
    let left = std::fs::read_dir(fixture.dir().join("running")).map_or(0, Iterator::count);
    let calls = fixture.calls();
    assert!(
        most <= 8,
        "at most 8 at once: {most}; {at_once:?}; left {left}; calls {calls:#?}"
    );
    assert!(most >= 4, "side by side still: {most}");
    client.shutdown();
}

#[test]
fn a_profile_without_a_region_says_how_to_set_one() {
    let mut world = world();
    world["profiles"]["bare"] = json!({"config": {},
        "identity": {"Account": "1", "Arn": "arn:aws:iam::1:user/made-up"}});
    world["places"]["bare eu-west-1"] =
        json!({"instances": [instance("i-0bare", None, "running", "t3.micro")]});
    let fixture = Fixture::new(&world);
    let data = fixture.folder.path().join("data");
    std::fs::create_dir_all(&data).expect("its folder");
    std::fs::write(data.join("shown.json"), r#"["default", "bare"]"#).expect("written");
    let (mut client, _) = fixture.start(StartedFor::Window, json!({}));
    let rows = rows_when(&mut client, "machines", |rows| {
        rows.iter()
            .any(|row| row.id == id(&["p", "bare"]) && word(row, "state").starts_with("no region"))
    });
    let bare = row(&rows, &id(&["p", "bare"]));
    assert_eq!(
        word(bare, "state"),
        "no region: set one in the profile or the setting regions"
    );
    assert!(
        !fixture
            .calls()
            .iter()
            .any(|call| call.starts_with("--profile bare") && call.contains("describe-instances")),
        "nothing read without a region"
    );
    // With `regions` in the settings, it is read there.
    client.shutdown();
    let (mut client, _) = fixture.start(StartedFor::Window, json!({"regions": ["eu-west-1"]}));
    rows_when(&mut client, "machines", |rows| {
        rows.iter()
            .any(|row| row.id == id(&["g", "bare", "eu-west-1"]))
    });
    client.shutdown();
}

#[test]
fn a_profile_aws_refuses_says_aws_s_words() {
    let mut world = world();
    world["profiles"]["locked"] = json!({"config": {"region": "eu-west-1"},
        "identity": {"Account": "1", "Arn": "x"},
        "refused": "User: arn:aws:iam::1:user/made-up is not authorized (key AKIAIOSFODNN7EXAMPLE)"});
    let fixture = Fixture::new(&world);
    let data = fixture.folder.path().join("data");
    std::fs::create_dir_all(&data).expect("its folder");
    std::fs::write(data.join("shown.json"), r#"["default", "locked"]"#).expect("written");
    let (mut client, _) = fixture.start(StartedFor::Window, json!({}));
    let rows = rows_when(&mut client, "machines", |rows| {
        rows.iter().any(|row| {
            row.id == id(&["p", "locked"]) && word(row, "state").starts_with("AccessDenied")
        }) && rows.iter().any(|row| row.id == machine("i-0api"))
    });
    let locked = row(&rows, &id(&["p", "locked"]));
    assert_eq!(
        word(locked, "state"),
        "AccessDenied: User: arn:aws:iam::1:user/made-up is not authorized (key AKIA…)"
    );
    assert_eq!(tone(locked).as_deref(), Some("red"));
    let (profiles, _) = list(&mut client, "profiles", None);
    assert!(word(row(&profiles, "locked"), "state").starts_with("AccessDenied"));
    // The other profile is read as ever.
    assert!(rows.iter().any(|row| row.id == machine("i-0api")));
    client.shutdown();
}
