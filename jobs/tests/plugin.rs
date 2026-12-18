//! The plugin as UnifyTerm runs it: started and spoken to by UnifyTerm's own client
//! (`unifyterm-plugin`), with a pretend XXL-Job admin behind it (answers shaped as XXL-Job 3.2 and
//! 2.4 give them: their login, lists, log and trigger). The real admins are checked at
//! acceptance. Every name here is made up.

use std::collections::BTreeMap;
use std::io::{BufRead as _, BufReader, Write as _};
use std::net::TcpListener;
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use unifyterm_plugin::client::Client;
use unifyterm_plugin::host::Host;
use unifyterm_plugin::types::{
    ActionDone, ActionRunParams, FormValue, HostInfo, InitializeParams, ItemsListParams, Row,
    RowDetails, RowGetParams, StartedFor, StatsGetParams, ToolCallParams,
};
use unifyterm_plugin::wire::{CallTool, GetRow, GetStats, ListRows, RunAction};

const WAIT: Duration = Duration::from_secs(20);
const SEP: char = '\u{1f}';
/// The made-up admin's password, in a variable every test's plugin has: cargo gives each test
/// (and what it starts) the package's description, so no test sets a variable.
const PASSWORD: &str = env!("CARGO_PKG_DESCRIPTION");
const PASSWORD_ENV: &str = "CARGO_PKG_DESCRIPTION";
/// The nightly report's parameter: characters the admin escapes in a log (&, <, >).
const REPORT_PARAMETER: &str = "region=eu-test&key=<k1>";
const MINUTE: i64 = 60_000;

fn plugin() -> String {
    env!("CARGO_BIN_EXE_unifyterm-jobs").to_owned()
}

fn id(parts: &[&str]) -> String {
    parts.join(&SEP.to_string())
}

fn now() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

/// A time as XXL-Job 3.2 writes it.
fn iso(millis: i64) -> String {
    chrono::DateTime::from_timestamp_millis(millis)
        .expect("a time")
        .format("%Y-%m-%dT%H:%M:%S%.3f+00:00")
        .to_string()
}

/// Which login the pretend admin has: 3.x's (`auth/doLogin`, code 203 when logged out) or 2.x's
/// (`login`, a redirect to `toLogin`).
#[derive(Clone, Copy, PartialEq, Eq)]
enum Version {
    Three,
    Two,
}

/// What the pretend admin holds and was asked, changed by the tests.
struct Admin {
    version: Version,
    groups: Value,
    jobs: Value,
    runs: Value,
    /// The sessions it knows; cleared: they ended.
    sessions: Vec<String>,
    logins: usize,
    /// Each request: its path and its form.
    asked: Vec<String>,
    /// What a trigger answers.
    trigger_answer: Value,
    /// The user is not an admin: the executors' list is refused (3.x: code 203 as for a login).
    limited: bool,
    /// Runs added at the top once the first page of runs is given (new runs coming in).
    added_after_first_page: Vec<Value>,
    /// The sessions of the first this many logins end at once (another login of the user).
    ended_logins: usize,
    /// How long an answer to a request without a session waits.
    slow_logged_out: Duration,
}

const TRIGGER_MSG: &str = "任务触发类型：Cron触发<br>调度机器：10.0.0.5<br>执行器-地址列表：[http://10.0.0.7:9999/]<br>路由策略：第一个<br><br><span style=\"color:#00c0ef;\" > >>>>>>>>>>>触发调度<<<<<<<<<<< </span><br>触发调度：<br>address：http://10.0.0.7:9999/<br>code：200<br>msg：null";

fn job(id: i64, group: i64, desc: &str, kind: &str, conf: &str, running: bool) -> Value {
    json!({"id": id, "jobGroup": group, "jobDesc": desc, "author": "demo-owner", "alarmEmail": "",
           "scheduleType": kind, "scheduleConf": conf, "misfireStrategy": "DO_NOTHING",
           "executorRouteStrategy": "FIRST", "executorHandler": format!("{}Handler", desc.split(' ').next().unwrap_or_default().to_lowercase()),
           "executorParam": "", "executorBlockStrategy": "SERIAL_EXECUTION", "executorTimeout": 0,
           "executorFailRetryCount": 0, "glueType": "BEAN", "glueSource": null, "childJobId": "",
           "triggerStatus": i64::from(running), "triggerLastTime": 0,
           "triggerNextTime": if running { now() + 30 * MINUTE } else { 0 }})
}

fn run(id: i64, job: i64, ago_minutes: i64, handle_code: i64, handle_msg: &str) -> Value {
    let at = now() - ago_minutes * MINUTE;
    json!({"id": id, "jobGroup": 1, "jobId": job, "executorAddress": "http://10.0.0.7:9999/",
           "executorHandler": "", "executorParam": "", "executorShardingParam": null,
           "executorFailRetryCount": 0, "triggerTime": iso(at), "triggerCode": 200,
           "triggerMsg": TRIGGER_MSG,
           "handleTime": if handle_code == 0 { Value::Null } else { json!(iso(at + 850)) },
           "handleCode": handle_code, "handleMsg": handle_msg,
           "alarmStatus": if handle_code == 500 { 2 } else { 0 }})
}

/// Orders (online at 10.0.0.7): Nightly order report (CRON, running, parameter REPORT_PARAMETER),
/// Sync made-up invoices (FIX_RATE, running), Rebuild search index (none, stopped). Reports (none
/// online): Weekly summary (stopped). Runs: 103 invoices failed a minute ago, 102 rebuild running,
/// 101 report succeeded, 100 report a day and more ago.
fn admin(version: Version) -> Admin {
    let mut report = job(11, 1, "Nightly order report", "CRON", "0 0 2 * * ?", true);
    report["executorParam"] = json!(REPORT_PARAMETER);
    Admin {
        version,
        groups: json!([
            {"id": 1, "appname": "orders-executor", "title": "Orders", "addressType": 0,
             "addressList": "http://10.0.0.7:9999/", "updateTime": iso(now())},
            {"id": 2, "appname": "reports-executor", "title": "Reports", "addressType": 0,
             "addressList": null, "updateTime": iso(now())}
        ]),
        jobs: json!([
            report,
            job(12, 1, "Sync made-up invoices", "FIX_RATE", "3600", true),
            job(13, 1, "Rebuild search index", "NONE", "", false),
            job(21, 2, "Weekly summary", "CRON", "0 0 6 ? * MON", false)
        ]),
        runs: json!([
            run(103, 12, 1, 500, "invoice service unavailable (made-up)"),
            run(102, 13, 2, 0, ""),
            run(101, 11, 10, 200, ""),
            run(100, 11, 26 * 60, 200, "")
        ]),
        sessions: Vec::new(),
        logins: 0,
        asked: Vec::new(),
        trigger_answer: json!({"code": 200, "msg": null, "content": null}),
        limited: false,
        added_after_first_page: Vec::new(),
        ended_logins: 0,
        slow_logged_out: Duration::ZERO,
    }
}

fn form_of(body: &str) -> BTreeMap<String, String> {
    body.split('&')
        .filter_map(|pair| pair.split_once('='))
        .map(|(name, value)| {
            let value = value.replace('+', " ");
            let value = percent_encoding::percent_decode_str(&value)
                .decode_utf8_lossy()
                .into_owned();
            (name.to_owned(), value)
        })
        .collect()
}

fn page(rows: &Value, form: &BTreeMap<String, String>) -> String {
    let all = rows.as_array().cloned().unwrap_or_default();
    let start: usize = form.get("start").and_then(|s| s.parse().ok()).unwrap_or(0);
    let length: usize = form
        .get("length")
        .and_then(|s| s.parse().ok())
        .unwrap_or(10);
    let data: Vec<Value> = all.iter().skip(start).take(length).cloned().collect();
    json!({"recordsTotal": all.len(), "recordsFiltered": all.len(), "data": data}).to_string()
}

