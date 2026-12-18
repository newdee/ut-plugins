//! A pretend AWS CLI for the tests: `fake_aws --fake-dir DIR <aws's arguments>`.
//!
//! DIR/world.json holds a made-up AWS:
//! - `profiles`: `{name: {"config": {key: value}, "identity": {"Account", "Arn"}}}`; a profile
//!   without `identity` has no credentials; one named in the list `signed_out` has an expired SSO
//!   token; one with `"refused": "words"` has every call refused by AWS (`AccessDenied`, its words).
//! - `places`: `{"profile region": {"instances", "statuses", "alarms", "functions", "metrics",
//!   "logs", "history", "managed"}}`, each as the CLI gives it (`metrics`: by function, its
//!   `Errors` and `Invocations`, and by machine, its `CPUUtilization` points; `logs`: by function,
//!   its events; `managed`: the machines Systems Manager manages).
//! - `failing`: `{"profile region command": "error words"}` makes that call fail.
//!
//! Each call is added to DIR/calls.jsonl (its arguments), and DIR/env.json holds the proxy, pager
//! and prompt variables the last call had. DIR/slow holds milliseconds to wait
//! before answering. `logs tail --follow` prints the function's events (from `--since` on, when it
//! is a time), then DIR/tail-more's lines as they are added, until stopped.

#![allow(clippy::too_many_lines)]

use std::io::Write as _;
use std::path::{Path, PathBuf};

