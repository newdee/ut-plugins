//! The plugin on real PostgreSQL and MySQL servers, as UnifyTerm runs it. Each test runs only when
//! its server is named in the environment, and says so when it is not:
//!
//! - `DB_TEST_POSTGRES` and `DB_TEST_MYSQL`: `host:port|user|database`;
//! - `DB_TEST_PASSWORD`: the password of both (read by the plugin through `password_env`).
//!
//! Each test makes its own table (named for the test and the process), and drops it at the end.

use std::time::{Duration, Instant};

use serde_json::{Value, json};
use unifyterm_plugin::client::{Client, Refused};
use unifyterm_plugin::host::Host;
use unifyterm_plugin::types::{
    ActionDone, ActionRunParams, FormValue, HostInfo, InitializeParams, ItemsListParams, Row,
    StartedFor, ToolCallParams,
};
use unifyterm_plugin::wire::{CallTool, ListRows, RunAction};

const WAIT: Duration = Duration::from_secs(60);
const SEP: char = '\u{1f}';
/// Rows the test table holds: more than two pages of 500.
const ITEMS: usize = 1203;

/// What differs between the engines in these tests.
struct Server {
    engine: &'static str,
    /// The environment variable naming it.
    variable: &'static str,
    /// The schema the test table is in: PostgreSQL's `public`, MySQL's database.
    schema: fn(&str) -> String,
    create: &'static str,
    fill: &'static str,
    /// A statement that runs for minutes.
    slow: &'static str,
    /// A read that writes (the server must refuse it read-only).
    sneaky: &'static str,
    /// A change that runs for minutes.
    slow_change: &'static str,
}

const POSTGRES: Server = Server {
    engine: "postgres",
    variable: "DB_TEST_POSTGRES",
    schema: |_| "public".to_owned(),
    create: "CREATE TABLE {t} (id integer PRIMARY KEY, name text, price numeric(10,2), data bytea, at timestamp, seq serial)",
    fill: "INSERT INTO {t} (id, name, price, data, at) SELECT n, 'item ' || n, n * 1.25, '\\x00ff'::bytea, TIMESTAMP '2026-01-02 03:04:05' + n * INTERVAL '1 second' FROM generate_series(1, {n}) AS n",
    slow: "SELECT pg_sleep(30)",
    sneaky: "SELECT nextval('{t}_seq_seq')",
    slow_change: "UPDATE {t} SET name = 'z' WHERE id = (SELECT 1 FROM pg_sleep(30))",
};

const MYSQL: Server = Server {
    engine: "mysql",
    variable: "DB_TEST_MYSQL",
    schema: |database| database.to_owned(),
    create: "CREATE TABLE {t} (id integer PRIMARY KEY, name text, price decimal(10,2), data varbinary(16), at datetime, seq integer)",
    // Digits crossed, not a recursive CTE: MySQL stops recursion at 1,000 rows.
    fill: "INSERT INTO {t} (id, name, price, data, at) WITH d (v) AS (SELECT 0 UNION ALL SELECT 1 UNION ALL SELECT 2 UNION ALL SELECT 3 UNION ALL SELECT 4 UNION ALL SELECT 5 UNION ALL SELECT 6 UNION ALL SELECT 7 UNION ALL SELECT 8 UNION ALL SELECT 9), n (v) AS (SELECT a.v * 1000 + b.v * 100 + c.v * 10 + e.v + 1 FROM d a, d b, d c, d e) SELECT v, CONCAT('item ', v), v * 1.25, x'00ff', TIMESTAMP '2026-01-02 03:04:05' + INTERVAL v SECOND FROM n WHERE v <= {n}",
    slow: "SELECT COUNT(*) FROM information_schema.columns a, information_schema.columns b, information_schema.columns c",
    sneaky: "SELECT 1 INTO @x FROM {t} LIMIT 1 FOR UPDATE",
    // max_execution_time is for SELECT only: this one is an UPDATE.
    slow_change: "UPDATE {t} SET name = (SELECT COUNT(*) FROM information_schema.columns a, information_schema.columns b, information_schema.columns c) WHERE id = 1",
};

struct At {
    address: String,
    user: String,
    database: String,
}

fn at(server: &Server) -> Option<At> {
    let Ok(named) = std::env::var(server.variable) else {
        eprintln!(
            "{} is not set: the {} tests are skipped",
            server.variable, server.engine
        );
        return None;
    };
    let mut parts = named.split('|');
    Some(At {
        address: parts.next().unwrap_or_default().to_owned(),
        user: parts.next().unwrap_or_default().to_owned(),
        database: parts.next().unwrap_or_default().to_owned(),
    })
}