/// The log of run 103, in two parts as the admin reads it (by line), an escape in it.
fn log_part(run: &str, from: &str) -> Value {
    match (run, from) {
        ("103", "1") => json!({"fromLineNum": 1, "toLineNum": 2, "end": false,
            "logContent": "2026-12-10 02:00:00 [demo] start invoices sync\n2026-12-10 02:00:01 [demo] calling invoice service <made-up> & co\n"}),
        ("103", _) => json!({"fromLineNum": 3, "toLineNum": 3, "end": true,
            "logContent": "2026-12-10 02:00:02 [demo] \u{1b}[31mERROR\u{1b}[0m invoice service unavailable (made-up)\n"}),
        // Run 102 has run long: its log is over what one answer may hold.
        ("102", _) => json!({"fromLineNum": 1, "toLineNum": 1, "end": false,
            "logContent": "x".repeat(17 * 1024 * 1024)}),
        // Run 101 of the nightly report, whose program logs its parameter.
        ("101", _) => json!({"fromLineNum": 1, "toLineNum": 2, "end": true,
            "logContent": format!("start with parameter: {REPORT_PARAMETER}\ndone\n")}),
        _ => json!({"fromLineNum": 1, "toLineNum": 1, "end": true, "logContent": "done\n"}),
    }
}

/// As XXL-Job (Spring's `HtmlUtils.htmlEscape`) writes a log in `logDetailCat`.
fn html_escaped(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

/// Serves the admin's paths under `/xxl-job-admin`, a connection each, until the test ends.
#[allow(clippy::too_many_lines)]
fn serve(admin: Arc<Mutex<Admin>>) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").expect("a port");
    let address = format!(
        "http://{}/xxl-job-admin",
        listener.local_addr().expect("its address")
    );
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { return };
            let mut reader = BufReader::new(stream.try_clone().expect("a stream"));
            let mut first = String::new();
            if reader.read_line(&mut first).is_err() {
                continue;
            }
            let (mut length, mut cookie) = (0, String::new());
            loop {
                let mut line = String::new();
                if reader.read_line(&mut line).is_err() || line.trim_end().is_empty() {
                    break;
                }
                if let Some((name, value)) = line.trim_end().split_once(": ") {
                    if name.eq_ignore_ascii_case("content-length") {
                        length = value.parse().unwrap_or(0);
                    } else if name.eq_ignore_ascii_case("cookie") {
                        value.clone_into(&mut cookie);
                    }
                }
            }
            let mut sent = vec![0; length];
            let _ = std::io::Read::read_exact(&mut reader, &mut sent);
            let path = first
                .split_whitespace()
                .nth(1)
                .unwrap_or_default()
                .trim_start_matches("/xxl-job-admin/")
                .to_owned();
            let form = form_of(&String::from_utf8_lossy(&sent));
            let mut wait = Duration::ZERO;
            let (status, headers, body) = {
                let mut admin = admin.lock().expect("the admin");
                let mut shown = form.clone();
                if shown.contains_key("password") {
                    shown.insert("password".into(), "…".into());
                }
                admin.asked.push(format!("{path} {shown:?}"));
                let login = match admin.version {
                    Version::Three => "auth/doLogin",
                    Version::Two => "login",
                };
                let session_name = match admin.version {
                    Version::Three => "xxl_job_login_token",
                    Version::Two => "XXL_JOB_LOGIN_IDENTITY",
                };
                let ended: Vec<String> = (1..=admin.ended_logins)
                    .map(|login| format!("s{login}"))
                    .collect();
                let logged_in = admin.sessions.iter().any(|session| {
                    !ended.contains(session)
                        && cookie.contains(&format!("{session_name}={session}"))
                });
                if !logged_in && path != login {
                    wait = admin.slow_logged_out;
                }
                if path == login {
                    if form.get("userName").map(String::as_str) == Some("admin")
                        && form.get("password").map(String::as_str) == Some(PASSWORD)
                    {
                        admin.logins += 1;
                        let session = format!("s{}", admin.logins);
                        admin.sessions.push(session.clone());
                        (
                            "200 OK",
                            format!("set-cookie: {session_name}={session}; Path=/; HttpOnly\r\n"),
                            json!({"code": 200, "msg": "成功", "content": null}).to_string(),
                        )
                    } else {
                        (
                            "200 OK",
                            String::new(),
                            json!({"code": 500, "msg": "账号或密码错误", "content": null})
                                .to_string(),
                        )
                    }
                } else if path == "login" && admin.version == Version::Three {
                    // 3.x does not know 2.x's login; 2.x sends 3.x's to its login page (below).
                    ("404 Not Found", String::new(), String::new())
                } else if !logged_in {
                    match admin.version {
                        Version::Three => (
                            "200 OK",
                            String::new(),
                            json!({"code": 203, "msg": format!("com.xxl.sso.core.exception.XxlSsoException: not login for path:/{path}")}).to_string(),
                        ),
                        Version::Two => (
                            "302 Found",
                            "location: /xxl-job-admin/toLogin\r\n".to_owned(),
                            String::new(),
                        ),
                    }
                } else if admin.limited && path == "jobgroup/pageList" {
                    let said = match admin.version {
                        Version::Three => {
                            json!({"code": 203, "msg": "com.xxl.sso.core.exception.XxlSsoException: permission limit, current login-user does not have role:ADMIN"})
                        }
                        Version::Two => {
                            json!({"code": 500, "msg": "java.lang.RuntimeException: 权限拦截", "content": null})
                        }
                    };
                    ("200 OK", String::new(), said.to_string())
                } else {
                    let body = match path.as_str() {
                        "jobgroup/pageList" => page(&admin.groups, &form),
                        "jobinfo/pageList" => page(&admin.jobs, &form),
                        "joblog/pageList" => {
                            let body = page(&admin.runs, &form);
                            if form.get("start").map(String::as_str) == Some("0") {
                                let added = std::mem::take(&mut admin.added_after_first_page);
                                let runs = admin.runs.as_array_mut().expect("runs");
                                for (at, run) in added.into_iter().enumerate() {
                                    runs.insert(at, run);
                                }
                            }
                            body
                        }
                        "joblog/logDetailCat" => {
                            let mut part = log_part(
                                form.get("logId").map_or("", String::as_str),
                                form.get("fromLineNum").map_or("", String::as_str),
                            );
                            // Both versions give the log HTML-escaped (as their page shows it).
                            let escaped =
                                html_escaped(part["logContent"].as_str().unwrap_or_default());
                            part["logContent"] = json!(escaped);
                            json!({"code": 200, "msg": null, "content": part}).to_string()
                        }
                        "jobinfo/trigger" => admin.trigger_answer.to_string(),
                        _ => String::new(),
                    };
                    let status = if body.is_empty() {
                        "404 Not Found"
                    } else {
                        "200 OK"
                    };
                    (status, String::new(), body)
                }
            };
            // Outside the lock: other requests are answered meanwhile.
            std::thread::sleep(wait);
            let _ = write!(
                stream,
                "HTTP/1.1 {status}\r\ncontent-type: application/json\r\n{headers}content-length: {}\r\nconnection: close\r\n\r\n{body}",
                body.len()
            );
            // A graceful close: what was written is read before the connection ends (a socket
            // dropped at once may be reset, and a big answer cut short: "Peer disconnected").
            let _ = stream.flush();
            let _ = stream.shutdown(std::net::Shutdown::Write);
            let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
            let _ = std::io::copy(&mut stream, &mut std::io::sink());
        }
    });
    address
}

fn params(
    folder: &tempfile::TempDir,
    started_for: StartedFor,
    settings: Value,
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
        data_dir: folder.path().join("data"),
        settings,
        proxy: None,
        locale: "en".into(),
        started_for,
    }
}

fn start(folder: &tempfile::TempDir, started_for: StartedFor, settings: Value) -> Client {
    start_hosted(folder, started_for, settings).0
}

/// As [`start`], with the host it answers (what it opened, when the person acted).
fn start_hosted(
    folder: &tempfile::TempDir,
    started_for: StartedFor,
    settings: Value,
) -> (Client, Host) {
    let host = Host::new("jobs", None);
    let (client, left_out) = Client::start(
        &[plugin()],
        &params(folder, started_for, settings),
        host.clone(),
    )
    .expect("started");
    assert!(
        left_out.is_empty(),
        "UnifyTerm leaves nothing out: {left_out:?}"
    );
    (client, host)
}