use serde_json::{Value, json};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (dir, args) = match args.split_first() {
        Some((flag, rest)) if flag == "--fake-dir" && !rest.is_empty() => {
            (PathBuf::from(&rest[0]), rest[1..].to_vec())
        }
        _ => {
            eprintln!("usage: fake_aws --fake-dir DIR ARGS…");
            std::process::exit(2);
        }
    };
    log(&dir, &args);
    let _running = Running::new(&dir);
    // What the environment told the CLI, as the last call had it.
    let told: serde_json::Map<String, Value> = ["HTTPS_PROXY", "AWS_PAGER", "AWS_CLI_AUTO_PROMPT"]
        .iter()
        .filter_map(|name| Some(((*name).to_owned(), json!(std::env::var(name).ok()?))))
        .collect();
    let _ = std::fs::write(dir.join("env.json"), Value::Object(told).to_string());
    if let Ok(slow) = std::fs::read_to_string(dir.join("slow"))
        && let Ok(millis) = slow.trim().parse::<u64>()
    {
        std::thread::sleep(std::time::Duration::from_millis(millis));
    }
    let world: Value = std::fs::read_to_string(dir.join("world.json"))
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or(Value::Null);
    // The options the plugin gives, taken out: what is left is the command.
    let mut profile = String::new();
    let mut region = String::new();
    let mut words: Vec<&str> = Vec::new();
    let mut options: Vec<(String, String)> = Vec::new();
    let mut at = 0;
    while at < args.len() {
        let arg = args[at].as_str();
        let value = args.get(at + 1).cloned().unwrap_or_default();
        match arg {
            "--profile" => profile = value,
            "--region" => region = value,
            "--output" | "--cli-connect-timeout" | "--cli-read-timeout" => {}
            "--instance-ids" => {
                // Its ids, up to the next option (read again by `instance_ids`).
                at += 1;
                while args.get(at).is_some_and(|next| !next.starts_with("--")) {
                    at += 1;
                }
                continue;
            }
            // Options without a value.
            "--include-all-instances" | "--follow" => {
                at += 1;
                continue;
            }
            _ if arg.starts_with("--") => {
                options.push((arg.to_owned(), value));
            }
            _ => {
                words.push(arg);
                at += 1;
                continue;
            }
        }
        at += 2;
    }
    let option = |name: &str| {
        options
            .iter()
            .find(|(one, _)| one == name)
            .map(|(_, value)| value.clone())
    };
    if words.as_slice() == ["configure", "list-profiles"] {
        for name in world["profiles"]
            .as_object()
            .into_iter()
            .flatten()
            .map(|(name, _)| name)
        {
            println!("{name}");
        }
        return;
    }
    if let ["configure", "get", key] = words.as_slice() {
        match world["profiles"][&profile]["config"][*key].as_str() {
            Some(value) => println!("{value}"),
            None => leave(1),
        }
        return;
    }
    let of_profile = &world["profiles"][&profile];
    if of_profile.is_null() {
        fail(&format!(
            "The config profile ({profile}) could not be found"
        ));
    }
    let listed = |key: &str| {
        world[key]
            .as_array()
            .is_some_and(|names| names.iter().any(|name| name == profile.as_str()))
    };
    if listed("signed_out") {
        fail("Error when retrieving token from sso: Token has expired and refresh failed");
    }
    if of_profile["identity"].is_null() {
        fail(
            "Unable to locate credentials. You can configure credentials by running \"aws configure\".",
        );
    }
    if let Some(said) = of_profile["refused"].as_str() {
        fail(&format!(
            "An error occurred (AccessDenied) when calling the {} operation: {said}",
            words.get(1).copied().unwrap_or_default()
        ));
    }
    if words.as_slice() == ["sts", "get-caller-identity"] {
        print(&of_profile["identity"]);
        return;
    }
    if region.is_empty() {
        of_profile["config"]["region"]
            .as_str()
            .unwrap_or_default()
            .clone_into(&mut region);
    }
    if region.is_empty() {
        fail(
            "You must specify a region. You can also configure your region by running \"aws configure\".",
        );
    }
    let command = words.join(" ");
    if let Some(said) = world["failing"][format!("{profile} {region} {command}")].as_str() {
        fail(said);
    }
    let place_key = format!("{profile} {region}");
    let place = &world["places"][&place_key];
    let mut changed = world.clone();
    match words.as_slice() {
        ["ec2", "describe-regions"] => {
            let regions: Vec<&str> = world["places"]
                .as_object()
                .into_iter()
                .flatten()
                .filter_map(|(key, _)| key.strip_prefix(&format!("{profile} ")))
                .collect();
            print(&json!(regions));
        }
        ["ec2", "describe-instances"] => {
            let mut answer = json!({"Reservations": [{"Instances": place["instances"].as_array().cloned().unwrap_or_default()}]});
            if place["cut"] == true {
                answer["NextToken"] = json!("made-up-token");
            }
            print(&answer);
        }
        ["ec2", "describe-instance-status"] => {
            print(
                &json!({"InstanceStatuses": place["statuses"].as_array().cloned().unwrap_or_default()}),
            );
        }
        [
            "ec2",
            verb @ ("start-instances" | "stop-instances" | "reboot-instances"),
        ] => {
            let ids: Vec<String> = instance_ids(&args);
            let to = match *verb {
                "start-instances" => "pending",
                "stop-instances" => "stopping",
                _ => "running",
            };
            if let Some(instances) = changed["places"][&place_key]["instances"].as_array_mut() {
                for instance in instances.iter_mut() {
                    if ids.iter().any(|id| instance["InstanceId"] == id.as_str()) {
                        instance["State"]["Name"] = json!(to);
                    }
                }
            }
            write_world(&dir, &changed);
            print(&json!({"StartingInstances": ids}));
        }
        ["cloudwatch", "describe-alarms"] => {
            print(
                &json!({"MetricAlarms": place["alarms"].as_array().cloned().unwrap_or_default(),
                          "CompositeAlarms": []}),
            );
        }
        ["cloudwatch", "describe-alarm-history"] => {
            let name = option("--alarm-name").unwrap_or_default();
            print(
                &json!({"AlarmHistoryItems": place["history"][&name].as_array().cloned().unwrap_or_default()}),
            );
        }
        ["cloudwatch", "get-metric-data"] => {
            let queries: Value = option("--metric-data-queries")
                .and_then(|text| serde_json::from_str(&text).ok())
                .unwrap_or(Value::Null);
            let results: Vec<Value> = queries
                .as_array()
                .into_iter()
                .flatten()
                .map(|query| {
                    let metric = &query["MetricStat"]["Metric"];
                    let name = metric["MetricName"].as_str().unwrap_or_default();
                    let of = metric["Dimensions"][0]["Value"].as_str().unwrap_or_default();
                    let points = place["metrics"][of][name].as_array().cloned().unwrap_or_default();
                    let times: Vec<Value> = points.iter().map(|point| point[0].clone()).collect();
                    let values: Vec<Value> = points.iter().map(|point| point[1].clone()).collect();
                    json!({"Id": query["Id"], "Timestamps": times, "Values": values, "StatusCode": "Complete"})
                })
                .collect();
            print(&json!({"MetricDataResults": results}));
        }
        ["lambda", "list-functions"] => {
            print(
                &json!({"Functions": place["functions"].as_array().cloned().unwrap_or_default()}),
            );
        }
        ["logs", "filter-log-events"] => {
            let group = option("--log-group-name").unwrap_or_default();
            let function = group.trim_start_matches("/aws/lambda/");
            let Some(events) = place["logs"][function].as_array() else {
                fail(
                    "An error occurred (ResourceNotFoundException) when calling the FilterLogEvents operation: The specified log group does not exist.",
                );
            };
            print(&json!({"events": events}));
        }
        ["logs", "tail", group] => {
            let function = group.trim_start_matches("/aws/lambda/");
            let Some(events) = place["logs"][function].as_array() else {
                fail(
                    "An error occurred (ResourceNotFoundException) when calling the FilterLogEvents operation: The specified log group does not exist.",
                );
            };
            // `--since`: a time (from it on), or a length back (`10m`: all of them here).
            let from = option("--since")
                .and_then(|since| chrono::DateTime::parse_from_rfc3339(&since).ok())
                .map_or(i64::MIN, |since| since.timestamp_millis());
            for event in events {
                if event["timestamp"].as_i64().unwrap_or_default() >= from {
                    tail_line(event);
                }
            }
            let mut told = 0;
            loop {
                let more = std::fs::read_to_string(dir.join("tail-more")).unwrap_or_default();
                for line in more.lines().skip(told) {
                    println!("{line}");
                    told += 1;
                }
                let _ = std::io::stdout().flush();
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
        }
        ["ssm", "describe-instance-information"] => {
            let wanted = option("--filters").unwrap_or_default();
            let list: Vec<Value> = place["managed"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|id| id.as_str().is_some_and(|id| wanted.ends_with(id)))
                .map(|id| json!({"InstanceId": id}))
                .collect();
            print(&json!({"InstanceInformationList": list}));
        }
        _ => fail(&format!("fake_aws: no answer for {command}")),
    }
}

