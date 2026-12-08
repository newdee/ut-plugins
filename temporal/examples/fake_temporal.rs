//! A temporal CLI for the tests: `fake_temporal --fake-dir DIR ARGS…`, answering from a made-up
//! world in DIR/world.json (DIR/world-NAMESPACE.json when `--namespace=NAMESPACE` is given):
//!
//! `{"workflows": [{…as workflow list gives one…, "pending": […], "events": […], "result": …,
//!   "closeEvent": …}], "queues": {"NAME": {…as task-queue describe gives it…}}}`
//!
//! It reads the visibility queries the plugin writes (`=`, `!=`, `>`, `STARTS_WITH`, `AND`, `OR`,
//! brackets, `GROUP BY ExecutionStatus`), applies `--limit`, and answers `describe`, `show`,
//! `count` and `task-queue describe` as the CLI does. `signal`, `cancel` and `terminate` print
//! nothing and are added to DIR/writes.jsonl; `terminate` also ends the workflow in the world.
//! Every call must ask for JSON, no colors and a time limit (exit 2 otherwise). DIR/down fails
//! every call as an unreachable server does (DIR/down-NAMESPACE: the calls naming that namespace); DIR/slow holds milliseconds to wait first (DIR/slow-search: for a search, `STARTS_WITH`); DIR/odd
//! prints what is not JSON; DIR/no-group-by refuses `GROUP BY`. Each call is added to
//! DIR/calls.jsonl, a line a call, written whole.
//!
//! Every workflow, queue and identity in the tests' worlds is made up.

use std::io::Write as _;
use std::path::{Path, PathBuf};

use serde_json::{Value, json};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (dir, args) = match args.split_first() {
        Some((flag, rest)) if flag == "--fake-dir" && !rest.is_empty() => {
            (PathBuf::from(&rest[0]), rest[1..].to_vec())
        }
        _ => fail(2, "usage: fake_temporal --fake-dir DIR ARGS…"),
    };
    append(&dir.join("calls.jsonl"), &json!(args));
    if !checked(&dir, &args) {
        return;
    }
    let flag = |name: &str| -> Option<String> {
        args.iter()
            .find_map(|arg| arg.strip_prefix(&format!("--{name}=")).map(str::to_owned))
    };
    let world_file = match flag("namespace") {
        Some(namespace) => dir.join(format!("world-{namespace}.json")),
        None => dir.join("world.json"),
    };
    let mut world: Value = std::fs::read_to_string(&world_file)
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_else(|| json!({"workflows": []}));
    let words: Vec<&str> = args
        .iter()
        .map(String::as_str)
        .filter(|arg| !arg.starts_with("--"))
        .collect();
    let workflows: Vec<Value> = world["workflows"].as_array().cloned().unwrap_or_default();
    let found = || -> Option<Value> {
        let id = flag("workflow-id")?;
        let run = flag("run-id");
        workflows
            .iter()
            .filter(|one| one["execution"]["workflowId"] == id.as_str())
            .find(|one| {
                run.as_ref()
                    .is_none_or(|run| one["execution"]["runId"] == run.as_str())
            })
            .cloned()
    };
    match words.as_slice() {
        ["workflow", "list"] => {
            let query = Query::parse(&flag("query").unwrap_or_default());
            let limit = flag("limit")
                .and_then(|limit| limit.parse().ok())
                .unwrap_or(usize::MAX);
            let listed: Vec<Value> = workflows
                .iter()
                .filter(|one| query.holds(one))
                .take(limit)
                .map(listed)
                .collect();
            println!("{}", serde_json::to_string_pretty(&listed).expect("JSON"));
        }
        ["workflow", "count"] => count(&workflows, flag("query").unwrap_or_default(), &dir),
        ["workflow", "describe"] => {
            let Some(one) = found() else {
                fail(1, "Error: unable to describe workflow: workflow not found");
            };
            let mut answer = json!({"workflowExecutionInfo": listed(&one),
                                    "pendingActivities": one.get("pending").cloned().unwrap_or(Value::Null)});
            for field in ["closeEvent", "result", "pendingChildren"] {
                if let Some(value) = one.get(field) {
                    answer[field] = value.clone();
                }
            }
            println!("{}", serde_json::to_string_pretty(&answer).expect("JSON"));
        }
        ["workflow", "show"] => {
            let Some(one) = found() else {
                fail(1, "Error: unable to show workflow: workflow not found");
            };
            println!(
                "{}",
                json!({"events": one.get("events").cloned().unwrap_or(json!([]))})
            );
        }
        ["workflow", write @ ("signal" | "cancel" | "terminate")] => {
            let Some(one) = found() else {
                fail(1, "Error: workflow not found");
            };
            change(&mut world, &world_file, &one, write, &args, &dir);
        }
        ["task-queue", "describe"] => {
            let name = flag("task-queue").unwrap_or_default();
            let answer = world["queues"].get(&name).cloned().unwrap_or_else(|| {
                json!({"reachability": null, "pollers": null, "stats": [
                    {"taskQueueType": "activity", "approximateBacklogCount": 0, "approximateBacklogAge": "0s"},
                    {"taskQueueType": "workflow", "approximateBacklogCount": 0, "approximateBacklogAge": "0s"}
                ]})
            });
            println!("{answer}");
        }
        _ => fail(2, &format!("fake_temporal: unknown call {args:?}")),
    }
}

