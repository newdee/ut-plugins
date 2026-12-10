//! The plugin on a real Redis (or Valkey) server, as UnifyTerm runs it. It runs only when the
//! server is named in the environment, and says so when it is not:
//!
//! - `DB_TEST_REDIS`: `host:port|user|database` (user and database may be empty);
//! - `DB_TEST_PASSWORD`: its password, if it has one (read through `password_env`).
//!
//! The test makes its own keys (`ut_test_<process>:...`), shows only those (the connection's
//! `keys` pattern), and deletes them at the end. The time test needs `DEBUG` (a server started
//! with `--enable-debug-command yes`); it is skipped where the server refuses it.

use std::time::{Duration, Instant};

use serde_json::{Value, json};
use unifyterm_plugin::client::{Client, Refused};
use unifyterm_plugin::host::Host;
use unifyterm_plugin::types::{
    ActionDone, ActionRunParams, FormValue, HostInfo, InitializeParams, ItemsListParams, Row,
    RowGetParams, StartedFor, ToolCallParams,
};
use unifyterm_plugin::wire::{CallTool, GetRow, ListRows, RunAction};

const WAIT: Duration = Duration::from_secs(60);
const SEP: char = '\u{1f}';
/// Items of the test list: more than two pages of 500.
const ITEMS: usize = 1203;

struct At {
    address: String,
    user: String,
    database: String,
}

fn at() -> Option<At> {
    let Ok(named) = std::env::var("DB_TEST_REDIS") else {
        eprintln!("DB_TEST_REDIS is not set: the Redis tests are skipped");
        return None;
    };
    let mut parts = named.split('|');
    Some(At {
        address: parts.next().unwrap_or_default().to_owned(),
        user: parts.next().unwrap_or_default().to_owned(),
        database: parts.next().unwrap_or_default().to_owned(),
    })
}

fn settings(at: &At, prefix: &str, query_seconds: u64) -> Value {
    json!({"query_seconds": query_seconds, "connections": [{
        "name": "it", "engine": "redis", "address": at.address, "database": at.database,
        "user": at.user, "password_env": "DB_TEST_PASSWORD", "tls": "off",
        "keys": format!("{prefix}*")}]})
}