fn start(
    server: &Server,
    at: &At,
    folder: &tempfile::TempDir,
    started_for: StartedFor,
    query_seconds: u64,
) -> Client {
    let params = InitializeParams {
        protocol: unifyterm_plugin::PROTOCOL,
        host: HostInfo {
            name: "UnifyTerm".into(),
            version: "0.30.0".into(),
            os: std::env::consts::OS.into(),
        },
        data_dir: folder.path().join("data"),
        settings: json!({"query_seconds": query_seconds, "connections": [{
            "name": "it", "engine": server.engine, "address": at.address, "database": at.database,
            "user": at.user, "password_env": "DB_TEST_PASSWORD", "tls": "off"}]}),
        proxy: None,
        locale: "en".into(),
        started_for,
    };
    let (client, left_out) = Client::start(
        &[env!("CARGO_BIN_EXE_unifyterm-db").to_owned()],
        &params,
        Host::new("db", None),
    )
    .expect("started");
    assert!(left_out.is_empty(), "{left_out:?}");
    client
}

fn rows_page(client: &mut Client, view: &str, cursor: Option<&str>) -> (Vec<Row>, Option<String>) {
    let listed = client
        .call::<ListRows>(&ItemsListParams {
            view: view.into(),
            filter: None,
            query: None,
            cursor: cursor.map(str::to_owned),
        })
        .expect("rows");
    (listed.rows, listed.next)
}

fn cell(row: &Row, id: &str) -> String {
    match row.cells.get(id) {
        Some(Value::String(text)) => text.clone(),
        Some(Value::Object(tag)) => tag
            .get("text")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned(),
        Some(other) => other.to_string(),
        None => String::new(),
    }
}

fn run(
    client: &mut Client,
    view: &str,
    action: &str,
    item: Option<&str>,
    form: Option<&[(&str, &str)]>,
) -> anyhow::Result<ActionDone> {
    client.call_waiting::<RunAction>(
        &ActionRunParams {
            action: action.into(),
            view: view.into(),
            item: item.map(str::to_owned),
            message: None,
            compose: None,
            form: form.map(|fields| {
                fields
                    .iter()
                    .map(|(id, value)| ((*id).to_owned(), FormValue::Text((*value).to_owned())))
                    .collect()
            }),
            items: None,
        },
        Duration::from_mins(2),
    )
}

fn reason(error: &anyhow::Error) -> String {
    error
        .downcast_ref::<Refused>()
        .map_or_else(|| format!("{error:#}"), |refused| refused.message.clone())
}