/// The settings naming the admin at `address`, its password in the environment.
fn settings(address: &str) -> Value {
    json!({"admins": [
        {"name": "shop", "address": address, "user": "admin", "password_env": PASSWORD_ENV}
    ]})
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
    item: &str,
    form: Option<&[(&str, &str)]>,
) -> anyhow::Result<ActionDone> {
    client.call::<RunAction>(&ActionRunParams {
        action: action.into(),
        view: view.into(),
        item: Some(item.to_owned()),
        message: None,
        compose: None,
        form: form.map(|fields| {
            fields
                .iter()
                .map(|(name, value)| ((*name).to_owned(), FormValue::Text((*value).to_owned())))
                .collect()
        }),
        items: None,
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
        .map(|part| part.text.clone())
        .collect::<Vec<_>>()
        .join("\n");
    (done.is_error, text)
}

/// `jobs_run` in a run for agents, spoken to line by line as `ut mcp` does, answering the plugin's
/// `person/confirm` with `answer` (`-32601`: a UnifyTerm that asks nothing); the answer whole, and
/// each question asked.
fn run_answering(
    folder: &tempfile::TempDir,
    settings: &Value,
    answer: &str,
    arguments: &Value,
) -> (Value, Vec<String>) {
    let mut child = Command::new(plugin())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("the plugin");
    let mut input = child.stdin.take().expect("its input");
    let mut output = BufReader::new(child.stdout.take().expect("its output"));
    let mut send = |message: Value| {
        writeln!(input, "{message}").expect("sent");
        input.flush().expect("flushed");
    };
    let params = params(folder, StartedFor::Tools, settings.clone());
    send(json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": params}));
    send(json!({"jsonrpc": "2.0", "id": 2, "method": "tool/call",
                "params": {"name": "run", "arguments": arguments}}));
    let mut asked = Vec::new();
    let done = loop {
        let mut line = String::new();
        assert!(
            output.read_line(&mut line).expect("read") > 0,
            "the plugin ended"
        );
        let message: Value = serde_json::from_str(&line).expect("JSON");
        if message["method"] == "person/confirm" {
            asked.push(
                message["params"]["message"]
                    .as_str()
                    .unwrap_or_default()
                    .to_owned(),
            );
            if answer == "-32601" {
                send(json!({"jsonrpc": "2.0", "id": message["id"],
                            "error": {"code": -32601, "message": "person/confirm: not offered"}}));
            } else {
                send(json!({"jsonrpc": "2.0", "id": message["id"], "result": {"answer": answer}}));
            }
        } else if message["id"] == 2 {
            break message["result"].clone();
        }
    };
    send(json!({"jsonrpc": "2.0", "id": 3, "method": "shutdown"}));
    let _ = child.wait();
    (done, asked)
}

fn triggers(admin: &Arc<Mutex<Admin>>) -> Vec<String> {
    admin
        .lock()
        .expect("the admin")
        .asked
        .iter()
        .filter(|asked| asked.starts_with("jobinfo/trigger"))
        .cloned()
        .collect()
}

// ---- Tests ----

#[test]
#[allow(clippy::too_many_lines)]
fn a_window_shows_executors_jobs_runs_and_logs() {
    let admin = Arc::new(Mutex::new(admin(Version::Three)));
    let address = serve(Arc::clone(&admin));
    let folder = tempfile::tempdir().expect("a folder");
    let (mut client, host) = start_hosted(&folder, StartedFor::Window, settings(&address));
    let clashes: Vec<String> = ut_testkit::taken_in(&client.manifest)
        .iter()
        .map(ToString::to_string)
        .collect();
    assert_eq!(clashes, Vec::<String>::new());
    let manifest = serde_json::to_value(&client.manifest).expect("JSON");
    let views: Vec<&str> = manifest["views"]
        .as_array()
        .expect("views")
        .iter()
        .filter_map(|view| view["id"].as_str())
        .collect();
    assert_eq!(views, ["jobs", "runs", "job_runs", "admins"]);
    assert_eq!(manifest["views"][0]["agents"], "read");
    assert_eq!(manifest["views"][1]["agents"], "read");
    assert_eq!(manifest["views"][2]["opened"], "from-item");

    // The tree: the executors, their jobs (one admin: no admin row).
    let (orders, reports) = (id(&["e", "shop", "1"]), id(&["e", "shop", "2"]));
    let (report, invoices, rebuild, weekly) = (
        id(&["j", "shop", "11"]),
        id(&["j", "shop", "12"]),
        id(&["j", "shop", "13"]),
        id(&["j", "shop", "21"]),
    );
    let rows = rows_when(&mut client, "jobs", |rows| rows.len() >= 6);
    assert_eq!(
        ids(&rows),
        [
            orders.clone(),
            report.clone(),
            invoices.clone(),
            rebuild.clone(),
            reports.clone(),
            weekly.clone()
        ]
    );
    assert_eq!(row(&rows, &orders).parent, None);
    assert_eq!(cell(row(&rows, &orders), "state"), "1 online");
    assert_eq!(cell(row(&rows, &reports), "state"), "none online");
    assert_eq!(
        row(&rows, &invoices).parent.as_deref(),
        Some(orders.as_str())
    );
    assert_eq!(cell(row(&rows, &report), "schedule"), "CRON 0 0 2 * * ?");
    assert_eq!(cell(row(&rows, &report), "state"), "running");
    assert_eq!(cell(row(&rows, &report), "result"), "success");
    assert!(cell(row(&rows, &report), "next_run").as_i64().is_some());
    assert_eq!(cell(row(&rows, &invoices), "result"), "failed");
    assert_eq!(
        serde_json::to_value(row(&rows, &invoices).tone).expect("JSON"),
        "red"
    );
    assert_eq!(cell(row(&rows, &rebuild), "result"), "running");
    assert_eq!(cell(row(&rows, &rebuild), "state"), "stopped");
    assert_eq!(cell(row(&rows, &rebuild), "next_run"), Value::Null);
    assert_eq!(cell(row(&rows, &weekly), "result"), Value::Null);
    let (_, counts) = list(&mut client, "jobs", None);
    assert_eq!(
        counts,
        BTreeMap::from([
            ("All".into(), 4),
            ("Failed".into(), 1),
            ("Running now".into(), 1),
            ("Stopped".into(), 2)
        ])
    );
    let (rows, _) = list(&mut client, "jobs", Some("Failed"));
    assert_eq!(ids(&rows), [orders.clone(), invoices.clone()]);
    let (rows, _) = list(&mut client, "jobs", Some("Stopped"));
    assert_eq!(
        ids(&rows),
        [
            orders.clone(),
            rebuild.clone(),
            reports.clone(),
            weekly.clone()
        ]
    );
    assert_eq!(
        stats(&mut client, "jobs"),
        [
            ("Admins".to_owned(), json!(1)),
            ("Failing".to_owned(), json!(0)),
            ("Jobs".to_owned(), json!(4)),
            ("failed".to_owned(), json!(1)),
            ("running".to_owned(), json!(1))
        ]
    );

    // A job's details: its fields, parameter, addresses and last runs.
    let shown = details(&mut client, "jobs", &report);
    assert_eq!(shown.title, "Nightly order report");
    assert_eq!(
        field(&shown, "Executor").as_deref(),
        Some("Orders (orders-executor)")
    );
    assert_eq!(
        field(&shown, "Parameter").as_deref(),
        Some(REPORT_PARAMETER)
    );
    assert_eq!(field(&shown, "Route strategy").as_deref(), Some("FIRST"));
    let text = shown.text.clone();
    assert!(text.contains("http://10.0.0.7:9999/"), "{text}");
    assert_eq!(
        text.matches("success").count(),
        1,
        "the run a day ago is not read: {text}"
    );

    // The runs: the last day's, newest first.
    let rows = rows_when(&mut client, "runs", |rows| rows.len() >= 3);
    let (failed, running, done) = (
        id(&["r", "shop", "103"]),
        id(&["r", "shop", "102"]),
        id(&["r", "shop", "101"]),
    );
    assert_eq!(ids(&rows), [failed.clone(), running.clone(), done.clone()]);
    assert_eq!(cell(row(&rows, &failed), "job"), "Sync made-up invoices");
    assert_eq!(cell(row(&rows, &failed), "trigger"), "triggered");
    assert_eq!(cell(row(&rows, &failed), "handle"), "failed");
    assert_eq!(cell(row(&rows, &failed), "alarm"), "sent");
    assert_eq!(cell(row(&rows, &failed), "took"), "850 ms");
    assert_eq!(cell(row(&rows, &running), "handle"), "running");
    assert_eq!(cell(row(&rows, &running), "took"), Value::Null);
    let (_, counts) = list(&mut client, "runs", None);
    assert_eq!(
        counts,
        BTreeMap::from([
            ("All".into(), 3),
            ("Failed".into(), 1),
            ("Running".into(), 1)
        ])
    );
    let asked_runs = admin
        .lock()
        .expect("the admin")
        .asked
        .iter()
        .find(|asked| asked.starts_with("joblog/pageList"))
        .cloned()
        .unwrap_or_default();
    assert!(
        asked_runs.contains("\"filterTime\": \"\""),
        "no time filter in the admin's zone: {asked_runs}"
    );

    // A failed run's details: the trigger message as text, the log read in two parts, plain.
    let shown = details(&mut client, "runs", &failed);
    assert_eq!(
        field(&shown, "Handle message").as_deref(),
        Some("invoice service unavailable (made-up)")
    );
    let text = shown.text.clone();
    assert!(text.contains("调度机器：10.0.0.5\n"), "{text}");
    assert!(text.contains(">>>>>>>>>>>触发调度<<<<<<<<<<<"), "{text}");
    assert!(!text.contains("<br>") && !text.contains("<span"), "{text}");
    assert!(text.contains("start invoices sync"), "{text}");
    assert!(
        text.contains("calling invoice service <made-up> & co\n"),
        "as written: {text}"
    );
    assert!(
        text.contains("\u{fffd}[31mERROR\u{fffd}[0m invoice service unavailable"),
        "the log's second part, without its escapes: {text}"
    );
    assert!(!text.contains('\u{1b}'), "{text}");

    // A log over 16 MiB: said unread, not cut.
    let shown = details(&mut client, "runs", &running);
    assert!(
        shown.text.contains("The log could not be read:") && shown.text.contains("is over 16 MiB"),
        "{}",
        shown.text.chars().take(300).collect::<String>()
    );

    // `L`: the job's runs.
    let done_action = act(&mut client, "jobs", "runs", &report, None).expect("opened");
    let open = serde_json::to_value(&done_action.open).expect("JSON");
    assert_eq!(open["view"], "job_runs");
    assert_eq!(open["item"], done.as_str(), "the cursor on its newest run");
    let (rows, _) = list(&mut client, "job_runs", None);
    assert_eq!(ids(&rows), std::slice::from_ref(&done));
    assert_eq!(
        stats(&mut client, "job_runs")[0],
        ("Runs".to_owned(), json!(1))
    );

    // `T`: the admin's page for the job (its executor's jobs) and for a run (the job's runs).
    host.acted();
    let opened = act(&mut client, "jobs", "page", &report, None).expect("opened");
    assert_eq!(
        opened.note.as_deref(),
        Some(format!("Opened {address}/jobinfo?jobGroup=1").as_str())
    );
    host.acted();
    let opened = act(&mut client, "runs", "page", &failed, None).expect("opened");
    assert_eq!(
        opened.note.as_deref(),
        Some(format!("Opened {address}/joblog?jobGroup=1&jobId=12").as_str())
    );
    assert_eq!(host.opens().len(), 2, "both asked of UnifyTerm and let");

    // `r`: once with the saved parameter (empty field), once with another, on an address.
    let ran = act(
        &mut client,
        "jobs",
        "run",
        &report,
        Some(&[("parameter", ""), ("address", "")]),
    )
    .expect("ran");
    assert!(
        ran.note.as_deref().is_some_and(|note| note.starts_with(
            "Nightly order report was run once on the executor its route strategy chooses (FIRST)"
        )),
        "{ran:?}"
    );
    let ran = act(
        &mut client,
        "jobs",
        "run",
        &report,
        Some(&[
            ("parameter", "region=us-test\nday=2"),
            ("address", "http://10.0.0.7:9999/"),
        ]),
    )
    .expect("ran");
    assert!(
        ran.note
            .as_deref()
            .is_some_and(|note| note.contains("on http://10.0.0.7:9999/")),
        "{ran:?}"
    );
    let sent = triggers(&admin);
    assert_eq!(sent.len(), 2, "{sent:?}");
    assert!(
        sent[0].contains(&format!("\"executorParam\": \"{REPORT_PARAMETER}\""))
            && sent[0].contains("\"addressList\": \"\""),
        "an empty field sends the saved parameter: {}",
        sent[0]
    );
    assert!(
        sent[1].contains("\"executorParam\": \"region=us-test\\nday=2\"")
            && sent[1].contains("\"addressList\": \"http://10.0.0.7:9999/\""),
        "{}",
        sent[1]
    );

    // A trigger the admin refuses: its reason, without the Java behind it.
    admin.lock().expect("the admin").trigger_answer = json!({"code": 500,
        "msg": "org.springframework.jdbc.BadSqlGrammarException: ### Error updating database. ### Cause: java.sql.SQLSyntaxErrorException: made up"});
    let refused = act(&mut client, "jobs", "run", &weekly, Some(&[])).expect_err("refused");
    let said = format!("{refused:#}");
    assert!(
        said.contains("refused: org.springframework.jdbc.BadSqlGrammarException:"),
        "{said}"
    );
    assert!(
        !said.contains("SQLSyntax") && !said.contains("###"),
        "{said}"
    );

    // Neither is the password ever sent but to the login, nor written to the folder.
    let asked = admin.lock().expect("the admin").asked.clone();
    assert!(asked.iter().all(|one| !one.contains(PASSWORD)), "{asked:?}");
    client.shutdown();
}

#[test]
fn a_2_x_admin_and_an_ended_session_are_read_again() {
    let admin = Arc::new(Mutex::new(admin(Version::Two)));
    let address = serve(Arc::clone(&admin));
    let folder = tempfile::tempdir().expect("a folder");
    let mut client = start(&folder, StartedFor::Window, settings(&address));
    let rows = rows_when(&mut client, "jobs", |rows| rows.len() >= 6);
    assert_eq!(rows.len(), 6);
    assert_eq!(admin.lock().expect("the admin").logins, 1);
    // The session ends (the admin restarted): the next read logs in again, once.
    {
        let mut admin = admin.lock().expect("the admin");
        admin.sessions.clear();
        admin.jobs.as_array_mut().expect("jobs").pop();
    }
    act(&mut client, "jobs", "refresh", "", None).expect("read again");
    let weekly = id(&["j", "shop", "21"]);
    let rows = rows_when(&mut client, "jobs", |rows| rows.len() == 5);
    assert!(
        rows.iter().all(|row| row.id != weekly),
        "Reports has no job left, and shows still: {rows:?}"
    );
    {
        let admin = admin.lock().expect("the admin");
        assert_eq!(admin.logins, 2, "{:?}", admin.asked);
        assert!(
            admin
                .asked
                .iter()
                .any(|one| one.starts_with("auth/doLogin")),
            "3.x's login tried first"
        );
    }

    // It ends again soon: another login of the same user took it. The plugin stops logging in
    // (it would end the person's session in turn) and says why, until `R`.
    admin.lock().expect("the admin").sessions.clear();
    act(&mut client, "jobs", "refresh", "", None).expect("read again");
    let shop = id(&["a", "shop"]);
    let rows = rows_when(&mut client, "jobs", |rows| {
        rows.iter().any(|row| row.id == shop)
    });
    let said = cell(row(&rows, &shop), "state");
    assert!(
        said.as_str().is_some_and(
            |s| s.contains("another login of the user admin ends the plugin's session")
        ),
        "{said}"
    );
    std::thread::sleep(Duration::from_secs(1));
    assert_eq!(
        admin.lock().expect("the admin").logins,
        2,
        "no login while held"
    );
    act(&mut client, "jobs", "refresh", "", None).expect("read again");
    rows_when(&mut client, "jobs", |rows| rows.len() == 5);
    assert_eq!(
        admin.lock().expect("the admin").logins,
        3,
        "R logs in again"
    );
    client.shutdown();
}

#[test]
fn a_user_who_is_not_an_admin_is_told_so_once() {
    for version in [Version::Three, Version::Two] {
        let admin = Arc::new(Mutex::new(admin(version)));
        admin.lock().expect("the admin").limited = true;
        let address = serve(Arc::clone(&admin));
        let folder = tempfile::tempdir().expect("a folder");
        let mut client = start(&folder, StartedFor::Window, settings(&address));
        let shop = id(&["a", "shop"]);
        let rows = rows_when(&mut client, "jobs", |rows| {
            rows.iter().any(|row| row.id == shop)
        });
        let said = cell(row(&rows, &shop), "state");
        assert!(
            said.as_str().is_some_and(|s| s.contains(
                "the user admin may not list the executors (XXL-Job lists them to admins only)"
            )),
            "{said}"
        );
        assert_eq!(
            admin.lock().expect("the admin").logins,
            1,
            "a refusal is not taken for a session ended"
        );
        client.shutdown();
    }
}

#[test]
fn agents_read_without_parameters_and_run_a_job_only_when_the_person_says_yes() {
    let admin = Arc::new(Mutex::new(admin(Version::Three)));
    let address = serve(Arc::clone(&admin));
    let folder = tempfile::tempdir().expect("a folder");
    let settings = settings(&address);
    let mut client = start(&folder, StartedFor::Tools, settings.clone());
    let report = id(&["j", "shop", "11"]);
    let (rows, _) = list(&mut client, "jobs", None);
    assert_eq!(rows.len(), 6);
    let shown = details(&mut client, "jobs", &report);
    assert_eq!(
        field(&shown, "Parameter"),
        None,
        "a parameter may hold a secret"
    );
    let shown = details(&mut client, "runs", &id(&["r", "shop", "103"]));
    assert!(
        shown.text.contains("start invoices sync"),
        "agents read a run's log too"
    );

    let (error, text) = tool(&mut client, "log", json!({"run": 103}));
    assert!(!error, "{text}");
    assert!(
        text.starts_with("The log of run 103 on shop (the program's own words):"),
        "{text}"
    );
    assert!(text.contains("\u{fffd}[31mERROR"), "{text}");
    // A log that repeats the job's parameter: hidden from agents (it may hold a key).
    let (error, text) = tool(&mut client, "log", json!({"run": 101}));
    assert!(!error, "{text}");
    assert!(
        text.contains("start with parameter: ‹parameter›\ndone"),
        "{text}"
    );
    assert!(!text.contains("region=eu-test"), "{text}");
    let shown = details(&mut client, "runs", &id(&["r", "shop", "101"]));
    assert!(!shown.text.contains("region=eu-test"), "{}", shown.text);
    let (error, text) = tool(&mut client, "log", json!({}));
    assert!(error && text.contains("Give the run's id"), "{text}");
    // A run not read (100 is of 26 hours ago, `runs_hours` 24): its parameter is not known.
    let (error, text) = tool(&mut client, "log", json!({"run": 100}));
    assert!(
        error && text.contains("Run 100 is not among the runs read (those of the last 24 hours"),
        "{text}"
    );

    // An agent acts on nothing and changes no list.
    let refused = act(&mut client, "jobs", "run", &report, Some(&[])).expect_err("refused");
    assert!(
        format!("{refused:#}").contains("Agents only read"),
        "{refused:#}"
    );
    client.shutdown();
    assert_eq!(triggers(&admin), Vec::<String>::new());
    assert!(
        !folder.path().join("data").join("added.json").exists(),
        "a run for agents writes nothing"
    );

    // `jobs_run`: the person is asked each time, and sees the job, parameter and admin.
    let (done, asked) = run_answering(&folder, &settings, "no", &json!({"job": 11}));
    assert_eq!(done["isError"], true);
    assert_eq!(asked.len(), 1);
    assert!(
        asked[0].contains("\"Nightly order report\" (id 11, handler nightlyHandler)")
            && asked[0].contains("on the admin shop")
            && asked[0].contains(&format!("{REPORT_PARAMETER} (its saved parameter)")),
        "{}",
        asked[0]
    );
    let (done, _) = run_answering(&folder, &settings, "-32601", &json!({"job": 11}));
    assert!(
        done["content"][0]["text"]
            .as_str()
            .is_some_and(|text| text.contains("cannot be asked")),
        "{done}"
    );
    assert_eq!(
        triggers(&admin),
        Vec::<String>::new(),
        "nothing ran without a yes"
    );
    let (done, asked) = run_answering(
        &folder,
        &settings,
        "yes",
        &json!({"job": 12, "parameter": "full=true"}),
    );
    assert_eq!(done["isError"], false, "{done}");
    assert!(asked[0].contains("parameter: full=true"), "{}", asked[0]);
    let sent = triggers(&admin);
    assert_eq!(sent.len(), 1);
    assert!(
        sent[0].contains("\"id\": \"12\"") && sent[0].contains("\"executorParam\": \"full=true\""),
        "{}",
        sent[0]
    );
    let (done, asked) = run_answering(&folder, &settings, "yes", &json!({"job": 99}));
    assert_eq!(done["isError"], true);
    assert!(asked.is_empty(), "no question for a job not there: {done}");
}

#[test]
fn a_parameter_is_shown_whole_and_one_longer_than_xxl_job_keeps_is_refused_before_asking() {
    let admin = Arc::new(Mutex::new(admin(Version::Three)));
    let address = serve(Arc::clone(&admin));
    let folder = tempfile::tempdir().expect("a folder");
    let settings = settings(&address);
    // A parameter the person sees whole: XXL-Job keeps 512 characters; past that, no question.
    let long = format!("{}TAIL", "a".repeat(508));
    let (done, asked) = run_answering(
        &folder,
        &settings,
        "no",
        &json!({"job": 12, "parameter": long}),
    );
    assert_eq!(done["isError"], true, "the person said no: {done}");
    assert!(asked[0].contains("aaaaTAIL"), "shown whole: {}", asked[0]);
    let longer = format!("{long}!");
    let (done, asked) = run_answering(
        &folder,
        &settings,
        "yes",
        &json!({"job": 12, "parameter": longer}),
    );
    assert_eq!(done["isError"], true);
    assert!(
        done["content"][0]["text"].as_str().is_some_and(
            |text| text.contains("The parameter has 513 characters; XXL-Job keeps at most 512")
        ),
        "{done}"
    );
    assert!(asked.is_empty(), "no question for a parameter too long");
    assert_eq!(triggers(&admin), Vec::<String>::new(), "nothing ran");
}

#[test]
fn a_wrong_password_and_an_address_with_nothing_say_so() {
    let admin = Arc::new(Mutex::new(admin(Version::Three)));
    let address = serve(Arc::clone(&admin));
    let folder = tempfile::tempdir().expect("a folder");
    let mut client = start(
        &folder,
        StartedFor::Window,
        json!({"admins": [
            {"name": "shop", "address": address, "user": "admin"},
            {"name": "nothing", "address": "http://127.0.0.1:9/xxl-job-admin", "user": "admin"},
            {"name": "bad", "address": "xxl.example:8080"}
        ]}),
    );
    let shop = id(&["a", "shop"]);
    let nothing = id(&["a", "nothing"]);
    let rows = rows_when(&mut client, "jobs", |rows| {
        rows.iter()
            .filter(|row| {
                cell(row, "state")
                    .as_str()
                    .is_some_and(|s| s.starts_with("failing"))
            })
            .count()
            == 2
    });
    let said = cell(row(&rows, &shop), "state");
    assert!(
        said.as_str()
            .is_some_and(|s| s.contains("refused the login: 账号或密码错误")),
        "{said}"
    );
    let said = cell(row(&rows, &nothing), "state");
    assert!(
        said.as_str().is_some_and(
            |s| s.contains("nothing took the connection at http://127.0.0.1:9/xxl-job-admin")
        ),
        "{said}"
    );
    assert_eq!(
        rows.len(),
        2,
        "the admin with a bad address is not used: {rows:?}"
    );
    client.shutdown();
}

#[test]
fn names_written_to_harm_the_terminal_are_shown_plain() {
    let admin = Arc::new(Mutex::new(admin(Version::Three)));
    {
        let mut admin = admin.lock().expect("the admin");
        admin.jobs[0]["jobDesc"] = json!("report\u{1b}]0;owned\u{7}\nnight");
        admin.groups[0]["title"] = json!("Orders\u{202e}txt");
    }
    let address = serve(Arc::clone(&admin));
    let folder = tempfile::tempdir().expect("a folder");
    let mut client = start(&folder, StartedFor::Window, settings(&address));
    let rows = rows_when(&mut client, "jobs", |rows| rows.len() >= 6);
    let job = row(&rows, &id(&["j", "shop", "11"]));
    assert_eq!(
        cell(job, "description"),
        "report\u{fffd}]0;owned\u{fffd} night"
    );
    let group = row(&rows, &id(&["e", "shop", "1"]));
    assert_eq!(
        cell(group, "description"),
        "Orders\u{fffd}txt (orders-executor)"
    );
    client.shutdown();
}

#[test]
fn admins_are_added_changed_and_removed_with_their_password_a_secret() {
    use unifyterm_plugin::types::{SourceRemoveParams, SourcesListParams};
    use unifyterm_plugin::wire::{AddSource, ListSources, RemoveSource, UpdateSource};
    use unifyterm_secrets::{FILE, Keeper, Key};

    let admin = Arc::new(Mutex::new(admin(Version::Three)));
    let address = serve(Arc::clone(&admin));
    let folder = tempfile::tempdir().expect("a folder");
    let keeper = || {
        Keeper::given(
            folder.path().join(FILE),
            Key::from_text("a long enough key for the tests").expect("a key"),
        )
    };
    keeper()
        .open()
        .expect("open")
        .set("plugin:jobs", "jobs-shop", PASSWORD)
        .expect("kept");
    let (mut client, _) = Client::start(
        &[plugin()],
        &params(&folder, StartedFor::Window, json!({})),
        Host::new("jobs", Some(keeper())),
    )
    .expect("started");

    // A bad address is refused, and nothing kept.
    let params = serde_json::from_value(json!({"view": "admins", "fields":
        {"name": "shop", "address": "xxl.example:8080", "user": "admin"}}))
    .expect("params");
    let refused = client.call::<AddSource>(&params).expect_err("refused");
    assert!(refused.to_string().contains("(address)"), "{refused}");
    let params = serde_json::from_value(json!({"view": "admins", "fields":
        {"name": "shop", "address": address, "user": "admin", "password": {"secret": "jobs-shop"}}}))
    .expect("params");
    let added = client.call::<AddSource>(&params).expect("added");
    assert_eq!(added.id, "shop");
    let kept =
        std::fs::read_to_string(folder.path().join("data").join("added.json")).expect("kept");
    assert!(
        kept.contains("\"password_secret\": \"jobs-shop\"")
            || kept.contains("\"password_secret\":\"jobs-shop\""),
        "{kept}"
    );
    assert!(!kept.contains(PASSWORD), "{kept}");
    let rows = rows_when(&mut client, "jobs", |rows| rows.len() >= 6);
    assert_eq!(rows.len(), 6);
    let listed = client
        .call::<ListSources>(&SourcesListParams {
            view: "admins".into(),
        })
        .expect("listed");
    let state = serde_json::to_value(&listed.sources[0].state).expect("JSON");
    assert!(state.to_string().contains("4 jobs"), "{state}");

    // Changed to a user it does not know: the login is refused, and said.
    let params = serde_json::from_value(
        json!({"view": "admins", "id": "shop", "fields": {"user": "nobody"}}),
    )
    .expect("params");
    client.call::<UpdateSource>(&params).expect("changed");
    let shop = id(&["a", "shop"]);
    let rows = rows_when(&mut client, "jobs", |rows| {
        rows.iter().any(|row| row.id == shop)
    });
    assert!(
        cell(row(&rows, &shop), "state")
            .as_str()
            .is_some_and(|s| s.contains("refused the login")),
        "{rows:?}"
    );
    client
        .call::<RemoveSource>(&SourceRemoveParams {
            view: "admins".into(),
            id: "shop".into(),
        })
        .expect("removed");
    let rows = rows_when(&mut client, "jobs", <[Row]>::is_empty);
    assert_eq!(rows.len(), 0);
    let kept =
        std::fs::read_to_string(folder.path().join("data").join("added.json")).expect("kept");
    assert_eq!(kept.trim(), "[]");
    client.shutdown();
}

#[test]
fn runs_added_between_pages_are_listed_once_and_hand_written_addresses_are_said_so() {
    let admin = Arc::new(Mutex::new(admin(Version::Three)));
    {
        let mut admin = admin.lock().expect("the admin");
        // 600 runs in the last hour, newest first; 3 more come once the first page is read.
        let runs: Vec<Value> = (1..=600)
            .rev()
            .map(|id| run(id, 11, 60 - id / 10, 200, ""))
            .collect();
        admin.runs = json!(runs);
        admin.added_after_first_page = (601..=603)
            .rev()
            .map(|id| run(id, 11, 0, 200, ""))
            .collect();
        admin.groups[1]["addressType"] = json!(1);
        admin.groups[1]["addressList"] = json!("http://10.0.0.9:9999/");
    }
    let address = serve(Arc::clone(&admin));
    let folder = tempfile::tempdir().expect("a folder");
    let mut client = start(&folder, StartedFor::Window, settings(&address));
    let rows = rows_when(&mut client, "runs", |rows| rows.len() >= 600);
    let unique: std::collections::BTreeSet<&str> = rows.iter().map(|row| row.id.as_str()).collect();
    assert_eq!(unique.len(), rows.len(), "no run listed twice");
    assert_eq!(rows.len(), 600);
    let pages: Vec<String> = admin
        .lock()
        .expect("the admin")
        .asked
        .iter()
        .filter(|asked| asked.starts_with("joblog/pageList"))
        .map(|asked| {
            asked
                .split("\"start\": \"")
                .nth(1)
                .unwrap_or_default()
                .split('"')
                .next()
                .unwrap_or_default()
                .to_owned()
        })
        .collect();
    assert_eq!(pages, ["0", "500"], "the next page from what was given");

    let rows = rows_when(&mut client, "jobs", |rows| rows.len() >= 6);
    assert_eq!(
        cell(row(&rows, &id(&["e", "shop", "2"])), "state"),
        "1 written by hand"
    );
    assert_eq!(
        cell(row(&rows, &id(&["e", "shop", "1"])), "state"),
        "1 online"
    );
    let shown = details(&mut client, "jobs", &id(&["j", "shop", "21"]));
    assert!(
        shown
            .text
            .contains("written by hand: whether they are up is not known"),
        "{}",
        shown.text
    );
    client.shutdown();
}

#[test]
fn an_admin_that_does_not_answer_says_so_and_its_connections_close() {
    let listener = TcpListener::bind("127.0.0.1:0").expect("a port");
    let address = format!(
        "http://{}/xxl-job-admin",
        listener.local_addr().expect("its address")
    );
    let taken = Arc::new(Mutex::new(Vec::new()));
    {
        let taken = Arc::clone(&taken);
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(stream) = stream else { return };
                taken.lock().expect("taken").push(stream);
            }
        });
    }
    let folder = tempfile::tempdir().expect("a folder");
    let mut client = start(&folder, StartedFor::Window, settings(&address));
    let shop = id(&["a", "shop"]);
    let began = Instant::now();
    let until = began + Duration::from_secs(25);
    let rows = loop {
        let (rows, _) = list(&mut client, "jobs", None);
        if rows.iter().any(|row| row.id == shop) {
            break rows;
        }
        assert!(Instant::now() < until, "no failure said");
        std::thread::sleep(Duration::from_millis(200));
    };
    let took = began.elapsed();
    let said = cell(row(&rows, &shop), "state");
    assert!(
        said.as_str()
            .is_some_and(|s| s.contains(&format!("no answer from {address} within 10 s"))),
        "{said}"
    );
    assert!(
        took >= Duration::from_secs(9) && took < Duration::from_secs(20),
        "{took:?}"
    );
    // Every connection it opened is closed: a read of each ends (0 bytes), none waits.
    std::thread::sleep(Duration::from_millis(500));
    let streams = std::mem::take(&mut *taken.lock().expect("taken"));
    assert!(!streams.is_empty());
    for mut stream in streams {
        stream
            .set_read_timeout(Some(Duration::from_secs(2)))
            .expect("a time out");
        // What the plugin sent (its request) first, then the end.
        let mut sent = Vec::new();
        let read = std::io::Read::read_to_end(&mut stream, &mut sent);
        assert!(
            read.is_ok()
                || read
                    .as_ref()
                    .is_err_and(|error| error.kind() == std::io::ErrorKind::ConnectionReset
                        || error.kind() == std::io::ErrorKind::ConnectionAborted),
            "a connection left open: {read:?} after {} bytes",
            sent.len()
        );
    }
    client.shutdown();
}