fn start(
    at: &At,
    prefix: &str,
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
        settings: settings(at, prefix, query_seconds),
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

/// Runs a command from the window's form: the result's rows, or why it was refused or failed.
fn command(client: &mut Client, text: &str, how: &str) -> Result<Vec<Row>, String> {
    run(
        client,
        "result",
        "query",
        None,
        Some(&[("connection", "it"), ("sql", text), ("run", how)]),
    )
    .map_err(|error| reason(&error))?;
    let deadline = Instant::now() + WAIT;
    loop {
        let rows = rows_page(client, "result", None).0;
        if rows
            .first()
            .is_none_or(|row| !cell(row, "c0").starts_with("Running"))
        {
            // A failure is one row saying why; the history's newest entry says "failed".
            let history = rows_page(client, "history", None).0;
            if history
                .first()
                .is_some_and(|ran| cell(ran, "by") == "failed")
            {
                return Err(first(&rows));
            }
            return Ok(rows);
        }
        assert!(Instant::now() < deadline, "no result: {text}");
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn first(rows: &[Row]) -> String {
    rows.first().map(|row| cell(row, "c0")).unwrap_or_default()
}

fn key_id(key: &str, database: &str) -> String {
    format!("t{SEP}it{SEP}db{database}{SEP}{key}")
}

/// The tree's rows once the keys are read (after `R`).
fn tree(client: &mut Client, wanted: usize) -> Vec<Row> {
    run(client, "tables", "refresh", None, None).expect("read again");
    let deadline = Instant::now() + WAIT;
    loop {
        let rows = rows_page(client, "tables", None).0;
        if rows.iter().filter(|row| row.id.starts_with('t')).count() >= wanted {
            return rows;
        }
        assert!(Instant::now() < deadline, "the keys never showed: {rows:?}");
        std::thread::sleep(Duration::from_millis(100));
    }
}

fn tool(client: &mut Client, name: &str, arguments: Value) -> Value {
    let done = client
        .call_waiting::<CallTool>(
            &ToolCallParams {
                name: name.into(),
                arguments,
            },
            Duration::from_mins(2),
        )
        .expect("answered");
    serde_json::to_value(done).expect("JSON")
}

#[test]
#[allow(clippy::too_many_lines)]
fn redis_as_the_person_and_agents_use_it() {
    let Some(at) = at() else {
        return;
    };
    let database = if at.database.is_empty() {
        "0".to_owned()
    } else {
        at.database.clone()
    };
    let prefix = format!("ut_test_{}:", std::process::id());
    let key = |name: &str| format!("{prefix}{name}");
    let folder = tempfile::tempdir().expect("a folder");
    let mut window = start(&at, &prefix, &folder, StartedFor::Window, 30);

    // Writes off: what the server marks read-only runs; a write is refused before it is sent.
    assert_eq!(
        first(&command(&mut window, "PING", "read only").expect("ran")),
        "PONG"
    );
    let refused =
        command(&mut window, &format!("SET {} 1", key("s")), "read only").expect_err("a write");
    assert!(refused.contains("writes are off"), "{refused}");
    let refused =
        command(&mut window, &format!("SET {} 1", key("s")), "may change").expect_err("writes off");
    assert!(refused.contains("turn writes on with w first"), "{refused}");

    // Writes on: the person's keys made from the form.
    run(
        &mut window,
        "tables",
        "writes",
        Some(&format!("c{SEP}it")),
        None,
    )
    .expect("writes on");
    let list: Vec<String> = (0..ITEMS).map(|n| format!("item{n}")).collect();
    for made in [
        format!(r#"SET {} "{{\"port\": 8080}}""#, key("config")),
        format!("SET {} plain EX 600", key("session")),
        format!("HSET {} f1 one f2 two f10 ten g1 other", key("hash")),
        format!("RPUSH {} {}", key("list"), list.join(" ")),
        format!("SADD {} b a c", key("set")),
        format!("ZADD {} 2 two 1 one 3 three", key("zset")),
        format!("XADD {} * name ada", key("stream")),
    ] {
        command(&mut window, &made, "may change").unwrap_or_else(|why| panic!("{made}: {why}"));
    }
    // Gone in 10 min though the test fails before its DEL (config's time to live is checked first).
    for name in ["hash", "list", "set", "zset", "stream"] {
        command(
            &mut window,
            &format!("EXPIRE {} 600", key(name)),
            "may change",
        )
        .expect("expires");
    }
    // Read-only still only reads, with writes on.
    let refused =
        command(&mut window, &format!("DEL {}", key("set")), "read only").expect_err("a write");
    assert!(refused.contains("may change"), "{refused}");

    // The tree: only this test's keys (the pattern), each with its type, length and time to live.
    let rows = tree(&mut window, 7);
    let keys: Vec<&Row> = rows.iter().filter(|row| row.id.starts_with('t')).collect();
    assert_eq!(keys.len(), 7, "{keys:?}");
    let row_of = |name: &str| {
        keys.iter()
            .find(|row| row.id == key_id(&key(name), &database))
            .unwrap_or_else(|| panic!("{name} in {keys:?}"))
    };
    assert_eq!(cell(row_of("hash"), "kind"), "hash");
    assert_eq!(cell(row_of("hash"), "rows"), "4");
    assert_eq!(cell(row_of("list"), "rows"), ITEMS.to_string());
    assert_eq!(cell(row_of("zset"), "kind"), "zset");
    assert_eq!(cell(row_of("stream"), "kind"), "stream");
    assert!(
        cell(row_of("session"), "comment").starts_with("expires in "),
        "{:?}",
        row_of("session")
    );
    assert_eq!(cell(row_of("config"), "comment"), "");

    // A key's details: its type and length, then its value.
    let details = window
        .call::<GetRow>(&RowGetParams {
            view: "tables".into(),
            id: key_id(&key("config"), &database),
        })
        .expect("details");
    assert!(details.text.contains("\"port\": 8080"), "{}", details.text);
    let labels: Vec<String> = details
        .fields
        .iter()
        .map(|field| format!("{}={}", field.label, field.value))
        .collect();
    assert!(labels.contains(&"Kind=string".to_owned()), "{labels:?}");
    assert!(
        labels
            .iter()
            .any(|label| label.starts_with("Time to live=none")),
        "{labels:?}"
    );
    command(
        &mut window,
        &format!("EXPIRE {} 600", key("config")),
        "may change",
    )
    .expect("expires");

    // Preview: a list paged at the server, 500 rows a page.
    run(
        &mut window,
        "tables",
        "preview",
        Some(&key_id(&key("list"), &database)),
        None,
    )
    .expect("previewed");
    let (page, next) = rows_page(&mut window, "rows", None);
    assert_eq!((page.len(), next.as_deref()), (500, Some("500")));
    assert_eq!(
        (cell(&page[0], "c0"), cell(&page[0], "c1")),
        ("0".to_owned(), "item0".to_owned())
    );
    let (_, next) = rows_page(&mut window, "rows", Some("500"));
    let (tail, end) = rows_page(&mut window, "rows", next.as_deref());
    assert_eq!((tail.len(), end), (ITEMS - 1000, None));
    assert_eq!(
        cell(&tail[tail.len() - 1], "c1"),
        format!("item{}", ITEMS - 1)
    );
    // A hash, sorted, filtered by a pattern on its fields; an order is refused.
    run(
        &mut window,
        "tables",
        "filter",
        Some(&key_id(&key("hash"), &database)),
        Some(&[("where", "f1*"), ("order", "")]),
    )
    .expect("filtered");
    let fields: Vec<String> = rows_page(&mut window, "rows", None)
        .0
        .iter()
        .map(|row| cell(row, "c0"))
        .collect();
    assert_eq!(fields, ["f1", "f10"]);
    let refused = run(
        &mut window,
        "tables",
        "filter",
        Some(&key_id(&key("hash"), &database)),
        Some(&[("where", ""), ("order", "field")]),
    )
    .expect_err("no order");
    assert!(
        reason(&refused).contains("own order"),
        "{}",
        reason(&refused)
    );
    // A zset in its order, with scores.
    run(
        &mut window,
        "tables",
        "preview",
        Some(&key_id(&key("zset"), &database)),
        None,
    )
    .expect("previewed");
    let members: Vec<(String, String)> = rows_page(&mut window, "rows", None)
        .0
        .iter()
        .map(|row| (cell(row, "c0"), cell(row, "c1")))
        .collect();
    assert_eq!(
        members,
        [
            ("one".into(), "1".into()),
            ("two".into(), "2".into()),
            ("three".into(), "3".into())
        ]
    );
    // c: the length.
    let done = run(
        &mut window,
        "tables",
        "count",
        Some(&key_id(&key("set"), &database)),
        None,
    )
    .expect("counted");
    assert!(
        done.note.as_deref().unwrap_or_default().contains('3'),
        "{done:?}"
    );

    // Commands that change the link or never end are refused; so is a dangerous one not chosen so.
    for (text, why) in [
        ("SELECT 1", "changes the link"),
        ("MULTI", "changes the link"),
        ("SUBSCRIBE news", "changes the link"),
        (&format!("BLPOP {} 1", key("list")) as &str, "blocking"),
    ] {
        let refused = command(&mut window, text, "may change").expect_err(text);
        assert!(refused.contains(why), "{text}: {refused}");
    }
    let refused = command(&mut window, "FLUSHDB", "may change").expect_err("dangerous");
    assert!(refused.contains("FLUSHDB"), "{refused}");
    // A subcommand by its own class: OBJECT ENCODING reads; CONFIG GET is the admin's.
    // 1,203 items are past a listpack's 128: a quicklist.
    let encoding = command(
        &mut window,
        &format!("OBJECT ENCODING {}", key("list")),
        "read only",
    );
    assert_eq!(first(&encoding.expect("reads")), "quicklist");
    let refused = command(&mut window, "CONFIG GET maxmemory", "read only").expect_err("admin");
    assert!(refused.contains("may change"), "{refused}");
    // A script that only reads runs read-only; the server keeps it so.
    if let Ok(rows) = command(
        &mut window,
        &format!(
            "EVAL_RO \"return redis.call('GET', KEYS[1])\" 1 {}",
            key("session")
        ),
        "read only",
    ) {
        assert_eq!(first(&rows), "plain");
    }
    // A script that may write is never read-only, whatever its runner's flags say; GET after it
    // reads the key unchanged.
    let script = format!(
        "EVAL \"return redis.call('SET', KEYS[1], 'changed')\" 1 {}",
        key("session")
    );
    let refused = command(&mut window, &script, "read only").expect_err("a script");
    assert!(refused.contains("runs a script"), "{refused}");
    let session = command(&mut window, &format!("GET {}", key("session")), "read only");
    assert_eq!(first(&session.expect("reads")), "plain");

    // Agents: the same keys and the same read-only rule.
    let mut agents = start(&at, &prefix, &folder, StartedFor::Tools, 30);
    let schema = tool(&mut agents, "schema", json!({"connection": "it"}));
    let text = schema["content"][0]["text"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    assert!(
        text.contains(&key("zset")) && text.contains("\"kind\": \"zset\""),
        "{text}"
    );
    let one = tool(
        &mut agents,
        "schema",
        json!({"connection": "it", "table": key("hash")}),
    );
    let text = one["content"][0]["text"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    assert!(
        text.contains("\"kind\": \"hash\"") && text.contains("f10"),
        "{text}"
    );
    let read = tool(
        &mut agents,
        "query",
        json!({"connection": "it", "sql": format!("HGET {} f2", key("hash"))}),
    );
    assert_eq!(read["isError"], false, "{read}");
    assert!(
        read["content"][0]["text"]
            .as_str()
            .unwrap_or_default()
            .contains("two"),
        "{read}"
    );
    let write = tool(
        &mut agents,
        "query",
        json!({"connection": "it", "sql": format!("DEL {}", key("hash"))}),
    );
    assert_eq!(write["isError"], true, "{write}");
    agents.shutdown();

    // Gone: every key this test made.
    let all: Vec<String> = ["config", "session", "hash", "list", "set", "zset", "stream"]
        .iter()
        .map(|name| key(name))
        .collect();
    let deleted =
        command(&mut window, &format!("DEL {}", all.join(" ")), "may change").expect("deleted");
    assert_eq!(first(&deleted), "7");
    window.shutdown();
}

#[test]
fn a_command_past_its_time_is_said_and_the_link_opens_again() {
    let Some(at) = at() else {
        return;
    };
    let prefix = format!("ut_time_{}:", std::process::id());
    let folder = tempfile::tempdir().expect("a folder");
    let mut window = start(&at, &prefix, &folder, StartedFor::Window, 1);
    run(
        &mut window,
        "tables",
        "writes",
        Some(&format!("c{SEP}it")),
        None,
    )
    .expect("writes on");
    let started = Instant::now();
    match command(
        &mut window,
        "DEBUG SLEEP 3",
        "may change, I know it is dangerous",
    ) {
        Err(why) if why.contains("DEBUG command not allowed") => {
            eprintln!("the server refuses DEBUG: the time test is skipped");
            return;
        }
        Err(why) => {
            assert!(why.contains("no answer in 1 s"), "{why}");
            assert!(
                started.elapsed() < Duration::from_secs(3),
                "{:?}",
                started.elapsed()
            );
        }
        Ok(rows) => panic!("answered in time: {rows:?}"),
    }
    // The next command gets a link that works (the broken one was closed).
    std::thread::sleep(Duration::from_secs(3));
    assert_eq!(
        first(&command(&mut window, "PING", "read only").expect("ran")),
        "PONG"
    );
    window.shutdown();
}

/// A long text value is read in part, in the table and in the details, and stays text though
/// the part ends inside a character (each "订" is 3 bytes); bytes past it are never read whole.
#[test]
fn a_long_text_value_is_read_in_part_and_stays_text() {
    let Some(at) = at() else {
        return;
    };
    let database = if at.database.is_empty() {
        "0".to_owned()
    } else {
        at.database.clone()
    };
    let prefix = format!("ut_test_long_{}:", std::process::id());
    let key = format!("{prefix}text");
    let folder = tempfile::tempdir().expect("a folder");
    let mut window = start(&at, &prefix, &folder, StartedFor::Window, 30);
    run(
        &mut window,
        "tables",
        "writes",
        Some(&format!("c{SEP}it")),
        None,
    )
    .expect("writes on");
    let text = "订".repeat(30_000);
    // EX: gone in 10 min though the test fails before its DEL.
    command(
        &mut window,
        &format!("SET {key} {text} EX 600"),
        "may change",
    )
    .expect("made");
    tree(&mut window, 1);

    run(
        &mut window,
        "tables",
        "preview",
        Some(&key_id(&key, &database)),
        None,
    )
    .expect("previewed");
    let (page, _) = rows_page(&mut window, "rows", None);
    let shown = cell(&page[0], "c0");
    assert!(
        shown.starts_with("订订") && shown.ends_with('…'),
        "{}",
        &shown[..30]
    );
    assert_eq!(
        shown.chars().count(),
        200 + 1,
        "a cell's 200 characters and the …"
    );

    let details = window
        .call::<GetRow>(&RowGetParams {
            view: "tables".into(),
            id: key_id(&key, &database),
        })
        .expect("details");
    assert!(details.text.starts_with("订订"), "{}", &details.text[..30]);
    assert!(details.text.ends_with('…'), "cut, and said so");

    command(&mut window, &format!("DEL {key}"), "may change").expect("removed");
}
