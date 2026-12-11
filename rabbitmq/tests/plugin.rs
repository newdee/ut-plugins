//! The plugin as UnifyTerm runs it: started and spoken to by UnifyTerm's own client
//! (`unifyterm-plugin`), with a pretend RabbitMQ management API behind it (answers shaped as
//! RabbitMQ 4.4 gives them). The window is `ut-queuewin`'s; these tests hold it as the RabbitMQ
//! plugin shows it. Every name here is made up.

use std::collections::BTreeMap;
use std::io::{BufRead as _, BufReader, Write as _};
use std::net::TcpListener;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use unifyterm_plugin::client::Client;
use unifyterm_plugin::host::Host;
use unifyterm_plugin::types::{
    ActionDone, ActionRunParams, HostInfo, InitializeParams, ItemsListParams, Row, RowDetails,
    RowGetParams, SeriesListParams, StartedFor, StatsGetParams, ToolCallParams,
};
use unifyterm_plugin::wire::{
    AddSource, CallTool, GetRow, GetStats, ListRows, ListSeries, RunAction,
};

const WAIT: Duration = Duration::from_secs(20);
const SEP: char = '\u{1f}';

fn plugin() -> String {
    env!("CARGO_BIN_EXE_unifyterm-rabbitmq").to_owned()
}

fn id(parts: &[&str]) -> String {
    parts.join(&SEP.to_string())
}

/// What the pretend server answers, changed by the tests between reads.
struct Answers {
    queues: Value,
    consumers: Value,
    asked: Vec<String>,
}

fn queue(vhost: &str, name: &str, ready: u64, consumers: u64, published: u64) -> Value {
    json!({"arguments": {"x-queue-type": "classic"}, "auto_delete": false, "consumers": consumers,
           "durable": true, "exclusive": false, "internal": false,
           "message_stats": {"publish": published, "deliver_get": published - ready},
           "messages_ready": ready, "messages_unacknowledged": 0, "name": name, "policy": null,
           "state": "running", "type": "classic", "vhost": vhost})
}

/// `/`: audit-log (1 waiting, read by auditor); `shop`: orders (3 waiting, no consumer),
/// payments (empty, read by billing-worker-1).
fn answers() -> Answers {
    Answers {
        queues: json!([
            queue("/", "audit-log", 1, 1, 1),
            queue("shop", "orders", 3, 0, 3),
            queue("shop", "payments", 0, 1, 10)
        ]),
        consumers: json!([
            {"channel_details": {"peer_host": "10.0.0.7", "peer_port": 63112}, "consumer_tag": "billing-worker-1",
             "queue": {"name": "payments", "vhost": "shop"}},
            {"channel_details": {"peer_host": "10.0.0.9", "peer_port": 5001}, "consumer_tag": "auditor",
             "queue": {"name": "audit-log", "vhost": "/"}}
        ]),
        asked: Vec::new(),
    }
}

const GOT: &str = r#"[{"payload_bytes":17,"redelivered":false,"exchange":"","routing_key":"orders","message_count":2,"properties":[],"payload":"order 1001 placed","payload_encoding":"string"},{"payload_bytes":14,"redelivered":false,"exchange":"","routing_key":"orders","message_count":1,"properties":{"timestamp":1765360000,"headers":{"tenant":"acme-test"},"content_type":"application/json"},"payload":"{\"order\":1002}","payload_encoding":"string"},{"payload_bytes":4,"redelivered":true,"exchange":"","routing_key":"orders","message_count":0,"properties":[],"payload":"AAEC/w==","payload_encoding":"base64"}]"#;