/// `workflow count`: the workflows the query holds, by status when grouped.
fn count(workflows: &[Value], text: String, dir: &Path) {
    let (text, grouped) = match text.split_once(" GROUP BY ") {
        Some((text, _)) => (text.to_owned(), true),
        None => (text, false),
    };
    if grouped && dir.join("no-group-by").exists() {
        fail(
            1,
            "Error: unable to count workflows: GROUP BY clause is not supported",
        );
    }
    let query = Query::parse(&text);
    let held: Vec<&Value> = workflows.iter().filter(|one| query.holds(one)).collect();
    let mut answer = json!({"count": held.len().to_string()});
    if grouped {
        let mut groups: Vec<(String, usize)> = Vec::new();
        for one in &held {
            let status = status_name(one["status"].as_str().unwrap_or_default());
            match groups.iter_mut().find(|(name, _)| *name == status) {
                Some((_, count)) => *count += 1,
                None => groups.push((status, 1)),
            }
        }
        answer["groups"] = groups
            .into_iter()
            .map(|(name, count)| json!({"groupValues": [name], "count": count.to_string()}))
            .collect();
    }
    println!("{answer}");
}

/// A signal, cancel or terminate: refused for a workflow that ended; written down; a terminate
/// ends the workflow in the world.
fn change(
    world: &mut Value,
    world_file: &Path,
    one: &Value,
    write: &str,
    args: &[String],
    dir: &Path,
) {
    if one["status"] != "WORKFLOW_EXECUTION_STATUS_RUNNING" {
        fail(1, "Error: workflow execution already completed");
    }
    append(&dir.join("writes.jsonl"), &json!(args));
    if write == "terminate" {
        for each in world["workflows"].as_array_mut().into_iter().flatten() {
            if each["execution"] == one["execution"] {
                each["status"] = json!("WORKFLOW_EXECUTION_STATUS_TERMINATED");
                each["closeTime"] = json!("2026-12-08T10:00:00Z");
            }
        }
        let new = world_file.with_extension("new");
        std::fs::write(&new, world.to_string()).expect("written");
        std::fs::rename(&new, world_file).expect("in place");
    }
}
/// Waits as DIR/slow says, refuses an unbounded call, fails as DIR/down says; false when DIR/odd
/// answered already.
fn checked(dir: &Path, args: &[String]) -> bool {
    let searching = args.iter().any(|arg| arg.contains("STARTS_WITH"));
    for (file, applies) in [("slow", true), ("slow-search", searching)] {
        if applies
            && let Ok(slow) = std::fs::read_to_string(dir.join(file))
            && let Ok(millis) = slow.trim().parse::<u64>()
        {
            std::thread::sleep(std::time::Duration::from_millis(millis));
        }
    }
    for needed in ["--output=json", "--color=never"] {
        if !args.iter().any(|arg| arg == needed) {
            fail(2, &format!("fake_temporal: the call has no {needed}"));
        }
    }
    if !args.iter().any(|arg| arg.starts_with("--command-timeout=")) {
        fail(2, "fake_temporal: the call has no --command-timeout");
    }
    let namespace = args
        .iter()
        .find_map(|arg| arg.strip_prefix("--namespace="))
        .map(|namespace| format!("down-{namespace}"));
    if dir.join("down").exists() || namespace.is_some_and(|down| dir.join(down).exists()) {
        fail(
            1,
            "Error: failed connecting to Temporal server at localhost:7233: context deadline exceeded\n  Namespace: default\n  TLS: false",
        );
    }
    if dir.join("odd").exists() {
        println!("<html>not json</html>");
        return false;
    }
    true
}
fn fail(code: i32, said: &str) -> ! {
    eprintln!("{said}");
    std::process::exit(code)
}

/// A workflow as `workflow list` gives it: without the world's own fields.
fn listed(one: &Value) -> Value {
    let mut shown = one.clone();
    if let Some(fields) = shown.as_object_mut() {
        for field in [
            "pending",
            "events",
            "result",
            "closeEvent",
            "pendingChildren",
        ] {
            fields.remove(field);
        }
    }
    shown
}

/// `WORKFLOW_EXECUTION_STATUS_TIMED_OUT` as a query names it: `TimedOut`.
fn status_name(status: &str) -> String {
    status
        .trim_start_matches("WORKFLOW_EXECUTION_STATUS_")
        .split('_')
        .map(|word| {
            let lower = word.to_ascii_lowercase();
            let mut chars = lower.chars();
            chars
                .next()
                .map(|first| first.to_ascii_uppercase().to_string() + chars.as_str())
                .unwrap_or_default()
        })
        .collect()
}