/// Runs a statement from the window's form; its result's first cells, or why it was refused.
fn statement(client: &mut Client, sql: &str, how: &str) -> Result<Vec<Row>, String> {
    run(
        client,
        "result",
        "query",
        None,
        Some(&[("connection", "it"), ("sql", sql), ("run", how)]),
    )
    .map_err(|error| reason(&error))?;
    let deadline = Instant::now() + WAIT;
    loop {
        let rows = rows_page(client, "result", None).0;
        if rows
            .first()
            .is_none_or(|row| !cell(row, "c0").starts_with("Running"))
        {
            return Ok(rows);
        }
        assert!(Instant::now() < deadline, "no result: {sql}");
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn first(rows: &[Row]) -> String {
    rows.first().map(|row| cell(row, "c0")).unwrap_or_default()
}

#[allow(clippy::too_many_lines)]
fn exercise(server: &Server) {
    let Some(at) = at(server) else {
        return;
    };
    let folder = tempfile::tempdir().expect("a folder");
    let name = format!("ut_test_{}_{}", server.engine, std::process::id());
    let fill = |sql: &str| sql.replace("{t}", &name).replace("{n}", &ITEMS.to_string());
    let mut client = start(server, &at, &folder, StartedFor::Window, 2);
    // Writes off: the server's session is read-only.
    let refused = statement(&mut client, &fill(server.create), "read only").expect("ran");
    assert!(
        first(&refused).to_lowercase().contains("read"),
        "{refused:?}"
    );
    let refused =
        statement(&mut client, &fill(server.create), "may change").expect_err("writes off");
    assert!(refused.contains("read-only"), "{refused}");
    run(
        &mut client,
        "tables",
        "writes",
        Some(&format!("c{SEP}it")),
        None,
    )
    .expect("writes on");
    // Writes on, run read only: even DDL is refused (MySQL commits before DDL; its session is
    // made read-only for the run).
    let refused = statement(&mut client, &fill(server.create), "read only").expect("ran");
    assert!(
        first(&refused).to_lowercase().contains("read"),
        "{refused:?}"
    );
    let made = statement(&mut client, &fill(server.create), "may change").expect("made");
    assert!(first(&made).contains("rows changed"), "{made:?}");
    let filled = statement(&mut client, &fill(server.fill), "may change").expect("filled");
    assert!(
        first(&filled).starts_with(&format!("{ITEMS} rows changed")),
        "{filled:?}"
    );
    // A read that writes, run read only: refused by the server.
    let sneaky = statement(&mut client, &fill(server.sneaky), "read only").expect("ran");
    assert!(first(&sneaky).to_lowercase().contains("read"), "{sneaky:?}");
    // Two statements: nothing runs.
    let two = statement(
        &mut client,
        &fill("UPDATE {t} SET name = 'x' WHERE id = 1; SELECT 1"),
        "may change",
    )
    .expect("ran");
    assert!(!first(&two).contains("rows changed"), "{two:?}");
    // A second statement hidden in a comment MySQL runs (`/*! ... */`): nothing of it runs.
    let hidden = statement(
        &mut client,
        &fill("SELECT 1 /*!; UPDATE {t} SET name = 'hidden' WHERE id = 1 */"),
        "may change",
    )
    .expect("ran");
    let name_now = statement(
        &mut client,
        &fill("SELECT name FROM {t} WHERE id = 1"),
        "read only",
    )
    .expect("ran");
    assert_eq!(first(&name_now), "item 1", "{hidden:?}");
    // MySQL: a statement the server cannot prepare is refused, never run as text.
    if server.engine == "mysql" {
        let used =
            statement(&mut client, &format!("USE `{}`", at.database), "read only").expect("ran");
        assert!(first(&used).contains("cannot prepare"), "{used:?}");
    }
    // The tree, read again, has the table.
    run(&mut client, "tables", "refresh", None, None).expect("read again");
    let schema = (server.schema)(&at.database);
    let id = format!("t{SEP}it{SEP}{schema}{SEP}{name}");
    let deadline = Instant::now() + WAIT;
    while !rows_page(&mut client, "tables", None)
        .0
        .iter()
        .any(|row| row.id == id)
    {
        assert!(Instant::now() < deadline, "the table is not in the tree");
        std::thread::sleep(Duration::from_millis(100));
    }
    // The preview: in key order, three pages, values as the server has them.
    run(&mut client, "tables", "preview", Some(&id), None).expect("previewed");
    let (page, next) = rows_page(&mut client, "rows", None);
    assert_eq!(page.len(), 500);
    assert_eq!(cell(&page[0], "c0"), "1");
    assert_eq!(cell(&page[0], "c1"), "item 1");
    assert_eq!(cell(&page[0], "c2"), "1.25");
    assert_eq!(cell(&page[0], "c3"), "\\x00ff");
    assert_eq!(cell(&page[0], "c4"), "2026-01-02 03:04:06");
    assert_eq!(
        cell(&page[0], "c5"),
        if server.engine == "postgres" {
            "1"
        } else {
            "NULL"
        }
    );
    let (page, next) = rows_page(&mut client, "rows", next.as_deref());
    assert_eq!(cell(&page[0], "c0"), "501");
    let (page, next) = rows_page(&mut client, "rows", next.as_deref());
    assert_eq!(page.len(), ITEMS - 1000);
    assert_eq!(next, None);
    // The statement time stops a slow one.
    let started = Instant::now();
    let slow = statement(&mut client, server.slow, "read only").expect("ran");
    assert!(first(&slow).contains("took more than 2 s"), "{slow:?}");
    assert!(
        started.elapsed() < Duration::from_secs(15),
        "{:?}",
        started.elapsed()
    );
    // A slow change is stopped too, and nothing of it is kept.
    let started = Instant::now();
    let slow = statement(&mut client, &fill(server.slow_change), "may change").expect("ran");
    assert!(first(&slow).contains("took more than 2 s"), "{slow:?}");
    assert!(
        started.elapsed() < Duration::from_secs(15),
        "{:?}",
        started.elapsed()
    );
    let kept = statement(
        &mut client,
        &fill("SELECT name FROM {t} WHERE id = 1"),
        "read only",
    )
    .expect("ran");
    assert_eq!(first(&kept), "item 1", "rolled back");
    // And the connection works after it.
    let count =
        statement(&mut client, &fill("SELECT count(*) FROM {t}"), "read only").expect("ran");
    assert_eq!(first(&count), ITEMS.to_string());
    client.shutdown();
    // Agents: db_query reads; a write through it is refused by the server.
    let mut agents = start(server, &at, &folder, StartedFor::Tools, 30);
    let done = agents
        .call::<CallTool>(&ToolCallParams {
            name: "query".into(),
            arguments: json!({"connection": "it", "sql": fill("SELECT id, price FROM {t} ORDER BY id"), "limit": 2}),
        })
        .expect("answered");
    assert!(!done.is_error, "{:?}", done.content);
    let answer: Value = serde_json::from_str(&done.content[0].text).expect("JSON");
    assert_eq!(answer["rows"], json!([["1", "1.25"], ["2", "2.50"]]));
    let done = agents
        .call::<CallTool>(&ToolCallParams {
            name: "query".into(),
            arguments: json!({"connection": "it", "sql": fill("DELETE FROM {t}")}),
        })
        .expect("answered");
    assert!(done.is_error, "a write through db_query");
    agents.shutdown();
    // Clean up: dangerous, so its own choice.
    let mut client = start(server, &at, &folder, StartedFor::Window, 30);
    let refused =
        statement(&mut client, &fill("DROP TABLE {t}"), "may change").expect_err("dangerous");
    assert!(refused.contains("DROP"), "{refused}");
    let dropped = statement(
        &mut client,
        &fill("DROP TABLE {t}"),
        "may change, I know it is dangerous",
    )
    .expect("dropped");
    assert!(first(&dropped).contains("rows changed"), "{dropped:?}");
    client.shutdown();
}

#[test]
fn postgresql_as_the_person_and_agents_use_it() {
    exercise(&POSTGRES);
}

#[test]
fn mysql_as_the_person_and_agents_use_it() {
    exercise(&MYSQL);
}

/// A table whose name holds a space, quotes, a backtick and CJK: the tree, the preview, the
/// count and the details quote it by the engine's rules.
fn odd_names(server: &Server) {
    let Some(at) = at(server) else {
        return;
    };
    let folder = tempfile::tempdir().expect("a folder");
    let name = format!("odd \"q\" `x` 名 {}", std::process::id());
    let quoted = if server.engine == "postgres" {
        format!("\"{}\"", name.replace('"', "\"\""))
    } else {
        format!("`{}`", name.replace('`', "``"))
    };
    let mut client = start(server, &at, &folder, StartedFor::Window, 30);
    run(
        &mut client,
        "tables",
        "writes",
        Some(&format!("c{SEP}it")),
        None,
    )
    .expect("writes on");
    statement(
        &mut client,
        &format!("CREATE TABLE {quoted} (k integer, v text)"),
        "may change",
    )
    .expect("made");
    let filled = statement(
        &mut client,
        &format!("INSERT INTO {quoted} VALUES (1, NULL), (2, '值')"),
        "may change",
    )
    .expect("filled");
    assert!(first(&filled).starts_with("2 rows changed"), "{filled:?}");
    run(&mut client, "tables", "refresh", None, None).expect("read again");
    let schema = (server.schema)(&at.database);
    let id = format!("t{SEP}it{SEP}{schema}{SEP}{name}");
    let deadline = Instant::now() + WAIT;
    while !rows_page(&mut client, "tables", None)
        .0
        .iter()
        .any(|row| row.id == id)
    {
        assert!(Instant::now() < deadline, "the table is not in the tree");
        std::thread::sleep(Duration::from_millis(100));
    }
    run(&mut client, "tables", "count", Some(&id), None).expect("counted");
    run(&mut client, "tables", "preview", Some(&id), None).expect("previewed");
    let (page, _) = rows_page(&mut client, "rows", None);
    let cells: Vec<(String, String)> = page
        .iter()
        .map(|row| (cell(row, "c0"), cell(row, "c1")))
        .collect();
    let mut cells = cells;
    cells.sort();
    assert_eq!(
        cells,
        [
            ("1".to_owned(), "NULL".to_owned()),
            ("2".to_owned(), "值".to_owned())
        ]
    );
    let row = client
        .call::<unifyterm_plugin::wire::GetRow>(&unifyterm_plugin::types::RowGetParams {
            view: "tables".into(),
            id: id.clone(),
        })
        .expect("details");
    assert!(
        row.text.contains('k') && row.text.contains('v'),
        "{}",
        row.text
    );
    let dropped = statement(
        &mut client,
        &format!("DROP TABLE {quoted}"),
        "may change, I know it is dangerous",
    )
    .expect("dropped");
    assert!(first(&dropped).contains("rows changed"), "{dropped:?}");
    client.shutdown();
}

#[test]
fn postgresql_odd_names_are_quoted() {
    odd_names(&POSTGRES);
}

#[test]
fn mysql_odd_names_are_quoted() {
    odd_names(&MYSQL);
}

/// The settings reach the server: `tls = "verify"` asks the server for TLS (this test's servers
/// have none, or a certificate no one signed), a password not given fails the login, and the right
/// one opens it; each connection's state says which.
fn settings_reach_the_server(server: &Server) {
    let Some(at) = at(server) else {
        return;
    };
    let folder = tempfile::tempdir().expect("a folder");
    let one = |name: &str, password_env: &str, tls: &str| {
        json!({"name": name, "engine": server.engine, "address": at.address, "database": at.database,
               "user": at.user, "password_env": password_env, "tls": tls})
    };
    let params = InitializeParams {
        protocol: unifyterm_plugin::PROTOCOL,
        host: HostInfo {
            name: "UnifyTerm".into(),
            version: "0.30.0".into(),
            os: std::env::consts::OS.into(),
        },
        data_dir: folder.path().join("data"),
        settings: json!({"connections": [
            one("c1", "DB_TEST_PASSWORD", "off"),
            one("c2", "DB_TEST_PASSWORD", "verify"),
            one("c3", "DB_TEST_NO_SUCH_VARIABLE", "off"),
            // A variable that holds something else: a wrong password.
            one("c4", server.variable, "off"),
        ]}),
        proxy: None,
        locale: "en".into(),
        started_for: StartedFor::Window,
    };
    let (mut client, _) = Client::start(
        &[env!("CARGO_BIN_EXE_unifyterm-db").to_owned()],
        &params,
        Host::new("db", None),
    )
    .expect("started");
    let deadline = Instant::now() + WAIT;
    let states = loop {
        let rows = rows_page(&mut client, "tables", None).0;
        let state = |name: &str| {
            rows.iter()
                .find(|row| row.id == format!("c{SEP}{name}"))
                .map(|row| {
                    row.cells
                        .values()
                        .map(ToString::to_string)
                        .collect::<Vec<_>>()
                        .join(" ")
                })
                .unwrap_or_default()
        };
        let states = [state("c1"), state("c2"), state("c3"), state("c4")];
        if states
            .iter()
            .all(|one| !one.is_empty() && !one.contains("eading") && !one.contains("not opened"))
        {
            break states;
        }
        assert!(Instant::now() < deadline, "{states:?}");
        std::thread::sleep(Duration::from_millis(100));
    };
    let lower: Vec<String> = states.iter().map(|one| one.to_lowercase()).collect();
    assert!(
        lower[0].contains("connected")
            || lower[0].contains(if server.engine == "postgres" {
                "postgresql"
            } else {
                "mysql"
            }),
        "{states:?}"
    );
    assert!(
        lower[1].contains("tls") || lower[1].contains("ssl") || lower[1].contains("certificate"),
        "{states:?}"
    );
    assert!(
        lower[2].contains("db_test_no_such_variable is not set"),
        "{states:?}"
    );
    assert!(
        lower[3].contains("password authentication failed") || lower[3].contains("access denied"),
        "{states:?}"
    );
    client.shutdown();
}

#[test]
fn postgresql_settings_reach_the_server() {
    settings_reach_the_server(&POSTGRES);
}

#[test]
fn mysql_settings_reach_the_server() {
    settings_reach_the_server(&MYSQL);
}

/// `db_execute` in a run for agents beside the window's run, on the same database: a change is
/// made only after a yes, committed, and seen by the window's own connection.
#[allow(clippy::too_many_lines)]
fn agents_change_a_server_only_when_asked(server: &Server) {
    let Some(at) = at(server) else {
        return;
    };
    let folder = tempfile::tempdir().expect("a folder");
    let name = format!("ut_agents_{}_{}", server.engine, std::process::id());
    let mut window = start(server, &at, &folder, StartedFor::Window, 30);
    run(
        &mut window,
        "tables",
        "writes",
        Some(&format!("c{SEP}it")),
        None,
    )
    .expect("writes on");
    statement(
        &mut window,
        &format!("CREATE TABLE {name} (k integer PRIMARY KEY, v text)"),
        "may change",
    )
    .expect("made");
    statement(
        &mut window,
        &format!("INSERT INTO {name} VALUES (1, 'window')"),
        "may change",
    )
    .expect("filled");
    let execute = |answer: &str, sql: &str| -> (Value, Vec<String>) {
        let mut child = std::process::Command::new(env!("CARGO_BIN_EXE_unifyterm-db"))
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::null())
            .spawn()
            .expect("the plugin");
        let mut input = child.stdin.take().expect("its input");
        let mut output = std::io::BufReader::new(child.stdout.take().expect("its output"));
        let mut send = |message: Value| {
            use std::io::Write as _;
            writeln!(input, "{message}").expect("sent");
            input.flush().expect("flushed");
        };
        let params = json!({"protocol": unifyterm_plugin::PROTOCOL,
            "host": {"name": "UnifyTerm", "version": "0.30.0", "os": std::env::consts::OS},
            "dataDir": folder.path().join("data"), "locale": "en", "startedFor": "tools",
            "settings": {"connections": [{"name": "it", "engine": server.engine, "address": at.address,
                "database": at.database, "user": at.user, "password_env": "DB_TEST_PASSWORD", "tls": "off"}]}});
        send(json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": params}));
        send(json!({"jsonrpc": "2.0", "id": 2, "method": "tool/call",
                    "params": {"name": "execute", "arguments": {"connection": "it", "sql": sql}}}));
        let mut asked = Vec::new();
        let done = loop {
            use std::io::BufRead as _;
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
                send(json!({"jsonrpc": "2.0", "id": message["id"], "result": {"answer": answer}}));
            } else if message["id"] == 2 {
                break message["result"].clone();
            } else if message["id"] == 1 && message.get("error").is_some() {
                panic!("{message}");
            }
        };
        send(json!({"jsonrpc": "2.0", "id": 3, "method": "shutdown"}));
        let _ = child.wait();
        (done, asked)
    };
    let change = format!("UPDATE {name} SET v = 'agent' WHERE k = 1");
    let (done, asked) = execute("no", &change);
    assert_eq!(done["isError"], true, "{done}");
    assert!(asked[0].ends_with(&change), "{asked:?}");
    let now = statement(&mut window, &format!("SELECT v FROM {name}"), "read only").expect("ran");
    assert_eq!(first(&now), "window");
    let (done, _) = execute("yes", &change);
    assert_ne!(done["isError"], true, "{done}");
    let now = statement(&mut window, &format!("SELECT v FROM {name}"), "read only").expect("ran");
    assert_eq!(first(&now), "agent");
    // Writes off in the window: the agent's next change is refused without a question.
    run(
        &mut window,
        "tables",
        "writes",
        Some(&format!("c{SEP}it")),
        None,
    )
    .expect("writes off");
    let (done, asked) = execute("yes", &change);
    assert_eq!(done["isError"], true, "{done}");
    assert!(asked.is_empty(), "{asked:?}");
    run(
        &mut window,
        "tables",
        "writes",
        Some(&format!("c{SEP}it")),
        None,
    )
    .expect("writes on");
    statement(
        &mut window,
        &format!("DROP TABLE {name}"),
        "may change, I know it is dangerous",
    )
    .expect("dropped");
    window.shutdown();
}

#[test]
fn postgresql_agents_change_only_when_asked() {
    agents_change_a_server_only_when_asked(&POSTGRES);
}

#[test]
fn mysql_agents_change_only_when_asked() {
    agents_change_a_server_only_when_asked(&MYSQL);
}

/// A table held by another session (as a long `ALTER TABLE` holds it): the tree is read anyway,
/// in a few seconds, with the table in it.
fn a_held_table_does_not_stop_the_tree(server: &Server) {
    let Some(at) = at(server) else {
        return;
    };
    let folder = tempfile::tempdir().expect("a folder");
    let name = format!("ut_held_{}_{}", server.engine, std::process::id());
    let password = std::env::var("DB_TEST_PASSWORD").unwrap_or_default();
    let (host, port) = at.address.split_once(':').expect("host:port");
    let port: u16 = port.parse().expect("a port");
    // The other session: holds the table until dropped.
    let holder: Box<dyn std::any::Any> = if server.engine == "postgres" {
        let mut other = postgres::Config::new()
            .host(host)
            .port(port)
            .user(&at.user)
            .password(&password)
            .dbname(&at.database)
            .connect(postgres::NoTls)
            .expect("connected");
        other
            .batch_execute(&format!("CREATE TABLE {name} (id integer)"))
            .expect("made");
        // Apart: in one query, the CREATE would be inside the transaction and seen by no one.
        other
            .batch_execute(&format!(
                "BEGIN; LOCK TABLE {name} IN ACCESS EXCLUSIVE MODE"
            ))
            .expect("held");
        Box::new(other)
    } else {
        use mysql::prelude::Queryable as _;
        let options = mysql::OptsBuilder::new()
            .ip_or_hostname(Some(host))
            .tcp_port(port)
            .user(Some(&at.user))
            .pass(Some(&password))
            .db_name(Some(&at.database));
        let mut other = mysql::Conn::new(options).expect("connected");
        other
            .query_drop(format!("CREATE TABLE {name} (id integer)"))
            .expect("made");
        other
            .query_drop(format!("LOCK TABLES {name} WRITE"))
            .expect("held");
        Box::new(other)
    };
    let began = Instant::now();
    let mut client = start(server, &at, &folder, StartedFor::Window, 30);
    let schema = (server.schema)(&at.database);
    let id = format!("t{SEP}it{SEP}{schema}{SEP}{name}");
    let deadline = Instant::now() + WAIT;
    while !rows_page(&mut client, "tables", None)
        .0
        .iter()
        .any(|row| row.id == id)
    {
        assert!(
            Instant::now() < deadline,
            "the held table is not in the tree"
        );
        std::thread::sleep(Duration::from_millis(100));
    }
    let took = began.elapsed();
    assert!(took < Duration::from_secs(5), "{took:?}");
    client.shutdown();
    drop(holder);
    // Cleaned up from a fresh session, once the hold is gone.
    let mut client = start(server, &at, &folder, StartedFor::Window, 30);
    run(
        &mut client,
        "tables",
        "writes",
        Some(&format!("c{SEP}it")),
        None,
    )
    .expect("writes on");
    statement(
        &mut client,
        &format!("DROP TABLE {name}"),
        "may change, I know it is dangerous",
    )
    .expect("dropped");
    client.shutdown();
}

#[test]
fn postgresql_a_held_table_does_not_stop_the_tree() {
    a_held_table_does_not_stop_the_tree(&POSTGRES);
}

#[test]
fn mysql_a_held_table_does_not_stop_the_tree() {
    a_held_table_does_not_stop_the_tree(&MYSQL);
}

/// A statement longer than the catalog's own 5 s runs its whole `query_seconds`, read only and
/// changing; the tree is read after it.
fn a_statement_past_the_catalog_time_runs_its_own_time(
    server: &Server,
    (read, read_gives): (&str, &str),
    change: &str,
) {
    let Some(at) = at(server) else {
        return;
    };
    let folder = tempfile::tempdir().expect("a folder");
    let name = format!("ut_long_{}_{}", server.engine, std::process::id());
    let mut client = start(server, &at, &folder, StartedFor::Window, 30);
    let began = Instant::now();
    let answer = statement(&mut client, read, "read only").expect("ran its 6 s");
    // Its value, not an error (MySQL's SLEEP stopped by its time gives 1, with no error).
    assert_eq!(first(&answer), read_gives);
    let took = began.elapsed();
    assert!(took >= Duration::from_secs(6), "{took:?}");
    run(
        &mut client,
        "tables",
        "writes",
        Some(&format!("c{SEP}it")),
        None,
    )
    .expect("writes on");
    statement(
        &mut client,
        &format!("CREATE TABLE {name} (id integer)"),
        "may change",
    )
    .expect("made");
    statement(
        &mut client,
        &format!("INSERT INTO {name} VALUES (1)"),
        "may change",
    )
    .expect("filled");
    let began = Instant::now();
    let answer = statement(&mut client, &change.replace("{t}", &name), "may change")
        .expect("changed in 6 s");
    assert!(first(&answer).starts_with("1 rows changed"), "{answer:?}");
    assert!(began.elapsed() >= Duration::from_secs(6));
    statement(
        &mut client,
        &format!("DROP TABLE {name}"),
        "may change, I know it is dangerous",
    )
    .expect("dropped");
    run(&mut client, "tables", "refresh", None, None).expect("read again");
    let deadline = Instant::now() + WAIT;
    while !rows_page(&mut client, "tables", None)
        .0
        .iter()
        .any(|row| row.id.starts_with('s'))
    {
        assert!(Instant::now() < deadline, "the tree is not read");
        std::thread::sleep(Duration::from_millis(100));
    }
    client.shutdown();
}

#[test]
fn postgresql_a_statement_past_the_catalog_time_runs_its_own_time() {
    a_statement_past_the_catalog_time_runs_its_own_time(
        &POSTGRES,
        ("SELECT pg_sleep(6)", ""),
        "UPDATE {t} SET id = 2 WHERE id = (SELECT 1 FROM pg_sleep(6))",
    );
}

#[test]
fn mysql_a_statement_past_the_catalog_time_runs_its_own_time() {
    a_statement_past_the_catalog_time_runs_its_own_time(
        &MYSQL,
        ("SELECT SLEEP(6)", "0"),
        "UPDATE {t} SET id = 2 WHERE id = (SELECT 1 FROM (SELECT SLEEP(6)) AS s)",
    );
}

/// The least `query_seconds` (1): a longer read and a longer change are stopped, by the server or
/// by `KILL QUERY`; a quick statement, the tree and a preview still work.
fn the_least_time_still_works(server: &Server, (long_read, stopped_gives): (&str, &str)) {
    let Some(at) = at(server) else {
        return;
    };
    let folder = tempfile::tempdir().expect("a folder");
    let name = format!("ut_least_{}_{}", server.engine, std::process::id());
    let mut client = start(server, &at, &folder, StartedFor::Window, 1);
    let began = Instant::now();
    let answer = statement(&mut client, long_read, "read only").expect("ran");
    assert!(first(&answer).starts_with(stopped_gives), "{answer:?}");
    assert!(
        began.elapsed() < Duration::from_secs(4),
        "{:?}",
        began.elapsed()
    );
    assert_eq!(
        first(&statement(&mut client, "SELECT 41 + 1", "read only").expect("ran")),
        "42"
    );
    run(
        &mut client,
        "tables",
        "writes",
        Some(&format!("c{SEP}it")),
        None,
    )
    .expect("writes on");
    statement(
        &mut client,
        &format!("CREATE TABLE {name} (id integer PRIMARY KEY, name text)"),
        "may change",
    )
    .expect("made");
    let filled = statement(
        &mut client,
        &format!("INSERT INTO {name} (id) VALUES (1), (2)"),
        "may change",
    )
    .expect("ran");
    assert!(first(&filled).starts_with("2 rows changed"), "{filled:?}");
    let began = Instant::now();
    let stopped = statement(
        &mut client,
        &server.slow_change.replace("{t}", &name),
        "may change",
    )
    .expect("ran");
    assert!(
        first(&stopped).contains("took more than 1 s"),
        "{stopped:?}"
    );
    assert!(
        began.elapsed() < Duration::from_secs(5),
        "{:?}",
        began.elapsed()
    );
    let schema = (server.schema)(&at.database);
    let id = format!("t{SEP}it{SEP}{schema}{SEP}{name}");
    run(&mut client, "tables", "refresh", None, None).expect("read again");
    let deadline = Instant::now() + WAIT;
    while !rows_page(&mut client, "tables", None)
        .0
        .iter()
        .any(|row| row.id == id)
    {
        assert!(Instant::now() < deadline, "not in the tree");
        std::thread::sleep(Duration::from_millis(100));
    }
    run(&mut client, "tables", "preview", Some(&id), None).expect("previewed");
    let deadline = Instant::now() + WAIT;
    while rows_page(&mut client, "rows", None).0.len() != 2 {
        assert!(
            Instant::now() < deadline,
            "no preview: {:?}",
            rows_page(&mut client, "rows", None).0
        );
        std::thread::sleep(Duration::from_millis(100));
    }
    statement(
        &mut client,
        &format!("DROP TABLE {name}"),
        "may change, I know it is dangerous",
    )
    .expect("dropped");
    client.shutdown();
}

#[test]
fn postgresql_the_least_time_still_works() {
    the_least_time_still_works(&POSTGRES, ("SELECT pg_sleep(3)", "took more than 1 s"));
}

#[test]
fn mysql_the_least_time_still_works() {
    // SLEEP stopped by the server's time gives 1, with no error.
    the_least_time_still_works(&MYSQL, ("SELECT SLEEP(3)", "1"));
}