/// Serves the management API's paths the engine asks for, a connection each, until the test ends.
fn serve(answers: Arc<Mutex<Answers>>) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").expect("a port");
    let address = format!("http://{}", listener.local_addr().expect("its address"));
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { return };
            let mut reader = BufReader::new(stream.try_clone().expect("a stream"));
            let mut first = String::new();
            if reader.read_line(&mut first).is_err() {
                continue;
            }
            let mut length = 0;
            loop {
                let mut line = String::new();
                if reader.read_line(&mut line).is_err() || line.trim_end().is_empty() {
                    break;
                }
                if let Some((name, value)) = line.trim_end().split_once(": ")
                    && name.eq_ignore_ascii_case("content-length")
                {
                    length = value.parse().unwrap_or(0);
                }
            }
            let mut sent = vec![0; length];
            let _ = std::io::Read::read_exact(&mut reader, &mut sent);
            let path = first
                .split_whitespace()
                .nth(1)
                .unwrap_or_default()
                .to_owned();
            let body = {
                let mut answers = answers.lock().expect("the answers");
                let sent = String::from_utf8_lossy(&sent);
                answers
                    .asked
                    .push(format!("{} {sent}", first.trim_end()).trim_end().to_owned());
                if path.starts_with("/api/whoami") {
                    json!({"name": "demo", "tags": ["monitoring"]}).to_string()
                } else if path.starts_with("/api/queues/shop/orders/get") {
                    GOT.to_owned()
                } else if path.starts_with("/api/queues") {
                    let items = answers.queues.as_array().cloned().unwrap_or_default();
                    json!({"filtered_count": items.len(), "item_count": items.len(), "items": items,
                           "page": 1, "page_count": 1, "page_size": 500, "total_count": items.len()})
                    .to_string()
                } else if path.starts_with("/api/consumers") {
                    answers.consumers.to_string()
                } else {
                    String::new()
                }
            };
            let status = if body.is_empty() {
                "404 Not Found"
            } else {
                "200 OK"
            };
            let _ = write!(
                stream,
                "HTTP/1.1 {status}\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                body.len()
            );
        }
    });
    address
}

fn start(folder: &tempfile::TempDir, started_for: StartedFor, settings: Value) -> Client {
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
        settings,
        proxy: None,
        locale: "en".into(),
        started_for,
    };
    let (client, left_out) =
        Client::start(&[plugin()], &params, Host::new("rabbitmq", None)).expect("started");
    assert!(
        left_out.is_empty(),
        "UnifyTerm leaves nothing out: {left_out:?}"
    );
    client
}