/// A visibility query, as far as the plugin writes them.
enum Query {
    All,
    Or(Box<Query>, Box<Query>),
    And(Box<Query>, Box<Query>),
    Compare(String, String, String),
}

impl Query {
    fn parse(text: &str) -> Self {
        let tokens = tokens(text);
        if tokens.is_empty() {
            return Self::All;
        }
        let mut at = 0;
        let query = Self::or(&tokens, &mut at);
        if at != tokens.len() {
            fail(1, &format!("Error: invalid query: {text}"));
        }
        query
    }

    fn or(tokens: &[String], at: &mut usize) -> Self {
        let mut left = Self::and(tokens, at);
        while tokens.get(*at).is_some_and(|token| token == "OR") {
            *at += 1;
            left = Self::Or(Box::new(left), Box::new(Self::and(tokens, at)));
        }
        left
    }

    fn and(tokens: &[String], at: &mut usize) -> Self {
        let mut left = Self::one(tokens, at);
        while tokens.get(*at).is_some_and(|token| token == "AND") {
            *at += 1;
            left = Self::And(Box::new(left), Box::new(Self::one(tokens, at)));
        }
        left
    }

    fn one(tokens: &[String], at: &mut usize) -> Self {
        if tokens.get(*at).is_some_and(|token| token == "(") {
            *at += 1;
            let inner = Self::or(tokens, at);
            if tokens.get(*at).is_none_or(|token| token != ")") {
                fail(1, "Error: invalid query: no )");
            }
            *at += 1;
            return inner;
        }
        let (Some(field), Some(op), Some(value)) =
            (tokens.get(*at), tokens.get(*at + 1), tokens.get(*at + 2))
        else {
            fail(1, "Error: invalid query: incomplete");
        };
        let Some(value) = value
            .strip_prefix('\'')
            .and_then(|value| value.strip_suffix('\''))
        else {
            fail(
                1,
                &format!("Error: invalid query: {value} is not a quoted value"),
            );
        };
        *at += 3;
        Self::Compare(field.clone(), op.clone(), value.to_owned())
    }

    fn holds(&self, one: &Value) -> bool {
        match self {
            Self::All => true,
            Self::Or(a, b) => a.holds(one) || b.holds(one),
            Self::And(a, b) => a.holds(one) && b.holds(one),
            Self::Compare(field, op, value) => {
                let have = match field.as_str() {
                    "ExecutionStatus" => {
                        Some(status_name(one["status"].as_str().unwrap_or_default()))
                    }
                    "CloseTime" => one["closeTime"].as_str().map(str::to_owned),
                    "StartTime" => one["startTime"].as_str().map(str::to_owned),
                    "WorkflowId" => one["execution"]["workflowId"].as_str().map(str::to_owned),
                    "WorkflowType" => one["type"]["name"].as_str().map(str::to_owned),
                    other => fail(1, &format!("Error: invalid query: unknown field {other}")),
                };
                let Some(have) = have else { return false };
                match op.as_str() {
                    "=" => have == *value,
                    "!=" => have != *value,
                    // RFC 3339 times in UTC compare as text.
                    ">" => have.as_str() > value.as_str(),
                    "STARTS_WITH" => have.starts_with(value.as_str()),
                    other => fail(
                        1,
                        &format!("Error: invalid query: unknown operator {other}"),
                    ),
                }
            }
        }
    }
}

fn tokens(text: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut chars = text.chars().peekable();
    while let Some(&c) = chars.peek() {
        if c.is_whitespace() {
            chars.next();
        } else if c == '(' || c == ')' {
            tokens.push(c.to_string());
            chars.next();
        } else if c == '\'' {
            let mut quoted = String::from("'");
            chars.next();
            for c in chars.by_ref() {
                quoted.push(c);
                if c == '\'' {
                    break;
                }
            }
            tokens.push(quoted);
        } else if c == '!' || c == '=' || c == '>' {
            let mut op = String::new();
            while let Some(&c) = chars.peek().filter(|c| matches!(c, '!' | '=' | '>')) {
                op.push(c);
                chars.next();
            }
            tokens.push(op);
        } else {
            let mut word = String::new();
            while let Some(&c) = chars
                .peek()
                .filter(|c| !c.is_whitespace() && !matches!(c, '(' | ')' | '\'' | '!' | '=' | '>'))
            {
                word.push(c);
                chars.next();
            }
            tokens.push(word);
        }
    }
    tokens
}

fn append(path: &Path, line: &Value) {
    let mut text = line.to_string();
    text.push('\n');
    let file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path);
    // One write a call: lines of calls made at once never interleave.
    if let Ok(mut file) = file {
        let _ = file.write_all(text.as_bytes());
    }
}