#[test]
fn runs_hours_and_refresh_seconds_take_effect() {
    let admin = Arc::new(Mutex::new(admin(Version::Three)));
    let address = serve(Arc::clone(&admin));
    let folder = tempfile::tempdir().expect("a folder");
    let mut settings = settings(&address);
    // 48 hours: the run of a day and more ago (100) is listed. 1 s is below the least, 10 s.
    settings["runs_hours"] = json!(48);
    settings["refresh_seconds"] = json!(1);
    let mut client = start(&folder, StartedFor::Window, settings);
    let rows = rows_when(&mut client, "runs", |rows| rows.len() >= 4);
    assert!(
        rows.iter().any(|row| row.id == id(&["r", "shop", "100"])),
        "{rows:?}"
    );
    let read_at = |admin: &Arc<Mutex<Admin>>| {
        admin
            .lock()
            .expect("the admin")
            .asked
            .iter()
            .filter(|asked| asked.starts_with("jobgroup/pageList"))
            .count()
    };
    let first = Instant::now();
    let reads = read_at(&admin);
    while read_at(&admin) == reads {
        assert!(first.elapsed() < Duration::from_secs(15), "not read again");
        std::thread::sleep(Duration::from_millis(50));
    }
    let after = first.elapsed();
    assert!(
        after > Duration::from_secs(8) && after < Duration::from_secs(12),
        "read again after {after:?}, not after the least, 10 s"
    );
    client.shutdown();
}