fn instance_ids(args: &[String]) -> Vec<String> {
    args.iter()
        .skip_while(|arg| *arg != "--instance-ids")
        .skip(1)
        .take_while(|arg| !arg.starts_with("--"))
        .cloned()
        .collect()
}

fn tail_line(event: &Value) {
    let millis = event["timestamp"].as_i64().unwrap_or_default();
    let time = chrono::DateTime::from_timestamp_millis(millis)
        .map(|time| time.format("%Y-%m-%dT%H:%M:%S%.6f+00:00").to_string())
        .unwrap_or_default();
    println!(
        "{time} {} {}",
        event["logStreamName"].as_str().unwrap_or("stream"),
        event["message"].as_str().unwrap_or_default()
    );
}
fn fail(said: &str) -> ! {
    eprintln!("\naws: [ERROR]: {said}\n");
    leave(254);
}

/// Ends with `code`, this call's mark taken away first (`exit` runs no `Drop`).
fn leave(code: i32) -> ! {
    if let Some(mark) = RUNNING.get() {
        let _ = std::fs::remove_file(mark);
    }
    std::process::exit(code);
}

/// This call's mark in DIR/running while it runs; how many marks it saw on starting goes to
/// DIR/at-once.log (the most calls the plugin runs side by side).
static RUNNING: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();

struct Running;

impl Running {
    fn new(dir: &Path) -> Self {
        let folder = dir.join("running");
        let _ = std::fs::create_dir_all(&folder);
        let mark = folder.join(std::process::id().to_string());
        let _ = std::fs::write(&mark, "");
        let _ = RUNNING.set(mark);
        let seen = std::fs::read_dir(&folder).map_or(0, Iterator::count);
        if let Ok(mut file) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(dir.join("at-once.log"))
        {
            let _ = file.write_all(format!("{seen}\n").as_bytes());
        }
        Self
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        if let Some(mark) = RUNNING.get() {
            let _ = std::fs::remove_file(mark);
        }
    }
}

fn print(value: &Value) {
    println!(
        "{}",
        serde_json::to_string_pretty(value).unwrap_or_default()
    );
}

fn log(dir: &Path, args: &[String]) {
    if let Ok(mut file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join("calls.jsonl"))
    {
        // One write for the whole line: the plugin runs several calls at once, and a line
        // written in pieces could be cut by another's.
        let line = format!("{}\n", json!(args));
        let _ = file.write_all(line.as_bytes());
    }
}

/// Written beside, then moved over: the calls running at once read the old world or the new one,
/// never half of one.
fn write_world(dir: &Path, world: &Value) {
    let beside = dir.join(format!("world.{}.json", std::process::id()));
    if std::fs::write(
        &beside,
        serde_json::to_string_pretty(world).unwrap_or_default(),
    )
    .is_ok()
    {
        let _ = std::fs::rename(&beside, dir.join("world.json"));
    }
}
