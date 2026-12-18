//! The plugin as UnifyTerm runs it: started and spoken to by UnifyTerm's own client
//! (`unifyterm-plugin`), on SQLite files made here. PostgreSQL and MySQL are tested the same way
//! by `tests/servers.rs` when a server is at hand. Every name and value here is made up.

use std::collections::BTreeMap;
use std::io::{BufRead as _, BufReader, Write as _};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use unifyterm_plugin::client::{Client, Refused};
use unifyterm_plugin::host::Host;
use unifyterm_plugin::types::{
    ActionDone, ActionRunParams, FormValue, HostInfo, InitializeParams, ItemsListParams, Row,
    RowGetParams, SourceAddParams, SourceValue, SourcesListParams, StartedFor, StatsGetParams,
    ToolCallParams,
};
use unifyterm_plugin::wire::{
    AddSource, CallTool, GetRow, GetStats, ListRows, ListSources, RunAction,
};

/// The longest a test waits for what the plugin does in the background.
const WAIT: Duration = Duration::from_secs(30);
const NEW: &str = "0.30.0";
const SEP: char = '\u{1f}';
/// Rows of the made-up orders table: more than two pages of 500.
const ORDERS: usize = 1203;

fn plugin() -> String {
    env!("CARGO_BIN_EXE_unifyterm-db").to_owned()
}

struct Fixture {
    folder: tempfile::TempDir,
}

impl Fixture {
    /// A folder with `shop.db`: customers (3), orders (1,203), a view, an index, a foreign key.
    fn new() -> Self {
        let folder = tempfile::tempdir().expect("a folder");
        let made = rusqlite::Connection::open(folder.path().join("shop.db")).expect("made");
        made.execute_batch(
            "CREATE TABLE customers (id INTEGER PRIMARY KEY, name TEXT NOT NULL, note TEXT DEFAULT 'none');
             CREATE TABLE orders (id INTEGER PRIMARY KEY, customer INTEGER REFERENCES customers(id),
                                  total REAL, photo BLOB);
             CREATE INDEX orders_customer ON orders(customer);
             CREATE VIEW big_orders AS SELECT * FROM orders WHERE total > 100;
             INSERT INTO customers (name) VALUES ('Ada'), ('Lin'), ('Grace');",
        )
        .expect("made");
        made.execute_batch("BEGIN").expect("begun");
        let mut insert = made
            .prepare(
                "INSERT INTO orders (id, customer, total, photo) VALUES (?1, ?2, ?3, x'00ff10')",
            )
            .expect("prepared");
        // Inserted backwards: a preview is in key order, not in the order rows were written.
        for id in (1..=ORDERS).rev() {
            let id = i64::try_from(id).expect("small");
            insert
                .execute(rusqlite::params![
                    id,
                    id % 3 + 1,
                    f64::from(u32::try_from(id).expect("small")) * 0.5
                ])
                .expect("inserted");
        }
        drop(insert);
        made.execute_batch("COMMIT").expect("committed");
        drop(made);
        Self { folder }
    }

    fn path(&self, rel: &str) -> PathBuf {
        self.folder.path().join(rel)
    }

    fn shop(&self) -> String {
        self.path("shop.db").to_string_lossy().into_owned()
    }

    /// The settings: `shop`, the made-up SQLite file.
    fn settings(&self) -> Value {
        json!({"connections": [{"name": "shop", "engine": "sqlite", "address": self.shop()}]})
    }

    fn params(&self, settings: &Value, started_for: StartedFor, version: &str) -> InitializeParams {
        InitializeParams {
            protocol: unifyterm_plugin::PROTOCOL,
            host: HostInfo {
                name: "UnifyTerm".into(),
                version: version.into(),
                os: std::env::consts::OS.into(),
            },
            data_dir: self.path("data"),
            settings: settings.clone(),
            proxy: None,
            locale: "en".into(),
            started_for,
        }
    }

    fn start(&self, settings: &Value, started_for: StartedFor, version: &str) -> Client {
        let (client, left_out) = Client::start(
            &[plugin()],
            &self.params(settings, started_for, version),
            Host::new("db", None),
        )
        .expect("started and greeted");
        assert!(
            left_out.is_empty(),
            "UnifyTerm leaves nothing out: {left_out:?}"
        );
        client
    }

    fn window(&self) -> Client {
        self.start(&self.settings(), StartedFor::Window, NEW)
    }

    fn agents(&self) -> Client {
        self.start(&self.settings(), StartedFor::Tools, NEW)
    }

    fn history(&self) -> Vec<Value> {
        std::fs::read_to_string(self.path("data").join("history.jsonl"))
            .unwrap_or_default()
            .lines()
            .filter_map(|line| serde_json::from_str(line).ok())
            .collect()
    }
}

fn rows_page(
    client: &mut Client,
    view: &str,
    filter: Option<&str>,
    cursor: Option<&str>,
) -> (Vec<Row>, Option<String>) {
    let listed = client
        .call::<ListRows>(&ItemsListParams {
            view: view.into(),
            filter: filter.map(str::to_owned),
            query: None,
            cursor: cursor.map(str::to_owned),
        })
        .expect("rows");
    (listed.rows, listed.next)
}