#[test]
fn an_older_unifyterm_is_offered_what_it_can_draw() {
    let folder = tempfile::tempdir().expect("a folder");
    let manifest_at = |version: &str| {
        let mut asked = params(&folder, StartedFor::Window, json!({}));
        asked.host.version = version.into();
        let (client, _) =
            Client::start(&[plugin()], &asked, Host::new("jobs", None)).expect("started");
        let manifest = serde_json::to_value(&client.manifest).expect("JSON");
        client.shutdown();
        manifest
    };
    let views = |manifest: &Value| -> Vec<String> {
        manifest["views"]
            .as_array()
            .expect("views")
            .iter()
            .map(|view| view["id"].as_str().unwrap_or_default().to_owned())
            .collect()
    };
    let keys = |manifest: &Value| -> Vec<String> {
        manifest["actions"]
            .as_array()
            .expect("actions")
            .iter()
            .map(|action| action["key"].as_str().unwrap_or_default().to_owned())
            .collect()
    };
    let new = manifest_at("0.40.0");
    assert_eq!(views(&new), ["jobs", "runs", "job_runs", "admins"]);
    assert_eq!(keys(&new), ["r", "L", "T", "R"]);
    // 0.25: no view opened from a row, so no `L`; the tree and numbers are there.
    let older = manifest_at("0.25.0");
    assert_eq!(views(&older), ["jobs", "runs", "admins"]);
    assert_eq!(keys(&older), ["r", "T", "R"]);
    assert_eq!(older["views"][0]["components"][1]["tree"], true);
    // 0.21: the admins view, no agents' reading, no tree, no numbers.
    let oldest = manifest_at("0.21.0");
    assert_eq!(views(&oldest), ["jobs", "runs", "admins"]);
    assert_eq!(oldest["views"][0].get("agents"), None);
    assert_eq!(oldest["views"][0].get("components"), None);
}

