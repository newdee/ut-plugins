//! The plugin against real XXL-Job admins (3.x and 2.x), each with an executor that registered as
//! `ut-demo-executor` ("Orders demo") and the made-up jobs of the acceptance's fixture:
//! "Nightly order report" (demoJobHandler, parameter `region=eu-test`) and "Sync made-up invoices"
//! (failingJobHandler). Ignored unless asked for: set `UT_JOBS_ADMINS` to the admins' roots,
//! split by commas, and `UT_JOBS_PASSWORD` to the user `admin`'s password, then run
//! `cargo test -p unifyterm-jobs --test real -- --ignored`.

use std::time::{Duration, Instant};

use serde_json::{Value, json};
use unifyterm_plugin::client::Client;
use unifyterm_plugin::host::Host;
use unifyterm_plugin::types::{
    ActionRunParams, FormValue, HostInfo, InitializeParams, ItemsListParams, Row, RowGetParams,
    StartedFor, ToolCallParams,
};
use unifyterm_plugin::wire::{CallTool, GetRow, ListRows, RunAction};

const WAIT: Duration = Duration::from_secs(60);
/// A parameter of the report's run once: characters the admin escapes in a log.
const GIVEN: &str = "region=eu-test&key=<k1> \"q\"";

fn start(folder: &tempfile::TempDir, started_for: StartedFor, address: &str) -> Client {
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
        settings: json!({"admins": [
            {"name": "real", "address": address, "user": "admin", "password_env": "UT_JOBS_PASSWORD"}
        ]}),
        proxy: None,
        locale: "en".into(),
        started_for,
    };
    let (client, _) = Client::start(
        &[env!("CARGO_BIN_EXE_unifyterm-jobs").to_owned()],
        &params,
        Host::new("jobs", None),
    )
    .expect("started");
    client
}

fn refresh(client: &mut Client) {
    client
        .call::<RunAction>(&ActionRunParams {
            action: "refresh".into(),
            view: "jobs".into(),
            item: None,
            message: None,
            compose: None,
            form: None,
            items: None,
        })
        .expect("read again");
}

/// Logs in to the admin at `address` as `admin`, as a person's browser would; whether the admin
/// is a 3.x (its login is `auth/doLogin`).
fn log_in_elsewhere(address: &str) -> bool {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .max_redirects(0)
        .build()
        .into();
    let password = std::env::var("UT_JOBS_PASSWORD").expect("UT_JOBS_PASSWORD");
    for (path, three) in [("auth/doLogin", true), ("login", false)] {
        let answer = agent
            .post(format!("{address}/{path}"))
            .send_form([("userName", "admin"), ("password", password.as_str())])
            .expect("answered");
        if answer.status() == 200 {
            return three;
        }
    }
    panic!("no login at {address}");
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
        assert!(Instant::now() < until, "not in time: {rows:?}");
        std::thread::sleep(Duration::from_millis(500));
    }
}

fn text(row: &Row, column: &str) -> String {
    row.cells
        .get(column)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned()
}

fn named<'a>(rows: &'a [Row], column: &str, value: &str) -> &'a Row {
    rows.iter()
        .find(|row| text(row, column) == value)
        .unwrap_or_else(|| panic!("no {value:?} in {rows:?}"))
}