fn settings(address: &str) -> Value {
    json!({"lag_warn": 2, "connections": [
        {"name": "shop", "address": address}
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

fn act(client: &mut Client, view: &str, action: &str, item: &str) -> anyhow::Result<ActionDone> {
    client.call::<RunAction>(&ActionRunParams {
        action: action.into(),
        view: view.into(),
        item: Some(item.to_owned()),
        message: None,
        compose: None,
        form: None,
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

fn field(details: &RowDetails, label: &str) -> String {
    details
        .fields
        .iter()
        .find(|field| field.label == label)
        .map_or_else(
            || panic!("no {label} in {details:?}"),
            |field| field.value.clone(),
        )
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

#[test]
#[allow(clippy::too_many_lines)]
fn a_window_shows_queues_groups_lag_and_the_next_messages() {
    let answers = Arc::new(Mutex::new(answers()));
    let address = serve(Arc::clone(&answers));
    let folder = tempfile::tempdir().expect("a folder");
    let mut client = start(&folder, StartedFor::Window, settings(&address));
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
    assert_eq!(views, ["connections", "topics", "groups", "messages"]);
    assert_eq!(
        (&manifest["name"], &manifest["title"], &manifest["version"]),
        (
            &json!("rabbitmq"),
            &json!("RabbitMQ"),
            &json!(env!("CARGO_PKG_VERSION"))
        )
    );
    // Only RabbitMQ's fields: no engine to choose, no SASL.
    let fields: Vec<&str> = manifest["views"][0]["components"][0]["fields"]
        .as_array()
        .expect("fields")
        .iter()
        .filter_map(|field| field["id"].as_str())
        .collect();
    assert_eq!(
        fields,
        ["name", "address", "user", "password", "tls", "vhost"]
    );
    let tools: Vec<&str> = manifest["tools"]
        .as_array()
        .expect("tools")
        .iter()
        .filter_map(|tool| tool["name"].as_str())
        .collect();
    assert_eq!(
        tools,
        ["lag"],
        "no peek for agents: it would take the messages"
    );
    assert_eq!(manifest["views"][1]["agents"], "read");
    // RabbitMQ has queues: the window says so, not "topics".
    assert_eq!(manifest["views"][1]["title"], "Queues");
    assert_eq!(manifest["views"][2]["columns"][3]["title"], "Queues");
    // A queue has no partitions: no column for them in the queues or the messages.
    for view in manifest["views"].as_array().expect("views") {
        let columns: Vec<&str> = view["columns"]
            .as_array()
            .map(|columns| {
                columns
                    .iter()
                    .filter_map(|one| one["id"].as_str())
                    .collect()
            })
            .unwrap_or_default();
        assert!(
            !columns.contains(&"partitions") && !columns.contains(&"partition"),
            "{}: {columns:?}",
            view["id"]
        );
    }
    assert_eq!(
        manifest["views"][3].get("agents"),
        None,
        "messages are not for agents"
    );

    // The tree: the connection, its virtual hosts, their queues.
    let (orders, payments, audit) = (
        id(&["t", "shop", "shop", "orders"]),
        id(&["t", "shop", "shop", "payments"]),
        id(&["t", "shop", "/", "audit-log"]),
    );
    let rows = rows_when(&mut client, "topics", |rows| rows.len() >= 6);
    assert_eq!(
        ids(&rows),
        [
            id(&["c", "shop"]),
            id(&["v", "shop", "/"]),
            audit.clone(),
            id(&["v", "shop", "shop"]),
            orders.clone(),
            payments.clone()
        ]
    );
    assert_eq!(
        row(&rows, &orders).parent.as_deref(),
        Some(id(&["v", "shop", "shop"]).as_str())
    );
    assert_eq!(cell(row(&rows, &orders), "backlog"), 3);
    assert_eq!(cell(row(&rows, &orders), "groups"), 0);
    assert_eq!(cell(row(&rows, &payments), "groups"), 1);
    assert_eq!(cell(row(&rows, &id(&["c", "shop"])), "backlog"), 4);
    let (_, counts) = list(&mut client, "topics", None);
    assert_eq!(
        counts,
        BTreeMap::from([
            ("All".into(), 3),
            ("Lagging".into(), 0),
            ("No consumers".into(), 1),
            ("Internal".into(), 0)
        ])
    );
    let (rows, _) = list(&mut client, "topics", Some("No consumers"));
    assert_eq!(
        ids(&rows),
        [
            id(&["c", "shop"]),
            id(&["v", "shop", "shop"]),
            orders.clone()
        ]
    );

    // The groups: a queue's consumers, under the connection.
    let (billing, auditor) = (
        id(&["g", "shop", "shop", "payments"]),
        id(&["g", "shop", "/", "audit-log"]),
    );
    let (rows, _) = list(&mut client, "groups", None);
    assert_eq!(
        ids(&rows),
        [id(&["c", "shop"]), auditor.clone(), billing.clone()]
    );
    assert_eq!(cell(row(&rows, &billing), "name"), "shop/payments");
    assert_eq!(cell(row(&rows, &billing), "members"), 1);
    assert_eq!(cell(row(&rows, &auditor), "lag"), 1);

    // Payments fills up past lag_warn (2), audit-log is written to: read again with R.
    {
        let mut answers = answers.lock().expect("the answers");
        answers.queues = json!([
            queue("/", "audit-log", 1, 1, 41),
            queue("shop", "orders", 3, 0, 3),
            queue("shop", "payments", 5, 1, 15)
        ]);
    }
    let done = act(&mut client, "topics", "refresh", &orders).expect("read again");
    assert_eq!(done.note.as_deref(), Some("Reading again"));
    let rows = rows_when(&mut client, "topics", |rows| {
        rows.iter()
            .any(|row| row.id == payments && cell(row, "backlog") == 5)
    });
    assert_eq!(cell(row(&rows, &payments), "lag"), 5);
    assert_eq!(
        row(&rows, &payments).tone.map(String::from).as_deref(),
        Some("yellow"),
        "lagging"
    );
    assert!(
        cell(row(&rows, &audit), "in")
            .as_f64()
            .is_some_and(|rate| rate > 0.0),
        "{rows:?}"
    );
    let (_, counts) = list(&mut client, "topics", None);
    assert_eq!(counts.get("Lagging"), Some(&1));
    let (rows, counts) = list(&mut client, "groups", Some("Lagging"));
    assert_eq!(ids(&rows), [id(&["c", "shop"]), billing.clone()]);
    assert_eq!(counts.get("Lagging"), Some(&1));
    let stats = client
        .call::<GetStats>(&StatsGetParams {
            view: "groups".into(),
            filter: None,
            item: None,
        })
        .expect("numbers");
    let stats = serde_json::to_value(&stats.stats).expect("JSON");
    assert_eq!(stats[1]["label"], "Lagging");
    let numbers = client
        .call::<GetStats>(&StatsGetParams {
            view: "topics".into(),
            filter: None,
            item: None,
        })
        .expect("numbers");
    let numbers = serde_json::to_value(&numbers.stats).expect("JSON");
    assert_eq!(numbers[2]["label"], "Queues", "{numbers}");
    assert_eq!(stats[1]["value"], 1);

    // The chart below follows the row: one point a read.
    let series = client
        .call::<ListSeries>(&SeriesListParams {
            view: "groups".into(),
            filter: None,
            item: Some(billing.clone()),
            from: None,
            to: None,
        })
        .expect("series");
    let lag: Vec<f64> = series.series[0]
        .points
        .iter()
        .map(|point| point[1])
        .collect();
    assert_eq!(lag, [0.0, 5.0]);

    // Details: the queue's counts and facts, the groups that read it; a group's members.
    let shown = details(&mut client, "topics", &payments);
    assert_eq!(field(&shown, "Ready"), "5");
    assert_eq!(field(&shown, "Consumers"), "1");
    assert!(
        shown.text.contains("shop/payments  Lag 5"),
        "{}",
        shown.text
    );
    let shown = details(&mut client, "groups", &billing);
    assert!(
        shown.text.contains("billing-worker-1  10.0.0.7"),
        "{}",
        shown.text
    );

    // c: to the group that reads the queue.
    let done = act(&mut client, "topics", "readers", &payments).expect("to the group");
    assert_eq!(done.open.map(|open| open.item), Some(billing.clone()));
    let done = act(&mut client, "topics", "readers", &orders).expect("no group");
    assert_eq!(done.note.as_deref(), Some("No group reads it"));

    // No p: a GET would change the queue. P asks first, and says what it does.
    let actions = manifest["actions"].as_array().expect("actions");
    assert!(
        actions.iter().all(|action| action["id"] != "peek"),
        "{actions:?}"
    );
    let requeue = actions
        .iter()
        .find(|action| action["id"] == "peek_requeue")
        .expect("P");
    assert_eq!(requeue["key"], "P");
    assert_eq!(
        requeue["title"],
        "Peek at the next messages (taken and put back)"
    );
    assert!(
        requeue["confirm"]
            .as_str()
            .is_some_and(|text| text.contains("redelivered")),
        "{requeue}"
    );
    assert!(
        !answers
            .lock()
            .expect("the answers")
            .asked
            .iter()
            .any(|asked| asked.contains("/get")),
        "nothing taken before P"
    );
    let done = act(&mut client, "topics", "peek_requeue", &orders).expect("peeked");
    assert_eq!(
        done.note.as_deref(),
        Some("3 messages next to be delivered from orders (put back, marked redelivered)")
    );
    assert_eq!(
        done.open.map(|open| (open.view, open.item)),
        Some(("messages".into(), id(&["m", "0"])))
    );
    let asked = answers.lock().expect("the answers").asked.clone();
    assert!(
        asked
            .iter()
            .any(|asked| asked.starts_with("POST /api/queues/shop/orders/get")),
        "{asked:?}"
    );
    let (rows, _) = list(&mut client, "messages", None);
    assert_eq!(rows.len(), 3);
    assert_eq!(cell(&rows[0], "key"), "orders");
    let shown = details(&mut client, "messages", &id(&["m", "1"]));
    assert_eq!(shown.format.as_deref(), Some("json"));
    assert!(shown.text.contains("\"order\": 1002"), "{}", shown.text);
    assert_eq!(field(&shown, "tenant"), "acme-test");
    let shown = details(&mut client, "messages", &id(&["m", "2"]));
    assert_eq!(shown.text, "00000000  00 01 02 ff\n");
    assert_eq!(field(&shown, "Redelivered"), "yes");
    let filtered = client
        .call::<ListRows>(&ItemsListParams {
            view: "messages".into(),
            filter: None,
            query: Some("1001".into()),
            cursor: None,
        })
        .expect("rows");
    assert_eq!(ids(&filtered.rows), [id(&["m", "0"])]);
}

#[test]
fn agents_read_the_lag_and_are_refused_a_rabbitmq_peek() {
    let answers = Arc::new(Mutex::new(answers()));
    let address = serve(Arc::clone(&answers));
    let folder = tempfile::tempdir().expect("a folder");
    let mut window = start(&folder, StartedFor::Window, settings(&address));
    rows_when(&mut window, "groups", |rows| rows.len() >= 3);
    let lag_file = folder.path().join("data").join("lag.json");
    let until = Instant::now() + WAIT;
    while !lag_file.is_file() {
        assert!(Instant::now() < until, "no lag.json");
        std::thread::sleep(Duration::from_millis(100));
    }

    let mut agents = start(&folder, StartedFor::Tools, settings(&address));
    let (failed, text) = tool(&mut agents, "lag", json!({}));
    assert!(!failed, "{text}");
    assert!(text.starts_with("As the window read it at "), "{text}");
    assert!(
        text.contains(
            "shop shop/payments (rabbitmq, Stable, members 1; reads payments): lag 0, flat; last hour: 0"
        ),
        "{text}"
    );
    assert!(text.contains("shop audit-log (rabbitmq"), "{text}");
    let (_, text) = tool(&mut agents, "lag", json!({"group": "AUDIT"}));
    assert!(
        !text.contains("payments") && text.contains("audit-log"),
        "{text}"
    );
    let (failed, text) = tool(&mut agents, "lag", json!({"connection": "nope"}));
    assert!(failed && text.contains("No connection"), "{text}");

    // Not offered; asked anyway, refused.
    let (failed, text) = tool(
        &mut agents,
        "peek",
        json!({"connection": "shop", "topic": "orders"}),
    );
    assert!(failed && text.contains("RabbitMQ is not peeked"), "{text}");
    assert!(
        !answers
            .lock()
            .expect("the answers")
            .asked
            .iter()
            .any(|asked| asked.contains("/get")),
        "nothing taken"
    );
    // The rows agents read come from a read of their own run.
    let (rows, _) = list(&mut agents, "topics", None);
    assert!(
        rows.iter()
            .any(|row| row.id == id(&["t", "shop", "shop", "orders"])),
        "{rows:?}"
    );
    // A run for agents acts on nothing.
    let refused = act(&mut agents, "topics", "refresh", "x").expect_err("refused");
    assert!(
        refused.to_string().contains("Agents only read"),
        "{refused}"
    );
    // ... and changes no list of connections.
    let params = serde_json::from_value(json!({"view": "connections", "fields":
        {"name": "events", "address": "http://10.0.0.5:15672"}}))
    .expect("params");
    let refused = agents.call::<AddSource>(&params).expect_err("refused");
    assert!(
        refused.to_string().contains("Agents only read"),
        "{refused}"
    );
    assert!(
        !folder.path().join("data").join("connections.json").exists(),
        "nothing written"
    );
}

#[test]
fn a_queue_named_to_harm_the_terminal_is_shown_plain() {
    let answers = Arc::new(Mutex::new(answers()));
    let evil = "evil\u{1b}]0;owned\u{7}\u{1f}x\ny";
    {
        let mut answers = answers.lock().expect("the answers");
        let queues = answers.queues.as_array_mut().expect("a list");
        queues.push(queue("shop", evil, 2, 0, 2));
    }
    let address = serve(Arc::clone(&answers));
    let folder = tempfile::tempdir().expect("a folder");
    let mut window = start(&folder, StartedFor::Window, settings(&address));
    let plain = "evil\u{fffd}]0;owned\u{fffd}\u{fffd}x y";
    let rows = rows_when(&mut window, "topics", |rows| {
        rows.iter().any(|row| cell(row, "name") == json!(plain))
    });
    for row in &rows {
        assert!(row.id.split(SEP).count() <= 4, "{:?}", row.id);
        let text = serde_json::to_string(&row.cells).expect("JSON");
        assert!(
            !text.contains("\\u001b") && !text.contains("\\u0007"),
            "{text}"
        );
    }
    let id = id(&["t", "shop", "shop", plain]);
    assert_eq!(details(&mut window, "topics", &id).title, plain);
    let (_, text) = tool(&mut window, "lag", json!({}));
    assert!(
        !text.contains('\u{1b}') && !text.contains('\u{7}'),
        "{text}"
    );
}

#[test]
fn two_runs_on_the_same_answers_give_the_same_rows() {
    let address = serve(Arc::new(Mutex::new(answers())));
    let shown = |view: &str| {
        let folder = tempfile::tempdir().expect("a folder");
        let mut client = start(&folder, StartedFor::Window, settings(&address));
        let mut rows = rows_when(&mut client, view, |rows| rows.len() >= 3);
        // A connection's state is when it was read: the one thing that differs by right.
        for row in rows.iter_mut().filter(|row| row.id.starts_with("c\u{1f}")) {
            let state = row.cells.remove("state").unwrap_or_default();
            let state = state.as_str().unwrap_or_default();
            assert!(
                chrono::NaiveDateTime::parse_from_str(state, "%Y-%m-%d %H:%M:%S").is_ok(),
                "{state}"
            );
        }
        serde_json::to_string(&rows).expect("JSON")
    };
    for view in ["topics", "groups"] {
        let first = shown(view);
        assert_eq!(first, shown(view), "{view}");
        assert_eq!(first, shown(view), "{view}");
    }
}

#[test]
fn peek_count_and_refresh_seconds_take_effect() {
    let answers = Arc::new(Mutex::new(answers()));
    let address = serve(Arc::clone(&answers));
    let folder = tempfile::tempdir().expect("a folder");
    let mut settings = settings(&address);
    settings["peek_count"] = json!(7);
    // Below the least (5 s): read every 5 s, not every second.
    settings["refresh_seconds"] = json!(1);
    let mut client = start(&folder, StartedFor::Window, settings);
    let reads = || {
        answers
            .lock()
            .expect("the answers")
            .asked
            .iter()
            .filter(|asked| asked.starts_with("GET /api/queues"))
            .count()
    };
    let orders = id(&["t", "shop", "shop", "orders"]);
    rows_when(&mut client, "topics", |rows| {
        rows.iter().any(|row| row.id == orders)
    });
    let first = Instant::now();
    let read_before = reads();

    act(&mut client, "topics", "peek_requeue", &orders).expect("peeked");
    let asked = answers.lock().expect("the answers").asked.clone();
    let get = asked
        .iter()
        .find(|asked| asked.starts_with("POST /api/queues/shop/orders/get"))
        .expect("a get");
    assert!(
        get.replace(char::is_whitespace, "")
            .contains(r#""count":7,"#),
        "{get}"
    );

    while reads() == read_before {
        assert!(
            first.elapsed() < Duration::from_secs(9),
            "no second read: not every 5 s"
        );
        std::thread::sleep(Duration::from_millis(100));
    }
    assert!(
        first.elapsed() >= Duration::from_secs(4),
        "read again after {:?}: refresh_seconds 1 is taken as 5",
        first.elapsed()
    );
}

#[test]
fn a_connection_that_does_not_answer_says_so_and_a_bad_one_is_not_added() {
    let folder = tempfile::tempdir().expect("a folder");
    // Port 9 (discard) on this machine: nothing listens there.
    let mut client = start(&folder, StartedFor::Window, settings("http://127.0.0.1:9"));
    let rows = rows_when(&mut client, "topics", |rows| {
        rows.first().is_some_and(|row| {
            cell(row, "state")
                .as_str()
                .is_some_and(|state| state.starts_with("failing"))
        })
    });
    assert_eq!(rows.len(), 1, "{rows:?}");
    assert_eq!(rows[0].tone.map(String::from).as_deref(), Some("red"));
    assert!(
        cell(&rows[0], "state")
            .as_str()
            .unwrap_or_default()
            .contains("nothing took the connection at http://127.0.0.1:9"),
        "{rows:?}"
    );
    let stats = client
        .call::<GetStats>(&StatsGetParams {
            view: "topics".into(),
            filter: None,
            item: None,
        })
        .expect("numbers");
    assert_eq!(
        serde_json::to_value(&stats.stats).expect("JSON")[1]["value"],
        1,
        "one failing"
    );

    let add = |fields: Value| {
        serde_json::from_value(json!({"view": "connections", "fields": fields})).expect("params")
    };
    let refused = client
        .call::<AddSource>(&add(json!({"name": "events", "address": "10.0.0.5:15672"})))
        .expect_err("not an address");
    assert!(
        refused
            .to_string()
            .contains("Not an address for rabbitmq: it takes http(s)://host:15672"),
        "{refused}"
    );
    // Another engine (from a copy of a queues connection) is refused, naming this one's.
    let refused = client
        .call::<AddSource>(&add(
            json!({"name": "events", "engine": "kafka", "address": "10.0.0.5:9092"}),
        ))
        .expect_err("not RabbitMQ");
    assert!(
        refused.to_string().contains("No engine kafka: rabbitmq"),
        "{refused}"
    );
    let added = client
        .call::<AddSource>(&add(
            json!({"name": "events", "address": "http://10.0.0.5:15672", "vhost": "shop"}),
        ))
        .expect("added");
    assert_eq!(added.id, "events");
    let kept =
        std::fs::read_to_string(folder.path().join("data").join("connections.json")).expect("kept");
    assert!(
        kept.contains("\"engine\":\"rabbitmq\"") && kept.contains("\"vhost\":\"shop\""),
        "{kept}"
    );
    assert!(!kept.contains("password"), "no password is kept: {kept}");
}