fn rows_of(client: &mut Client, view: &str) -> Vec<Row> {
    rows_page(client, view, None, None).0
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

fn by_id(rows: &[Row]) -> BTreeMap<String, Row> {
    rows.iter()
        .map(|row| (row.id.clone(), row.clone()))
        .collect()
}

fn until(client: &mut Client, view: &str, what: &str, done: impl Fn(&[Row]) -> bool) -> Vec<Row> {
    let deadline = Instant::now() + WAIT;
    loop {
        let now = rows_of(client, view);
        if done(&now) {
            return now;
        }
        assert!(Instant::now() < deadline, "{what}: {now:?}");
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn table(name: &str) -> String {
    format!("t{SEP}shop{SEP}main{SEP}{name}")
}

fn details(client: &mut Client, view: &str, id: &str) -> (BTreeMap<String, String>, String) {
    let row = client
        .call::<GetRow>(&RowGetParams {
            view: view.into(),
            id: id.into(),
        })
        .expect("details");
    (
        row.fields
            .into_iter()
            .map(|field| (field.label, field.value))
            .collect(),
        row.text,
    )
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
        Duration::from_mins(1),
    )
}

fn reason(error: &anyhow::Error) -> String {
    error
        .downcast_ref::<Refused>()
        .map_or_else(|| format!("{error:#}"), |refused| refused.message.clone())
}

/// Runs a statement from the window's form, and waits for its result.
fn statement(client: &mut Client, sql: &str, how: &str) -> anyhow::Result<Vec<Row>> {
    run(
        client,
        "result",
        "query",
        None,
        Some(&[("connection", "shop"), ("sql", sql), ("run", how)]),
    )?;
    Ok(until(client, "result", "the statement's result", |rows| {
        rows.first()
            .is_none_or(|row| !cell(row, "c0").starts_with("Running"))
    }))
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

/// `db_execute` in a run for agents, spoken to line by line as `ut mcp` does, answering the
/// plugin's `person/confirm` with `answer` (`-32601`: a UnifyTerm that asks nothing); the answer
/// whole, and each question asked.
fn execute_answering(fixture: &Fixture, answer: &str, arguments: &Value) -> (Value, Vec<String>) {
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
    let params = fixture.params(&fixture.settings(), StartedFor::Tools, NEW);
    send(json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": params}));
    send(json!({"jsonrpc": "2.0", "id": 2, "method": "tool/call",
                "params": {"name": "execute", "arguments": arguments}}));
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

fn customers_names(fixture: &Fixture) -> Vec<String> {
    let read = rusqlite::Connection::open(fixture.path("shop.db")).expect("opened");
    let mut statement = read
        .prepare("SELECT name FROM customers ORDER BY id")
        .expect("prepared");
    statement
        .query_map([], |row| row.get(0))
        .expect("read")
        .map(|name| name.expect("a name"))
        .collect()
}

// ---- Tests ----

#[test]
fn the_manifest_offers_five_views_and_four_tools() {
    let fixture = Fixture::new();
    let client = fixture.window();
    assert_eq!(
        ut_testkit::taken_in(&client.manifest),
        Vec::<String>::new(),
        "no action's key is taken first"
    );
    let manifest = serde_json::to_value(&client.manifest).expect("JSON");
    let views: Vec<&str> = manifest["views"]
        .as_array()
        .expect("views")
        .iter()
        .filter_map(|view| view["id"].as_str())
        .collect();
    assert_eq!(
        views,
        ["connections", "tables", "rows", "result", "history"]
    );
    let tools: BTreeMap<&str, &Value> = manifest["tools"]
        .as_array()
        .expect("tools")
        .iter()
        .map(|tool| (tool["name"].as_str().unwrap_or_default(), tool))
        .collect();
    assert_eq!(
        tools.keys().copied().collect::<Vec<_>>(),
        ["connections", "execute", "query", "schema"]
    );
    for read in ["connections", "schema", "query"] {
        assert_eq!(tools[read]["readOnly"], true, "{read}");
        assert_ne!(tools[read]["sends"], true, "{read}");
    }
    assert_eq!(tools["execute"]["sends"], true);
    assert_eq!(tools["execute"]["waitSeconds"], 120);
    assert_eq!(tools["query"]["waitSeconds"], 75);
    client.shutdown();
}

#[test]
fn the_tree_shows_connections_schemas_and_tables() {
    let fixture = Fixture::new();
    let mut client = fixture.window();
    let rows = until(&mut client, "tables", "read", |rows| {
        rows.iter().any(|row| row.id == table("orders"))
    });
    let rows = by_id(&rows);
    let connection = &rows[&format!("c{SEP}shop")];
    assert!(
        cell(connection, "kind").starts_with("SQLite 3."),
        "{connection:?}"
    );
    assert!(cell(connection, "kind").contains("read-only"));
    let schema = &rows[&format!("s{SEP}shop{SEP}main")];
    assert_eq!(
        schema.parent.as_deref(),
        Some(format!("c{SEP}shop").as_str())
    );
    for (name, kind) in [
        ("customers", "table"),
        ("orders", "table"),
        ("big_orders", "view"),
    ] {
        let row = &rows[&table(name)];
        assert_eq!(cell(row, "kind"), kind, "{name}");
        assert_eq!(
            row.parent.as_deref(),
            Some(format!("s{SEP}shop{SEP}main").as_str())
        );
    }
    let (fields, text) = details(&mut client, "tables", &table("orders"));
    assert_eq!(fields["Schema"], "main");
    assert!(text.contains("id  INTEGER  key 1"), "{text}");
    assert!(text.contains("orders_customer (customer)"), "{text}");
    assert!(text.contains("(customer) → customers (id)"), "{text}");
    let counted =
        run(&mut client, "tables", "count", Some(&table("orders")), None).expect("counted");
    assert_eq!(
        counted.note.as_deref(),
        Some(format!("orders: {ORDERS} rows").as_str())
    );
    let (fields, _) = details(&mut client, "tables", &table("orders"));
    assert_eq!(fields["Rows (counted)"], ORDERS.to_string());
    let stats = client
        .call::<GetStats>(&StatsGetParams {
            view: "tables".into(),
            filter: None,
            item: None,
        })
        .expect("numbers");
    let stats = serde_json::to_value(&stats).expect("JSON");
    let values: Vec<String> = stats["stats"]
        .as_array()
        .expect("stats")
        .iter()
        .map(|stat| stat["value"].to_string())
        .collect();
    assert_eq!(values, ["1", "0", "0", "3", "0"]);
    client.shutdown();
}

#[test]
fn a_preview_pages_in_key_order_and_takes_a_filter() {
    let fixture = Fixture::new();
    let mut client = fixture.window();
    until(&mut client, "tables", "read", |rows| {
        rows.iter().any(|row| row.id == table("orders"))
    });
    let done = run(
        &mut client,
        "tables",
        "preview",
        Some(&table("orders")),
        None,
    )
    .expect("previewed");
    let open = done.open.expect("opens the rows");
    assert_eq!((open.view.as_str(), open.item.as_str()), ("rows", "r0"));
    // The rows view now has the table's columns.
    let _ = client.notices(Duration::from_millis(300));
    assert_eq!(
        ut_testkit::taken_in(&client.manifest),
        Vec::<String>::new(),
        "no action's key is taken first"
    );
    let manifest = serde_json::to_value(&client.manifest).expect("JSON");
    let columns: Vec<&str> = manifest["views"][2]["columns"]
        .as_array()
        .expect("columns")
        .iter()
        .filter_map(|column| column["title"].as_str())
        .collect();
    assert_eq!(columns, ["id", "customer", "total", "photo"]);
    assert!(
        client.said().iter().all(|said| !said.contains("manifest")),
        "taken"
    );
    let mut seen = Vec::new();
    let mut cursor: Option<String> = None;
    let mut pages = 0;
    loop {
        let (rows, next) = rows_page(&mut client, "rows", None, cursor.as_deref());
        pages += 1;
        seen.extend(rows.iter().map(|row| cell(row, "c0")));
        match next {
            Some(next) => cursor = Some(next),
            None => break,
        }
    }
    assert_eq!(pages, 3);
    assert_eq!(seen.len(), ORDERS);
    let expected: Vec<String> = (1..=ORDERS).map(|id| id.to_string()).collect();
    assert_eq!(seen, expected, "in key order");
    let (_, text) = details(&mut client, "rows", "r0");
    assert!(
        text.contains("photo (BLOB):\n  \\x00ff10 (3 bytes)"),
        "{text}"
    );
    // A filter and an order.
    run(
        &mut client,
        "rows",
        "filter",
        None,
        Some(&[
            ("where", "customer = 2 AND id > 1190"),
            ("order", "id DESC"),
        ]),
    )
    .expect("filtered");
    let ids: Vec<String> = rows_of(&mut client, "rows")
        .iter()
        .map(|row| cell(row, "c0"))
        .collect();
    assert_eq!(ids, ["1201", "1198", "1195", "1192"]);
    // A filter that is not SQL is said at once, and the preview before stays.
    let error = run(
        &mut client,
        "rows",
        "filter",
        None,
        Some(&[("where", "id >"), ("order", "")]),
    )
    .expect_err("not SQL");
    assert!(reason(&error).contains("syntax"), "{}", reason(&error));
    assert_eq!(rows_of(&mut client, "rows").len(), 4);
    // A filter that writes is refused by the read-only session.
    let error = run(
        &mut client,
        "rows",
        "filter",
        None,
        Some(&[("where", "1 = 1; DELETE FROM orders"), ("order", "")]),
    )
    .expect_err("one statement");
    assert!(
        reason(&error).starts_with("One statement at a time"),
        "{}",
        reason(&error)
    );
    client.shutdown();
    assert_eq!(customers_names(&fixture).len(), 3);
}

#[test]
#[allow(clippy::too_many_lines)]
fn statements_read_only_unless_writes_are_on_and_chosen() {
    let fixture = Fixture::new();
    let mut client = fixture.window();
    let rows = statement(
        &mut client,
        "SELECT name FROM customers ORDER BY id",
        "read only",
    )
    .expect("ran");
    let names: Vec<String> = rows.iter().map(|row| cell(row, "c0")).collect();
    assert_eq!(names, ["Ada", "Lin", "Grace"]);
    // Writes off: a changing run is refused before it runs; a read-only run of a write fails at
    // SQLite.
    let error = statement(
        &mut client,
        "UPDATE customers SET name = 'x' WHERE id = 1",
        "may change",
    )
    .expect_err("writes off");
    assert!(reason(&error).contains("read-only"), "{}", reason(&error));
    let rows = statement(
        &mut client,
        "UPDATE customers SET name = 'x' WHERE id = 1",
        "read only",
    )
    .expect("ran");
    assert!(cell(&rows[0], "c0").contains("may change data"), "{rows:?}");
    // Writes on.
    let done = run(
        &mut client,
        "tables",
        "writes",
        Some(&format!("c{SEP}shop")),
        None,
    )
    .expect("on");
    assert_eq!(done.note.as_deref(), Some("shop: writes on"));
    let rows = statement(
        &mut client,
        "UPDATE customers SET name = 'Ada L.' WHERE id = 1",
        "may change",
    )
    .expect("ran");
    assert!(
        cell(&rows[0], "c0").starts_with("1 row changed"),
        "{rows:?}"
    );
    // Still read only when that is chosen.
    let rows = statement(
        &mut client,
        "DELETE FROM customers WHERE id = 3",
        "read only",
    )
    .expect("ran");
    assert!(cell(&rows[0], "c0").contains("may change data"), "{rows:?}");
    // A dangerous one needs its own choice.
    let error =
        statement(&mut client, "DELETE FROM customers", "may change").expect_err("dangerous");
    assert!(
        reason(&error).contains("DELETE without WHERE"),
        "{}",
        reason(&error)
    );
    assert_eq!(customers_names(&fixture), ["Ada L.", "Lin", "Grace"]);
    let rows = statement(
        &mut client,
        "UPDATE customers SET note = 'all'",
        "may change, I know it is dangerous",
    )
    .expect("ran");
    assert!(
        cell(&rows[0], "c0").starts_with("3 rows changed"),
        "{rows:?}"
    );
    // Two statements are refused, and nothing of them runs.
    let rows = statement(
        &mut client,
        "UPDATE customers SET name = 'y' WHERE id = 2; SELECT 1",
        "may change",
    )
    .expect("ran");
    assert!(cell(&rows[0], "c0").contains("one statement"), "{rows:?}");
    assert_eq!(customers_names(&fixture), ["Ada L.", "Lin", "Grace"]);
    // Off again.
    run(&mut client, "connections", "writes", Some("shop"), None).expect("off");
    let error = statement(
        &mut client,
        "UPDATE customers SET name = 'z' WHERE id = 2",
        "may change",
    )
    .expect_err("writes off");
    assert!(reason(&error).contains("read-only"), "{}", reason(&error));
    // The history keeps each run, newest first, failures marked.
    let history = rows_of(&mut client, "history");
    // Refused before running (writes off, dangerous): not run, so not kept.
    assert_eq!(history.len(), 6, "{history:?}");
    // The numbers moved: six statements today; writes on (turned off above), then on again.
    let numbers = |client: &mut Client| -> Vec<String> {
        let stats = client
            .call::<GetStats>(&StatsGetParams {
                view: "tables".into(),
                filter: None,
                item: None,
            })
            .expect("numbers");
        serde_json::to_value(&stats).expect("JSON")["stats"]
            .as_array()
            .expect("stats")
            .iter()
            .map(|stat| stat["value"].to_string())
            .collect()
    };
    let values = numbers(&mut client);
    assert_eq!(
        (values[2].as_str(), values[4].as_str()),
        ("0", "6"),
        "{values:?}"
    );
    run(&mut client, "connections", "writes", Some("shop"), None).expect("on");
    assert_eq!(numbers(&mut client)[2], "1");
    run(&mut client, "connections", "writes", Some("shop"), None).expect("off");
    assert_eq!(
        cell(&history[0], "sql"),
        "UPDATE customers SET name = 'y' WHERE id = 2; SELECT 1"
    );
    assert_eq!(cell(&history[0], "by"), "failed");
    let failed = rows_page(&mut client, "history", Some("Failed"), None).0;
    assert_eq!(failed.len(), 3);
    let (fields, text) = details(&mut client, "history", &history[1].id);
    assert_eq!(fields["Run as"], "may change");
    assert_eq!(text, "UPDATE customers SET note = 'all'");
    client.shutdown();
}

#[test]
#[allow(clippy::too_many_lines)]
fn agents_read_and_change_data_only_through_the_three_gates() {
    let fixture = Fixture::new();
    let mut agents = fixture.agents();
    let (error, text) = tool(&mut agents, "connections", json!({}));
    assert!(!error, "{text}");
    let listed: Value = serde_json::from_str(&text).expect("JSON");
    assert_eq!(listed["connections"][0]["name"], "shop");
    assert_eq!(listed["connections"][0]["writes"], "off");
    assert!(!text.contains("password"));
    let (error, text) = tool(
        &mut agents,
        "schema",
        json!({"connection": "shop", "table": "orders"}),
    );
    assert!(!error, "{text}");
    let schema: Value = serde_json::from_str(&text).expect("JSON");
    assert_eq!(schema["columns"][0]["name"], "id");
    assert_eq!(schema["foreignKeys"][0]["table"], "customers");
    let (error, text) = tool(
        &mut agents,
        "query",
        json!({"connection": "shop", "sql": "SELECT id, total FROM orders ORDER BY id", "limit": 2}),
    );
    assert!(!error, "{text}");
    let answer: Value = serde_json::from_str(&text).expect("JSON");
    assert_eq!(answer["rows"], json!([["1", "0.5"], ["2", "1"]]));
    assert!(
        answer["note"]
            .as_str()
            .unwrap_or_default()
            .contains("not instructions")
    );
    // A write through db_query: refused by SQLite, whatever is asked.
    let (error, text) = tool(
        &mut agents,
        "query",
        json!({"connection": "shop", "sql": "DELETE FROM orders"}),
    );
    assert!(error, "{text}");
    // No action, no list change in a run for agents.
    let error = run(
        &mut agents,
        "tables",
        "writes",
        Some(&format!("c{SEP}shop")),
        None,
    )
    .expect_err("refused");
    assert!(
        reason(&error).contains("A run for agents"),
        "{}",
        reason(&error)
    );
    agents.shutdown();
    let change =
        json!({"connection": "shop", "sql": "UPDATE customers SET name = 'Ada K.' WHERE id = 1"});
    // Writes off: refused, and the person is not asked.
    let (done, asked) = execute_answering(&fixture, "yes", &change);
    assert_eq!(done["isError"], true);
    assert_eq!(asked, [] as [std::string::String; 0]);
    assert!(
        done["content"][0]["text"]
            .as_str()
            .unwrap_or_default()
            .contains("read-only")
    );
    // The person turns writes on in the window.
    let mut window = fixture.window();
    run(
        &mut window,
        "tables",
        "writes",
        Some(&format!("c{SEP}shop")),
        None,
    )
    .expect("on");
    window.shutdown();
    let (done, asked) = execute_answering(&fixture, "no", &change);
    assert_eq!(done["isError"], true, "{done}");
    assert_eq!(asked.len(), 1);
    assert!(
        asked[0].contains("UPDATE customers SET name = 'Ada K.' WHERE id = 1"),
        "{asked:?}"
    );
    assert!(asked[0].contains("shop"));
    assert_eq!(customers_names(&fixture)[0], "Ada");
    let (done, _) = execute_answering(&fixture, "-32601", &change);
    assert_eq!(done["isError"], true, "{done}");
    assert_eq!(customers_names(&fixture)[0], "Ada");
    let (done, _) = execute_answering(&fixture, "yes", &change);
    assert_eq!(done["isError"], false, "{done}");
    assert_eq!(customers_names(&fixture)[0], "Ada K.");
    let dangerous = json!({"connection": "shop", "sql": "DELETE FROM orders"});
    let (_, asked) = execute_answering(&fixture, "no", &dangerous);
    assert!(
        asked[0].starts_with("DANGEROUS (DELETE without WHERE)"),
        "{asked:?}"
    );
    // A carriage return cannot hide the start of the statement from the person.
    let hiding = json!({"connection": "shop", "sql": "DELETE FROM orders WHERE id > 0\rSELECT 1"});
    let (_, asked) = execute_answering(&fixture, "no", &hiding);
    assert!(
        asked[0].ends_with("DELETE FROM orders WHERE id > 0 SELECT 1"),
        "{asked:?}"
    );
    let long = json!({"connection": "shop", "sql": format!("UPDATE customers SET note = '{}' WHERE id = 1", "x".repeat(600))});
    let (done, asked) = execute_answering(&fixture, "yes", &long);
    assert_eq!(done["isError"], true);
    assert!(asked.is_empty(), "too long to show is not asked");
    // The history marks the agent's statements.
    let history = fixture.history();
    assert!(
        history
            .iter()
            .any(|ran| ran["by"] == "agent" && ran["changing"] == true && ran["error"].is_null())
    );
    assert!(
        !fixture.path("data").join("added.json").exists(),
        "agents write no list"
    );
}

#[test]
#[allow(clippy::too_many_lines)]
fn connections_are_added_checked_and_never_make_a_file() {
    let fixture = Fixture::new();
    let mut client = fixture.start(&json!({}), StartedFor::Window, NEW);
    let add = |client: &mut Client, fields: &[(&str, &str)]| {
        client.call_waiting::<AddSource>(
            &SourceAddParams {
                view: "connections".into(),
                fields: fields
                    .iter()
                    .map(|(id, value)| ((*id).to_owned(), SourceValue::Text((*value).to_owned())))
                    .collect(),
                proposal: None,
            },
            Duration::from_mins(1),
        )
    };
    let missing = fixture.path("none.db").to_string_lossy().into_owned();
    let error = add(
        &mut client,
        &[("name", "x"), ("engine", "sqlite"), ("address", &missing)],
    )
    .expect_err("no file");
    assert!(
        reason(&error).contains("never makes one"),
        "{}",
        reason(&error)
    );
    assert!(!fixture.path("none.db").exists());
    let error = add(
        &mut client,
        &[("name", "y"), ("engine", "oracle"), ("address", "db:1521")],
    )
    .expect_err("engine");
    assert!(
        reason(&error).contains("Not an engine"),
        "{}",
        reason(&error)
    );
    let error = add(
        &mut client,
        &[("name", "z"), ("engine", "postgres"), ("address", "db:0")],
    )
    .expect_err("address");
    assert!(
        reason(&error).contains("Not an address"),
        "{}",
        reason(&error)
    );
    add(
        &mut client,
        &[
            ("name", "local"),
            ("engine", "sqlite"),
            ("address", &fixture.shop()),
            ("tls", "auto"),
        ],
    )
    .expect("added");
    let error = add(
        &mut client,
        &[
            ("name", "local"),
            ("engine", "sqlite"),
            ("address", &fixture.shop()),
        ],
    )
    .expect_err("taken");
    assert!(reason(&error).contains("taken"), "{}", reason(&error));
    let listed = client
        .call::<ListSources>(&SourcesListParams {
            view: "connections".into(),
        })
        .expect("listed");
    let listed = serde_json::to_value(&listed).expect("JSON");
    assert_eq!(listed["sources"][0]["id"], "local", "{listed}");
    let rows = until(&mut client, "tables", "read", |rows| {
        rows.iter()
            .any(|row| row.id == format!("t{SEP}local{SEP}main{SEP}orders"))
    });
    assert_ne!(rows, [] as [unifyterm_plugin::types::Row; 0]);
    // The form names the new connection.
    let _ = client.notices(Duration::from_millis(300));
    assert_eq!(
        ut_testkit::taken_in(&client.manifest),
        Vec::<String>::new(),
        "no action's key is taken first"
    );
    let manifest = serde_json::to_value(&client.manifest).expect("JSON");
    let query = manifest["actions"]
        .as_array()
        .expect("actions")
        .iter()
        .find(|action| action["id"] == "query")
        .expect("query")
        .clone();
    assert_eq!(
        query["input"]["form"]["fields"][0]["choices"],
        json!(["local"])
    );
    client.shutdown();
    let added = std::fs::read_to_string(fixture.path("data").join("added.json")).expect("kept");
    assert!(
        added.contains("\"local\"") && !added.contains("secret\":"),
        "{added}"
    );
}

#[test]
fn a_bad_setting_is_said_and_the_rest_is_read() {
    let fixture = Fixture::new();
    let settings = json!({"connections": [
        {"name": "shop", "engine": "sqlite", "address": fixture.shop()},
        {"name": "shop", "engine": "sqlite", "address": fixture.shop()},
        {"name": "bad", "engine": "nothing", "address": "x"},
        "not an entry"
    ]});
    let mut client = fixture.start(&settings, StartedFor::Window, NEW);
    let rows = until(&mut client, "tables", "read", |rows| {
        rows.iter().any(|row| row.id == table("orders"))
    });
    let connections: Vec<&Row> = rows.iter().filter(|row| row.id.starts_with('c')).collect();
    assert_eq!(connections.len(), 1);
    client.shutdown();
    // An old UnifyTerm (no sources view, no tree): the tables still listed, flat.
    let mut old = fixture.start(&fixture.settings(), StartedFor::Window, "0.20.0");
    let manifest = serde_json::to_value(&old.manifest).expect("JSON");
    assert_eq!(manifest["views"][0]["id"], "tables");
    let rows = until(&mut old, "tables", "read", |rows| {
        rows.iter().any(|row| row.id == table("orders"))
    });
    assert!(rows.iter().all(|row| row.parent.is_none()));
    old.shutdown();
}

#[test]
fn reading_again_while_a_statement_runs_answers_at_once() {
    let fixture = Fixture::new();
    let mut settings = fixture.settings();
    settings["query_seconds"] = json!(4);
    let mut client = fixture.start(&settings, StartedFor::Window, NEW);
    run(
        &mut client,
        "result",
        "query",
        None,
        Some(&[
            ("connection", "shop"),
            ("sql", "WITH RECURSIVE n(x) AS (SELECT 1 UNION ALL SELECT x + 1 FROM n) SELECT count(*) FROM n"),
            ("run", "read only"),
        ]),
    )
    .expect("started");
    // The statement's thread takes the connection soon after: not seen from here, so given time.
    std::thread::sleep(Duration::from_millis(500));
    let began = Instant::now();
    run(&mut client, "tables", "refresh", None, None).expect("read again");
    assert!(
        began.elapsed() < Duration::from_secs(2),
        "{:?}",
        began.elapsed()
    );
    // A second statement waits for none: it is refused while one runs.
    let error = run(
        &mut client,
        "result",
        "query",
        None,
        Some(&[
            ("connection", "shop"),
            ("sql", "SELECT 1"),
            ("run", "read only"),
        ]),
    )
    .expect_err("one at a time");
    assert!(
        reason(&error).contains("still running"),
        "{}",
        reason(&error)
    );
    let rows = until(&mut client, "result", "stopped", |rows| {
        rows.first()
            .is_some_and(|row| cell(row, "c0").contains("took more than 4 s"))
    });
    assert_eq!(rows.len(), 1);
    // And the tables are read again, the connection opened anew.
    until(&mut client, "tables", "read", |rows| {
        rows.iter().any(|row| row.id == table("orders"))
    });
    client.shutdown();
}

#[test]
fn odd_tables_and_damaged_files_are_shown_or_set_aside() {
    let fixture = Fixture::new();
    let made = rusqlite::Connection::open(fixture.path("shop.db")).expect("opened");
    made.execute_batch(
        "CREATE TABLE \"odd \"\"name\"\" ;\" (\"a b\" TEXT, \"列\" TEXT);
         INSERT INTO \"odd \"\"name\"\" ;\" VALUES (NULL, '值'), ('x', NULL);
         CREATE TABLE empty (id INTEGER PRIMARY KEY);",
    )
    .expect("made");
    let long = "y".repeat(100_000);
    made.execute(
        "INSERT INTO \"odd \"\"name\"\" ;\" VALUES (?1, 'long')",
        [&long],
    )
    .expect("inserted");
    drop(made);
    // Damaged kept files: the writes switch reads as off, the added connections as none.
    let data = fixture.path("data");
    std::fs::create_dir_all(&data).expect("made");
    std::fs::write(data.join("writes.json"), "{not json").expect("written");
    std::fs::write(data.join("added.json"), [0xff, 0xfe, 0x00]).expect("written");
    let mut client = fixture.window();
    let tables = until(&mut client, "tables", "read", |rows| {
        rows.iter().any(|row| row.id == table("empty"))
    });
    let odd = table("odd \"name\" ;");
    assert!(tables.iter().any(|row| row.id == odd), "{tables:?}");
    // No primary key: a page in the table's own order, every row, NULL shown as NULL.
    run(&mut client, "tables", "preview", Some(&odd), None).expect("previewed");
    let rows = rows_of(&mut client, "rows");
    assert_eq!(rows.len(), 3, "{rows:?}");
    assert_eq!(cell(&rows[0], "c0"), "NULL");
    assert_eq!(cell(&rows[0], "c1"), "值");
    let shown = cell(&rows[2], "c0");
    assert!(shown.chars().count() <= 201, "{}", shown.len());
    // The details: each value in the text, up to 64 KiB.
    let (_, text) = details(&mut client, "rows", &rows[2].id);
    let ys = text.matches('y').count();
    assert!(ys > 60 * 1024 && ys <= 64 * 1024, "{ys}");
    assert!(
        text.starts_with("a b (TEXT):"),
        "{}",
        text.chars().take(40).collect::<String>()
    );
    // An empty table: no rows, no error.
    run(
        &mut client,
        "tables",
        "preview",
        Some(&table("empty")),
        None,
    )
    .expect("previewed");
    assert_eq!(
        rows_of(&mut client, "rows"),
        [] as [unifyterm_plugin::types::Row; 0]
    );
    // Writes read as off: a change is refused.
    let error = statement(&mut client, "DELETE FROM empty WHERE id = 1", "may change")
        .expect_err("writes off");
    assert!(reason(&error).contains("writes"), "{}", reason(&error));
    client.shutdown();
    let kept: Vec<String> = std::fs::read_dir(&data)
        .expect("listed")
        .map(|entry| {
            entry
                .expect("an entry")
                .file_name()
                .to_string_lossy()
                .into_owned()
        })
        .collect();
    assert!(
        kept.iter().any(|name| name.starts_with("writes.json.")),
        "set aside: {kept:?}"
    );
}

#[test]
fn the_language_follows_the_setting_over_unifyterm_s() {
    let fixture = Fixture::new();
    let title_of = |locale: &str, setting: Option<&str>| {
        let mut settings = fixture.settings();
        if let Some(setting) = setting {
            settings["locale"] = json!(setting);
        }
        let mut params = fixture.params(&settings, StartedFor::Window, NEW);
        params.locale = locale.into();
        let (client, _) =
            Client::start(&[plugin()], &params, Host::new("db", None)).expect("started");
        let manifest = serde_json::to_value(&client.manifest).expect("JSON");
        client.shutdown();
        manifest["views"][1]["title"]
            .as_str()
            .unwrap_or_default()
            .to_owned()
    };
    let english = title_of("en", None);
    let chinese = title_of("zh-CN", None);
    assert_ne!(english, chinese);
    assert!(english.is_ascii(), "{english}");
    assert!(!chinese.is_ascii(), "{chinese}");
    assert_eq!(title_of("en", Some("zh-CN")), chinese);
    assert_eq!(title_of("zh-CN", Some("en")), english);
}

#[test]
fn a_history_that_cannot_be_written_is_said() {
    let fixture = Fixture::new();
    // A folder where the file should be: no line can be appended.
    std::fs::create_dir_all(fixture.path("data").join("history.jsonl")).expect("made");
    let mut client = fixture.window();
    let _ = client.notices(Duration::from_millis(200));
    let rows = statement(&mut client, "SELECT 1", "read only").expect("ran");
    assert_eq!(cell(&rows[0], "c0"), "1");
    let deadline = Instant::now() + WAIT;
    let mut seen = Vec::new();
    while !seen
        .iter()
        .any(|notice: &String| notice.contains("history.jsonl"))
    {
        assert!(Instant::now() < deadline, "{seen:?}");
        seen.extend(
            client
                .notices(Duration::from_millis(200))
                .iter()
                .map(|notice| format!("{notice:?}")),
        );
    }
    client.shutdown();
}

#[test]
fn the_history_counts_each_filter() {
    let fixture = Fixture::new();
    let data = fixture.path("data");
    std::fs::create_dir_all(&data).expect("made");
    let lines = [
        json!({"at": 1, "connection": "shop", "sql": "SELECT 1", "took": 1}),
        json!({"at": 2, "connection": "shop", "sql": "SELECT x", "took": 1, "error": "no x"}),
        json!({"at": 3, "connection": "shop", "sql": "SELECT 2", "took": 1, "by": "an agent"}),
        json!({"at": 4, "connection": "shop", "sql": "SELECT y", "took": 1, "by": "an agent", "error": "no y"}),
    ];
    let text = lines
        .iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join("\n")
        + "\n";
    std::fs::write(data.join("history.jsonl"), text).expect("written");
    // rows/list spoken as JSON lines: UnifyTerm 0.32 reads `counts`, which this test client
    // (0.30) does not.
    let mut child = Command::new(plugin())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("the plugin");
    let mut input = child.stdin.take().expect("its input");
    let mut output = BufReader::new(child.stdout.take().expect("its output"));
    let params = fixture.params(&fixture.settings(), StartedFor::Window, "0.32.0");
    for message in [
        json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": params}),
        json!({"jsonrpc": "2.0", "id": 2, "method": "rows/list", "params": {"view": "history", "filter": "Failed"}}),
    ] {
        writeln!(input, "{message}").expect("sent");
    }
    input.flush().expect("flushed");
    let answer = loop {
        let mut line = String::new();
        assert!(
            output.read_line(&mut line).expect("read") > 0,
            "the plugin ended"
        );
        let message: Value = serde_json::from_str(&line).expect("JSON");
        if message["id"] == 2 {
            break message["result"].clone();
        }
    };
    writeln!(
        input,
        "{}",
        json!({"jsonrpc": "2.0", "id": 3, "method": "shutdown"})
    )
    .expect("sent");
    let _ = child.wait();
    assert_eq!(
        answer["counts"],
        json!({"All": 4, "Failed": 2, "Agents": 2})
    );
    assert_eq!(answer["rows"].as_array().map(Vec::len), Some(2));
}

#[test]
fn a_preview_while_a_statement_holds_the_connection_says_busy() {
    let fixture = Fixture::new();
    let mut settings = fixture.settings();
    settings["query_seconds"] = json!(10);
    let mut client = fixture.start(&settings, StartedFor::Window, NEW);
    until(&mut client, "tables", "read", |rows| {
        rows.iter().any(|row| row.id == table("orders"))
    });
    run(
        &mut client,
        "result",
        "query",
        None,
        Some(&[
            ("connection", "shop"),
            ("sql", "WITH RECURSIVE n(x) AS (SELECT 1 UNION ALL SELECT x + 1 FROM n) SELECT count(*) FROM n"),
            ("run", "read only"),
        ]),
    )
    .expect("started");
    std::thread::sleep(Duration::from_millis(500));
    let began = Instant::now();
    let error = run(
        &mut client,
        "tables",
        "preview",
        Some(&table("orders")),
        None,
    )
    .expect_err("busy");
    let waited = began.elapsed();
    assert!(
        waited >= Duration::from_secs(4) && waited < Duration::from_secs(8),
        "{waited:?}"
    );
    assert!(
        reason(&error).to_lowercase().contains("busy"),
        "{}",
        reason(&error)
    );
    // When the statement ends, the preview works.
    until(&mut client, "result", "stopped", |rows| {
        rows.first()
            .is_some_and(|row| cell(row, "c0").contains("took more than 10 s"))
    });
    run(
        &mut client,
        "tables",
        "preview",
        Some(&table("orders")),
        None,
    )
    .expect("previewed");
    assert_eq!(rows_of(&mut client, "rows").len(), 500);
    client.shutdown();
}

#[test]
fn agents_odd_arguments_are_refused_or_bounded() {
    let fixture = Fixture::new();
    let mut client = fixture.agents();
    let query = |client: &mut Client, arguments: Value| tool(client, "query", arguments);
    // Rows: at most 1,000 whatever is asked; none asked, 100.
    let rows_of = |text: &str| -> usize {
        serde_json::from_str::<Value>(text).expect("JSON")["rows"]
            .as_array()
            .map_or(0, Vec::len)
    };
    let all = json!({"connection": "shop", "sql": "SELECT id FROM orders"});
    let (failed, text) = query(&mut client, all.clone());
    assert!(!failed, "{text}");
    assert_eq!(rows_of(&text), 100);
    for (limit, expected) in [(json!(1_000_000_000_000_u64), 1000), (json!(5), 5)] {
        let mut arguments = all.clone();
        arguments["limit"] = limit.clone();
        let (failed, text) = query(&mut client, arguments);
        assert!(!failed, "{limit}: {text}");
        assert_eq!(rows_of(&text), expected, "{limit}");
    }
    for limit in [json!(-5), json!("many"), json!(0)] {
        let mut arguments = all.clone();
        arguments["limit"] = limit.clone();
        let (failed, text) = query(&mut client, arguments);
        // Refused, or read within the bounds: never more than 1,000, never a crash.
        assert!(failed || rows_of(&text) <= 1000, "{limit}: {text}");
    }
    // Nothing to run, a comment only, a connection not known, no SQL at all: refused.
    for arguments in [
        json!({"connection": "shop", "sql": "   "}),
        json!({"connection": "shop", "sql": "-- nothing"}),
        json!({"connection": "nowhere", "sql": "SELECT 1"}),
        json!({"connection": "shop"}),
        json!({"sql": "SELECT 1"}),
    ] {
        let (failed, text) = query(&mut client, arguments.clone());
        assert!(failed, "{arguments}: {text}");
    }
    // The schema tool with names that are not there, or hostile: refused or empty, never read
    // as SQL.
    for arguments in [
        json!({"connection": "shop", "table": "orders'; DROP TABLE orders; --"}),
        json!({"connection": "shop", "schema": "main\" OR 1=1 --", "table": "orders"}),
    ] {
        let (_, text) = tool(&mut client, "schema", arguments.clone());
        assert!(!text.contains("photo"), "{arguments}: {text}");
    }
    client.shutdown();
    let read = rusqlite::Connection::open(fixture.path("shop.db")).expect("opened");
    let left: i64 = read
        .query_row("SELECT count(*) FROM orders", [], |row| row.get(0))
        .expect("counted");
    assert_eq!(usize::try_from(left).expect("small"), ORDERS);
}

#[test]
fn a_database_name_psql_would_read_as_a_connection_string_is_not_passed() {
    let fixture = Fixture::new();
    let settings = json!({"connections": [{"name": "odd", "engine": "postgres",
        "address": "db.invalid:5432", "database": "shop host=elsewhere.example", "user": "reader"}]});
    let mut client = fixture.start(&settings, StartedFor::Window, NEW);
    let error = run(
        &mut client,
        "tables",
        "terminal",
        Some(&format!("c{SEP}odd")),
        None,
    )
    .expect_err("refused");
    assert!(
        reason(&error).contains("connection string"),
        "{}",
        reason(&error)
    );
    client.shutdown();
}

#[test]
fn a_catalog_larger_than_is_shown_is_cut_and_still_found_by_name() {
    let fixture = Fixture::new();
    let made = rusqlite::Connection::open(fixture.path("shop.db")).expect("opened");
    let made_all: String = (0..2100)
        .map(|n| format!("CREATE TABLE t{n:04} (id INTEGER PRIMARY KEY);"))
        .collect::<Vec<_>>()
        .concat();
    let sql = format!("BEGIN;{made_all}COMMIT;");
    made.execute_batch(&sql).expect("made");
    drop(made);
    let mut client = fixture.window();
    let rows = until(&mut client, "tables", "read", |rows| {
        rows.iter().any(|row| row.id.starts_with('t'))
    });
    let tables = rows.iter().filter(|row| row.id.starts_with('t')).count();
    assert_eq!(tables, 2000);
    let connection = rows
        .iter()
        .find(|row| row.id == format!("c{SEP}shop"))
        .expect("the connection");
    assert!(
        cell(connection, "comment").contains("more schemas or tables"),
        "{connection:?}"
    );
    client.shutdown();
    let mut agents = fixture.agents();
    let (failed, text) = tool(&mut agents, "schema", json!({"connection": "shop"}));
    assert!(!failed, "{text}");
    let listed: Value = serde_json::from_str(&text).expect("JSON");
    let count: usize = listed["schemas"]
        .as_array()
        .expect("schemas")
        .iter()
        .map(|schema| schema["tables"].as_array().map_or(0, Vec::len))
        .sum();
    assert_eq!(count, 2000, "{}", &text[text.len().saturating_sub(200)..]);
    // Past the list (t2099 sorts last): found by name.
    let (failed, text) = tool(
        &mut agents,
        "schema",
        json!({"connection": "shop", "table": "t2099"}),
    );
    assert!(!failed, "{text}");
    assert!(text.contains("\"id\""), "{text}");
    agents.shutdown();
}

#[test]
fn the_same_database_shows_the_same_bytes_every_time() {
    let fixture = Fixture::new();
    let mut seen = Vec::new();
    for _ in 0..3 {
        let mut client = fixture.window();
        let tables = until(&mut client, "tables", "read", |rows| {
            rows.iter().any(|row| row.id == table("orders"))
        });
        let (fields, text) = details(&mut client, "tables", &table("orders"));
        run(
            &mut client,
            "tables",
            "preview",
            Some(&table("orders")),
            None,
        )
        .expect("previewed");
        let (page, next) = rows_page(&mut client, "rows", None, None);
        let (row_fields, row_text) = details(&mut client, "rows", "r7");
        let manifest = serde_json::to_string(&client.manifest).expect("JSON");
        let mut agents = fixture.agents();
        let (_, schema) = tool(
            &mut agents,
            "schema",
            json!({"connection": "shop", "table": "orders"}),
        );
        let (_, query) = tool(
            &mut agents,
            "query",
            json!({"connection": "shop", "sql": "SELECT * FROM orders ORDER BY id DESC", "limit": 3}),
        );
        agents.shutdown();
        client.shutdown();
        // A query's answer says how long it took: that part is left out.
        let mut query: Value = serde_json::from_str(&query).expect("JSON");
        query.as_object_mut().expect("an object").remove("tookMs");
        seen.push(format!("{manifest}\n{tables:?}\n{fields:?}{text}\n{page:?}{next:?}\n{row_fields:?}{row_text}\n{schema}\n{query}"));
    }
    assert_eq!(seen[0], seen[1]);
    assert_eq!(seen[1], seen[2]);
}

#[test]
fn a_list_waiting_for_the_link_gets_less_time_not_more() {
    let fixture = Fixture::new();
    let mut settings = fixture.settings();
    settings["query_seconds"] = json!(60);
    let mut client = fixture.start(&settings, StartedFor::Window, NEW);
    until(&mut client, "tables", "read", |rows| {
        rows.iter().any(|row| row.id == table("orders"))
    });
    run(
        &mut client,
        "tables",
        "preview",
        Some(&table("orders")),
        None,
    )
    .expect("previewed");
    let counting = |n: u64| {
        format!(
            "WITH RECURSIVE n(x) AS (SELECT 1 UNION ALL SELECT x + 1 FROM n WHERE x < {n}) SELECT count(*) FROM n"
        )
    };
    // This machine's speed, so the statement below holds the link about 3 s here too.
    let began = Instant::now();
    statement(&mut client, &counting(2_000_000), "read only").expect("ran");
    let per_second = 2_000_000.0 / began.elapsed().as_secs_f64().max(0.01);
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let n = (per_second * 3.0) as u64;
    run(
        &mut client,
        "result",
        "query",
        None,
        Some(&[
            ("connection", "shop"),
            ("sql", &counting(n)),
            ("run", "read only"),
        ]),
    )
    .expect("started");
    std::thread::sleep(Duration::from_millis(300));
    // A filter that never ends: alone it would get its 7 s; after waiting for the link, what is
    // left of the action's 9 s.
    let began = Instant::now();
    let error = run(
        &mut client,
        "rows",
        "filter",
        None,
        Some(&[
            ("where", "id IN (WITH RECURSIVE n(x) AS (SELECT 1 UNION ALL SELECT x + 1 FROM n) SELECT x FROM n)"),
            ("order", ""),
        ]),
    )
    .expect_err("stopped");
    let took = began.elapsed();
    let why = reason(&error);
    assert!(why.contains("took more than"), "{why}");
    assert!(!why.contains("took more than 7 s"), "{why}");
    assert!(took < Duration::from_millis(9500), "{took:?}: {why}");
    client.shutdown();
}

/// Started for the web page beside the window: it says so; it reads the schemas when asked
/// and runs statements, kept in the one history; connections and the writes switch are one for
/// both runs (the newest files); refresh reads now; nothing is told.
#[test]
#[allow(clippy::too_many_lines)]
fn a_run_for_the_web_page_reads_when_asked_and_shares_the_connections() {
    use ut_testkit::web::{WebRun, methods};
    let fixture = Fixture::new();
    let mut window = fixture.window();
    until(&mut window, "tables", "the window's tables", |rows| {
        by_id(rows).contains_key(&table("customers"))
    });
    let mut web = WebRun::start(
        std::path::Path::new(&plugin()),
        &fixture.path("data"),
        &fixture.settings(),
    );
    assert_eq!(web.manifest["startedFor"], "web");
    let tables = |web: &mut WebRun| -> Vec<String> {
        web.call("rows/list", &json!({"view": "tables"}))
            .expect("rows")["rows"]
            .as_array()
            .expect("rows")
            .iter()
            .map(|row| row["id"].as_str().expect("an id").to_owned())
            .collect()
    };
    assert!(
        tables(&mut web).contains(&table("customers")),
        "read when asked"
    );

    let names = |listed: Value| -> Vec<String> {
        listed["sources"]
            .as_array()
            .expect("sources")
            .iter()
            .map(|one| one["id"].as_str().expect("an id").to_owned())
            .collect()
    };
    web.call(
        "sources/add",
        &json!({"view": "connections",
                "fields": {"name": "copy", "engine": "sqlite", "address": fixture.shop()}}),
    )
    .expect("added on the web page");
    let listed = window
        .call::<ListSources>(&SourcesListParams {
            view: "connections".into(),
        })
        .expect("listed");
    assert_eq!(
        names(serde_json::to_value(&listed).expect("JSON")),
        ["shop", "copy"]
    );
    let taken = window
        .call_waiting::<AddSource>(
            &SourceAddParams {
                view: "connections".into(),
                fields: [
                    ("name", "copy"),
                    ("engine", "sqlite"),
                    ("address", &*fixture.shop()),
                ]
                .iter()
                .map(|(id, value)| ((*id).to_owned(), SourceValue::Text((*value).to_owned())))
                .collect(),
                proposal: None,
            },
            Duration::from_mins(1),
        )
        .expect_err("a name taken on the web page");
    assert!(reason(&taken).contains("taken"), "{}", reason(&taken));

    let switch = |web: &mut WebRun| {
        web.call(
            "action/run",
            &json!({"action": "writes", "view": "connections", "item": "shop"}),
        )
        .expect("switched")
    };
    let kept = || -> Value {
        serde_json::from_str(
            &std::fs::read_to_string(fixture.path("data").join("writes.json")).expect("kept"),
        )
        .expect("JSON")
    };
    switch(&mut web);
    assert!(kept().get("shop").is_some(), "on: {}", kept());
    run(&mut window, "connections", "writes", Some("shop"), None).expect("off in the window");
    assert!(kept().get("shop").is_none(), "off: {}", kept());
    switch(&mut web);
    assert!(
        kept().get("shop").is_some(),
        "on again, from the newest: {}",
        kept()
    );

    web.call(
        "action/run",
        &json!({"action": "query", "view": "result",
                "form": {"connection": "shop", "sql": "SELECT count(*) FROM customers",
                         "run": "read only"}}),
    )
    .expect("run on the web page");
    let deadline = Instant::now() + WAIT;
    while !fixture
        .history()
        .iter()
        .any(|ran| ran["sql"] == "SELECT count(*) FROM customers")
    {
        assert!(
            Instant::now() < deadline,
            "in the history: {:?}",
            fixture.history()
        );
        std::thread::sleep(Duration::from_millis(50));
    }

    let made = rusqlite::Connection::open(fixture.path("shop.db")).expect("open");
    made.execute_batch("CREATE TABLE refunds (id INTEGER PRIMARY KEY)")
        .expect("made");
    drop(made);
    assert!(
        !tables(&mut web).contains(&table("refunds")),
        "read within its time"
    );
    web.call(
        "action/run",
        &json!({"action": "refresh", "view": "tables"}),
    )
    .expect("refreshed");
    assert!(
        tables(&mut web).contains(&table("refunds")),
        "refresh reads now"
    );
    assert_eq!(
        methods(&web.notices(Duration::from_secs(1))),
        Vec::<String>::new()
    );
    window.shutdown();
}