#[test]
#[ignore = "needs real XXL-Job admins: UT_JOBS_ADMINS"]
#[allow(clippy::too_many_lines)]
fn real_admins_show_their_jobs_run_one_and_give_its_log() {
    let admins = std::env::var("UT_JOBS_ADMINS").expect("UT_JOBS_ADMINS");
    for address in admins.split(',').map(str::trim) {
        let folder = tempfile::tempdir().expect("a folder");
        let mut client = start(&folder, StartedFor::Window, address);
        let all = rows_when(&mut client, "jobs", |rows| {
            rows.iter()
                .any(|row| text(row, "description") == "Orders demo (ut-demo-executor)")
        });
        let executor = named(&all, "description", "Orders demo (ut-demo-executor)");
        assert_eq!(text(executor, "state"), "1 online", "{address}");
        let report = named(&all, "description", "Nightly order report").clone();
        assert_eq!(text(&report, "schedule"), "CRON 0 0 2 * * ?");
        assert_eq!(report.parent.as_deref(), Some(executor.id.as_str()));
        let details = client
            .call::<GetRow>(&RowGetParams {
                view: "jobs".into(),
                id: report.id.clone(),
            })
            .expect("details");
        assert!(
            details
                .fields
                .iter()
                .any(|field| field.label == "Parameter" && field.value == "region=eu-test"),
            "{details:?}"
        );

        // Run it once with a parameter of its own, of characters the admin escapes in a log; the
        // run shows, succeeds, and its log says the parameter as written.
        let before: Vec<String> = rows(&mut client, "runs")
            .into_iter()
            .map(|row| row.id)
            .collect();
        client
            .call::<RunAction>(&ActionRunParams {
                action: "run".into(),
                view: "jobs".into(),
                item: Some(report.id.clone()),
                message: None,
                compose: None,
                form: Some(
                    [("parameter".to_owned(), FormValue::Text(GIVEN.to_owned()))]
                        .into_iter()
                        .collect(),
                ),
                items: None,
            })
            .expect("ran");
        let runs = rows_when(&mut client, "runs", |rows| {
            rows.iter().any(|row| {
                !before.contains(&row.id)
                    && text(row, "job") == "Nightly order report"
                    && text(row, "handle") == "success"
            })
        });
        let new = runs
            .iter()
            .find(|row| !before.contains(&row.id) && text(row, "job") == "Nightly order report")
            .expect("the new run");
        let details = client
            .call::<GetRow>(&RowGetParams {
                view: "runs".into(),
                id: new.id.clone(),
            })
            .expect("details");
        assert!(
            details
                .text
                .contains(&format!("start demoJobHandler with parameter: {GIVEN}\n")),
            "{address}: {}",
            details.text
        );
        assert!(
            details.text.contains("触发调度") || details.text.contains("Trigger"),
            "{}",
            details.text
        );
        assert!(!details.text.contains("<br>"), "{}", details.text);

        // A job that fails: run once, its run failed with the executor's reason.
        let invoices = named(&all, "description", "Sync made-up invoices").clone();
        let before: Vec<String> = rows(&mut client, "runs")
            .into_iter()
            .map(|row| row.id)
            .collect();
        client
            .call::<RunAction>(&ActionRunParams {
                action: "run".into(),
                view: "jobs".into(),
                item: Some(invoices.id.clone()),
                message: None,
                compose: None,
                form: None,
                items: None,
            })
            .expect("ran");
        let runs = rows_when(&mut client, "runs", |rows| {
            rows.iter().any(|row| {
                !before.contains(&row.id)
                    && text(row, "job") == "Sync made-up invoices"
                    && text(row, "handle") == "failed"
            })
        });
        let given_run = new.id.clone();
        let failed = runs
            .iter()
            .find(|row| !before.contains(&row.id) && text(row, "job") == "Sync made-up invoices")
            .expect("the failed run")
            .clone();
        client.shutdown();

        // An agent reads the log of the failed run.
        let mut client = start(&folder, StartedFor::Tools, address);
        {
            let run: i64 = failed
                .id
                .rsplit('\u{1f}')
                .next()
                .and_then(|id| id.parse().ok())
                .expect("an id");
            let done = client
                .call::<CallTool>(&ToolCallParams {
                    name: "log".into(),
                    arguments: json!({"run": run}),
                })
                .expect("answered");
            let said = done
                .content
                .iter()
                .map(|part| part.text.clone())
                .collect::<String>();
            assert!(!done.is_error, "{said}");
            assert!(
                said.contains("the made-up report service answered 503"),
                "{said}"
            );
        }
        // And of the run with its own parameter: hidden, as written or escaped.
        {
            let run: i64 = given_run
                .rsplit('\u{1f}')
                .next()
                .and_then(|id| id.parse().ok())
                .expect("an id");
            let done = client
                .call::<CallTool>(&ToolCallParams {
                    name: "log".into(),
                    arguments: json!({"run": run}),
                })
                .expect("answered");
            let said = done
                .content
                .iter()
                .map(|part| part.text.clone())
                .collect::<String>();
            assert!(!done.is_error, "{said}");
            assert!(
                said.contains("start demoJobHandler with parameter: ‹parameter›"),
                "{address}: {said}"
            );
            assert!(
                !said.contains("k1") && !said.contains("&lt;"),
                "{address}: {said}"
            );
        }
        client.shutdown();
    }
}

#[test]
#[ignore = "needs real XXL-Job admins: UT_JOBS_ADMINS"]
fn real_admins_another_login_of_the_user_and_a_user_who_is_not_an_admin() {
    let admins = std::env::var("UT_JOBS_ADMINS").expect("UT_JOBS_ADMINS");
    for address in admins.split(',').map(str::trim) {
        let folder = tempfile::tempdir().expect("a folder");
        let mut client = start(&folder, StartedFor::Window, address);
        let shop = "a\u{1f}real";
        rows_when(&mut client, "jobs", |rows| rows.len() > 2);
        // The person logs in with the same user twice, a read after each.
        let three = log_in_elsewhere(address);
        refresh(&mut client);
        std::thread::sleep(Duration::from_secs(3));
        log_in_elsewhere(address);
        refresh(&mut client);
        if three {
            let rows = rows_when(&mut client, "jobs", |rows| {
                rows.iter().any(|row| row.id == shop)
            });
            let state = text(
                rows.iter()
                    .find(|row| row.id == shop)
                    .expect("the admin's row"),
                "state",
            );
            assert!(
                state.contains("another login of the user admin ends the plugin's session"),
                "{address}: {state}"
            );
        } else {
            // 2.x keeps every session: the plugin reads on.
            std::thread::sleep(Duration::from_secs(3));
            let rows = rows(&mut client, "jobs");
            assert!(rows.iter().all(|row| row.id != shop), "{address}: {rows:?}");
        }
        client.shutdown();

        // A user without the admin role: UT_JOBS_READER names the user, and the person running
        // the test sets UT_JOBS_READER_PASSWORD (the plugin reads it, as `password_env` says).
        if let Ok(user) = std::env::var("UT_JOBS_READER") {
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
                settings: json!({"admins": [{"name": "real", "address": address, "user": user,
                                             "password_env": "UT_JOBS_READER_PASSWORD"}]}),
                proxy: None,
                locale: "en".into(),
                started_for: StartedFor::Window,
            };
            let (mut client, _) = Client::start(
                &[env!("CARGO_BIN_EXE_unifyterm-jobs").to_owned()],
                &params,
                Host::new("jobs", None),
            )
            .expect("started");
            let rows = rows_when(&mut client, "jobs", |rows| {
                rows.iter().any(|row| row.id == shop)
            });
            let state = text(&rows[0], "state");
            assert!(
                state.contains(&format!("the user {user} may not list the executors")),
                "{address}: {state}"
            );
            client.shutdown();
        }
    }
}