#[test]
fn three_runs_on_the_same_admin_give_the_same_rows() {
    let admin = Arc::new(Mutex::new(admin(Version::Three)));
    let address = serve(Arc::clone(&admin));
    let mut seen: Vec<String> = Vec::new();
    for _ in 0..3 {
        // Separate processes: a `HashMap`'s order changes from one process to the next.
        let folder = tempfile::tempdir().expect("a folder");
        let mut client = start(&folder, StartedFor::Window, settings(&address));
        let jobs = rows_when(&mut client, "jobs", |rows| rows.len() >= 6);
        let runs = rows_when(&mut client, "runs", |rows| rows.len() >= 3);
        let (_, job_counts) = list(&mut client, "jobs", None);
        let (_, run_counts) = list(&mut client, "runs", None);
        seen.push(
            serde_json::to_string(&json!([
                serde_json::to_value(&jobs).expect("JSON"),
                serde_json::to_value(&runs).expect("JSON"),
                job_counts,
                run_counts
            ]))
            .expect("JSON"),
        );
        client.shutdown();
    }
    assert!(seen[0].len() > 1000, "{}", seen[0]);
    assert_eq!(seen[0], seen[1]);
    assert_eq!(seen[1], seen[2]);
}

#[test]
fn reading_again_while_a_read_finds_its_session_taken_reads_again() {
    let admin = Arc::new(Mutex::new(admin(Version::Three)));
    // The first session ends: the plugin logs in again, and reads.
    admin.lock().expect("the admin").ended_logins = 1;
    let address = serve(Arc::clone(&admin));
    let folder = tempfile::tempdir().expect("a folder");
    let mut client = start(&folder, StartedFor::Window, settings(&address));
    rows_when(&mut client, "jobs", |rows| rows.len() >= 6);
    let asked = |admin: &Arc<Mutex<Admin>>| admin.lock().expect("the admin").asked.len();
    // Another login ends the second session too; the admin says so in 1.5 s. The person reads
    // again (`R`), and once that read has asked, again: the first read will find its session
    // taken (the second end in a few seconds) after the second `R`.
    let before = {
        let mut admin = admin.lock().expect("the admin");
        admin.ended_logins = 2;
        admin.slow_logged_out = Duration::from_millis(1500);
        admin.asked.len()
    };
    act(&mut client, "jobs", "refresh", "", None).expect("read again");
    let until = Instant::now() + WAIT;
    while asked(&admin) == before {
        assert!(Instant::now() < until, "not read again");
        std::thread::sleep(Duration::from_millis(10));
    }
    act(&mut client, "jobs", "refresh", "", None).expect("read again");
    // That second `R` reads again: a new login (the third), whose session lasts.
    while admin.lock().expect("the admin").logins < 3 {
        assert!(Instant::now() < until, "not read after the second R");
        std::thread::sleep(Duration::from_millis(10));
    }
    let shop = id(&["a", "shop"]);
    let rows = rows_when(&mut client, "jobs", |rows| {
        rows.len() >= 6 && !rows.iter().any(|row| row.id == shop)
    });
    assert_eq!(rows.len(), 6);
    assert_eq!(admin.lock().expect("the admin").logins, 3);
    client.shutdown();
}

#[test]
fn a_cut_read_a_broken_saved_file_and_no_admins_say_so() {
    // 2,001 runs in the last hour: the first 2,000 are read, and the jobs view says so.
    let admin = Arc::new(Mutex::new(admin(Version::Three)));
    admin.lock().expect("the admin").runs = json!(
        (1..=2001)
            .rev()
            .map(|id| run(id, 11, 0, 200, ""))
            .collect::<Vec<_>>()
    );
    let address = serve(Arc::clone(&admin));
    let folder = tempfile::tempdir().expect("a folder");
    // A saved file that is not JSON: put aside, and the settings' admin read.
    let data = folder.path().join("data");
    std::fs::create_dir_all(&data).expect("the data folder");
    std::fs::write(data.join("added.json"), "{ not json").expect("written");
    let mut client = start(&folder, StartedFor::Window, settings(&address));
    let runs = rows_when(&mut client, "runs", |rows| rows.len() >= 2000);
    assert_eq!(runs.len(), 2000);
    let rows = rows_when(&mut client, "jobs", |rows| rows.len() >= 7);
    let state = cell(row(&rows, &id(&["a", "shop"])), "state");
    assert!(
        state
            .as_str()
            .is_some_and(|s| s.ends_with("the first 2,000 jobs or runs only")),
        "{state}"
    );
    assert_eq!(
        row(&rows, &id(&["a", "shop"])).tone,
        None,
        "cut short is no error"
    );
    assert!(!data.join("added.json").exists(), "put aside");
    let aside: Vec<String> = std::fs::read_dir(&data)
        .expect("the data folder")
        .filter_map(|entry| entry.ok()?.file_name().into_string().ok())
        .filter(|name| name.starts_with("added.json"))
        .collect();
    assert_eq!(aside.len(), 1, "{aside:?}");
    client.shutdown();

    // No admin: nothing listed, and agents are told how to add one.
    let folder = tempfile::tempdir().expect("a folder");
    let mut client = start(&folder, StartedFor::Window, json!({}));
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(list(&mut client, "jobs", None).0.len(), 0);
    assert_eq!(list(&mut client, "runs", None).0.len(), 0);
    client.shutdown();
    let mut client = start(&folder, StartedFor::Tools, json!({}));
    let (error, text) = tool(&mut client, "log", json!({"run": 1}));
    assert!(error && text.contains("No admin is set up"), "{text}");
    client.shutdown();
}

#[test]
fn the_words_follow_unifyterm_s_language_and_the_setting_over_it() {
    let admin = Arc::new(Mutex::new(admin(Version::Three)));
    let address = serve(Arc::clone(&admin));
    let words_of = |host_locale: &str, locale_setting: Option<&str>| {
        let folder = tempfile::tempdir().expect("a folder");
        let mut settings = settings(&address);
        if let Some(locale) = locale_setting {
            settings["locale"] = json!(locale);
        }
        let mut asked = params(&folder, StartedFor::Window, settings);
        asked.locale = host_locale.into();
        let (mut client, _) =
            Client::start(&[plugin()], &asked, Host::new("jobs", None)).expect("started");
        let manifest = serde_json::to_value(&client.manifest).expect("JSON");
        let rows = rows_when(&mut client, "jobs", |rows| rows.len() >= 6);
        client.shutdown();
        (
            manifest["views"][0]["filters"].clone(),
            cell(row(&rows, &id(&["e", "shop", "1"])), "state"),
            cell(row(&rows, &id(&["j", "shop", "11"])), "result"),
        )
    };
    let zh = (
        json!(["全部", "失败", "正在执行", "已停止"]),
        json!("1 个在线"),
        json!("成功"),
    );
    let en = (
        json!(["All", "Failed", "Running now", "Stopped"]),
        json!("1 online"),
        json!("success"),
    );
    assert_eq!(words_of("zh-CN", None), zh);
    assert_eq!(
        words_of("en", Some("zh-CN")),
        zh,
        "the setting over UnifyTerm's language"
    );
    assert_eq!(words_of("zh-CN", Some("en")), en);
    assert_eq!(words_of("en", None), en);
}

#[test]
fn an_admin_that_cannot_be_saved_is_not_added() {
    use unifyterm_plugin::types::SourcesListParams;
    use unifyterm_plugin::wire::{AddSource, ListSources};

    let admin = Arc::new(Mutex::new(admin(Version::Three)));
    let address = serve(Arc::clone(&admin));
    let folder = tempfile::tempdir().expect("a folder");
    // Where the file goes, a folder: it cannot be written.
    std::fs::create_dir_all(folder.path().join("data").join("added.json")).expect("a folder");
    let mut client = start(&folder, StartedFor::Window, json!({}));
    let params = serde_json::from_value(json!({"view": "admins", "fields":
        {"name": "shop", "address": address, "user": "admin"}}))
    .expect("params");
    let refused = client.call::<AddSource>(&params).expect_err("not saved");
    assert!(refused.to_string().contains("added.json"), "{refused}");
    let listed = client
        .call::<ListSources>(&SourcesListParams {
            view: "admins".into(),
        })
        .expect("listed");
    assert_eq!(listed.sources.len(), 0, "not added: {listed:?}");
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(list(&mut client, "jobs", None).0.len(), 0);
    assert_eq!(admin.lock().expect("the admin").logins, 0, "not read");
    client.shutdown();
}

#[test]
fn tools_given_wrong_input_say_what_is_needed() {
    let admin = Arc::new(Mutex::new(admin(Version::Three)));
    let address = serve(Arc::clone(&admin));
    let folder = tempfile::tempdir().expect("a folder");
    let mut settings = settings(&address);
    let second = settings["admins"][0].clone();
    settings["admins"].as_array_mut().expect("admins").push(
        json!({"name": "depot", "address": second["address"], "user": "admin",
                     "password_env": second["password_env"]}),
    );
    let mut client = start(&folder, StartedFor::Tools, settings);
    let said = |client: &mut Client, name: &str, arguments: Value| tool(client, name, arguments);
    for (name, arguments, needed) in [
        (
            "log",
            json!({"run": 103}),
            "There is more than one admin: name one",
        ),
        (
            "log",
            json!({"admin": "nowhere", "run": 103}),
            "No admin named nowhere",
        ),
        (
            "log",
            json!({"admin": "shop", "run": "abc"}),
            "Give the run's id",
        ),
        (
            "log",
            json!({"admin": "shop", "run": 1.5}),
            "Give the run's id",
        ),
        (
            "log",
            json!({"admin": "shop", "run": -1}),
            "Run -1 is not among the runs read",
        ),
        ("run", json!({"admin": "shop"}), "Give the job's id"),
        ("run", json!({"admin": "shop", "job": 99}), "99"),
        ("nothing", json!({}), "no tool \"nothing\""),
    ] {
        let (error, text) = said(&mut client, name, arguments.clone());
        assert!(error && text.contains(needed), "{name} {arguments}: {text}");
    }
    // A run's id given as text is read; the second admin is named.
    let (error, text) = said(&mut client, "log", json!({"admin": "depot", "run": "103"}));
    assert!(
        !error && text.starts_with("The log of run 103 on depot"),
        "{text}"
    );
    client.shutdown();
    assert_eq!(triggers(&admin), Vec::<String>::new());
}

/// Started for the web page beside the window: it says so; it reads the jobs when asked,
/// a job's parameter shown (the person reads it, not agents); an admin added on the web page is
/// the window's at once (one file); refresh reads now; nothing is told.
#[test]
fn a_run_for_the_web_page_reads_when_asked_and_shares_the_admins() {
    use ut_testkit::web::{WebRun, methods};
    let admin = Arc::new(Mutex::new(admin(Version::Three)));
    let address = serve(Arc::clone(&admin));
    let folder = tempfile::tempdir().expect("a folder");
    let settings = settings(&address);
    let mut window = start(&folder, StartedFor::Window, settings.clone());
    let mut web = WebRun::start(
        std::path::Path::new(&plugin()),
        &folder.path().join("data"),
        &settings,
    );
    assert_eq!(web.manifest["startedFor"], "web");
    let jobs = web
        .call("rows/list", &json!({"view": "jobs"}))
        .expect("rows");
    assert_eq!(jobs["rows"].as_array().map(Vec::len), Some(6), "{jobs}");
    let report = web
        .call(
            "row/get",
            &json!({"view": "jobs", "id": id(&["j", "shop", "11"])}),
        )
        .expect("details");
    let parameter = report["fields"]
        .as_array()
        .expect("fields")
        .iter()
        .find(|field| field["label"] == "Parameter")
        .and_then(|field| field["value"].as_str())
        .map(str::to_owned);
    assert_eq!(parameter.as_deref(), Some(REPORT_PARAMETER), "the person's");

    web.call(
        "sources/add",
        &json!({"view": "admins", "fields": {"name": "lab", "address": address, "user": "admin"}}),
    )
    .expect("added");
    let listed = window
        .call::<unifyterm_plugin::wire::ListSources>(
            &serde_json::from_value(json!({"view": "admins"})).expect("params"),
        )
        .expect("listed");
    let names: Vec<String> = serde_json::to_value(&listed).expect("JSON")["sources"]
        .as_array()
        .expect("sources")
        .iter()
        .filter_map(|entry| entry["fields"]["name"].as_str().map(str::to_owned))
        .collect();
    assert_eq!(names, ["shop", "lab"], "the web page's at once");

    let asked = admin.lock().expect("the admin").asked.len();
    web.call("action/run", &json!({"action": "refresh", "view": "jobs"}))
        .expect("refreshed");
    assert!(
        admin.lock().expect("the admin").asked.len() > asked,
        "refresh reads now"
    );
    assert_eq!(
        methods(&web.notices(Duration::from_secs(1))),
        Vec::<String>::new()
    );
    window.shutdown();
}
