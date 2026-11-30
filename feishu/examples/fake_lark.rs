//! A pretend lark-cli, for the tests: it answers the commands the plugin runs from a world kept
//! in `DIR/world.json`, in the shapes the real lark-cli 1.0 prints, and writes down
//! each call (its arguments and what came on standard input) in `DIR/calls.jsonl`.
//!
//! world.json: `{"me": "ou_…", "me_name": "…", "chats": [<+chat-list rows>], "messages": [<message
//! rows>], "read": ["om_…"]}`. A message sent is added to the world as the person's own (by
//! `me_name`, "Me" when none), at the time it was sent. A `create_time` of `today HH:MM` is given with today's date (the demo's world,
//! `demo/world.json`, is so always of today).
//! `DIR/fail` there: every `im` command fails with its text.
//! `DIR/slow` there: every command first waits its number of milliseconds.
//! `DIR/fail-search` there: `+messages-search` fails.
//! `DIR/search-more` there: `+messages-search` finds none and says there is more.
//! `DIR/crash-send` there: `+messages-send` ends with no JSON (as a crash after sending would).

use std::io::{Read as _, Write as _};
use std::path::{Path, PathBuf};

use serde_json::{Value, json};

/// The world's folder: `--fake-dir DIR` before the command (the plugin's `lark_cli` setting puts
/// it there), so tests running at once each have their own.
fn folder(args: &mut Vec<String>) -> PathBuf {
    assert_eq!(
        args.first().map(String::as_str),
        Some("--fake-dir"),
        "fake_lark --fake-dir DIR COMMAND..."
    );
    let dir = args.remove(1);
    args.remove(0);
    PathBuf::from(dir)
}

fn world(folder: &Path) -> Value {
    let text = std::fs::read_to_string(folder.join("world.json")).expect("world.json");
    serde_json::from_str(&text).expect("world.json is JSON")
}

/// A flag's value, written `--name value` or `--name=value` (as lark-cli takes both).
fn flag<'a>(args: &'a [String], name: &str) -> Option<&'a str> {
    args.iter().enumerate().find_map(|(at, arg)| {
        if arg == name {
            args.get(at + 1).map(String::as_str)
        } else {
            arg.strip_prefix(name)?.strip_prefix('=')
        }
    })
}

/// Writes the world whole (a new file renamed over the old), so another call never reads half.
fn write_world(folder: &Path, world: &Value) {
    let new = folder.join(format!("world.json.{}.new", std::process::id()));
    std::fs::write(&new, world.to_string()).expect("world written");
    // On Windows a rename over a file another call is reading fails for a moment.
    for _ in 0..50 {
        if std::fs::rename(&new, folder.join("world.json")).is_ok() {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    panic!("world.json not replaced");
}

/// The message with a `today HH:MM` time made today's date and that time.
fn dated(mut message: Value) -> Value {
    let today = message["create_time"]
        .as_str()
        .and_then(|time| time.strip_prefix("today "))
        .map(|time| format!("{} {time}", chrono::Local::now().format("%Y-%m-%d")));
    if let Some(time) = today {
        message["create_time"] = json!(time);
    }
    message
}

fn ok(data: &Value) {
    println!("{}", json!({"ok": true, "identity": "user", "data": data}));
}

fn position(message: &Value) -> u64 {
    message["message_position"]
        .as_str()
        .and_then(|text| text.parse().ok())
        .unwrap_or_default()
}

#[allow(
    clippy::too_many_lines,
    reason = "one match over the commands, read top to bottom"
)]
fn main() {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let folder = folder(&mut args);
    let mut input = String::new();
    if flag(&args, "--text") == Some("-") {
        std::io::stdin()
            .read_to_string(&mut input)
            .expect("standard input");
    }
    let mut calls = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(folder.join("calls.jsonl"))
        .expect("log");
    // One write of the whole line: two plugin runs (the window's, ut mcp's) call at once.
    let line = format!("{}\n", json!({"args": args, "stdin": input}));
    calls.write_all(line.as_bytes()).expect("logged");
    if let Ok(wait) = std::fs::read_to_string(folder.join("slow")) {
        std::thread::sleep(std::time::Duration::from_millis(
            wait.trim().parse().unwrap_or(0),
        ));
    }
    let mut world = world(&folder);
    let my_name = world["me_name"].as_str().unwrap_or("Me").to_owned();
    let words: Vec<&str> = args.iter().map(String::as_str).take(2).collect();
    if words == ["auth", "status"] {
        // As the real one: no --format, no "ok".
        assert!(
            !args.iter().any(|arg| arg == "--format"),
            "auth status takes no --format"
        );
        println!(
            "{}",
            json!({"identity": "user", "identities": {"user": {"openId": world["me"], "userName": my_name}}})
        );
        return;
    }
    if let Ok(why) = std::fs::read_to_string(folder.join("fail")) {
        println!(
            "{}",
            json!({"ok": false, "identity": "user", "error": {"type": "api", "message": why.trim()}})
        );
        std::process::exit(1);
    }
    assert_eq!(
        flag(&args, "--format"),
        Some("json"),
        "im commands ask for JSON"
    );
    assert_eq!(flag(&args, "--as"), Some("user"), "as the person");
    let messages: Vec<Value> = world["messages"]
        .as_array()
        .cloned()
        .unwrap_or_default()
        .into_iter()
        .map(dated)
        .collect();
    match words.get(1).copied() {
        Some("+chat-list") => {
            // As the real one: 20 a page unless asked.
            let most: usize = flag(&args, "--page-size")
                .and_then(|n| n.parse().ok())
                .unwrap_or(20);
            let mut chats = world["chats"].as_array().cloned().unwrap_or_default();
            chats.truncate(most);
            ok(&json!({"chats": chats, "has_more": false, "page_token": ""}));
        }
        Some("+chat-messages-list") => {
            let chat = flag(&args, "--chat-id").expect("--chat-id");
            let most: usize = flag(&args, "--page-size")
                .and_then(|n| n.parse().ok())
                .unwrap_or(50);
            let mut of: Vec<Value> = messages
                .into_iter()
                .filter(|m| m["chat_id"] == chat)
                .collect();
            of.sort_by_key(|m| std::cmp::Reverse(position(m)));
            of.truncate(most);
            ok(&json!({"messages": of, "has_more": false, "total": of.len()}));
        }
        Some("+messages-search") => {
            assert!(
                flag(&args, "--start").is_some(),
                "a search starts somewhere"
            );
            if folder.join("fail-search").exists() {
                println!(
                    "{}",
                    json!({"ok": false, "error": {"message": "search is down"}})
                );
                std::process::exit(1);
            }
            if folder.join("search-more").exists() {
                // More than one search gives: this page holds none of the new ones.
                ok(&json!({"messages": [], "has_more": true, "page_token": "next"}));
            } else {
                ok(&json!({"messages": messages, "has_more": false}));
            }
        }
        Some("+messages-read-status") => {
            let read = world["read"].as_array().cloned().unwrap_or_default();
            let items: Vec<Value> = flag(&args, "--message-ids")
                .unwrap_or_default()
                .split(',')
                .map(|id| json!({"message_id": id, "is_read": read.contains(&json!(id))}))
                .collect();
            ok(&json!({"items": items, "invalid_message_ids": []}));
        }
        Some("+messages-send") => {
            let chat = flag(&args, "--chat-id").expect("--chat-id");
            if folder.join("crash-send").exists() {
                eprintln!("fake_lark: crashed after sending");
                std::process::exit(3);
            }
            assert_eq!(
                flag(&args, "--text"),
                Some("-"),
                "the words come on standard input"
            );
            assert!(
                flag(&args, "--idempotency-key").is_some_and(|key| key.len() <= 50),
                "a key of at most 50"
            );
            let next = messages
                .iter()
                .filter(|m| m["chat_id"] == chat)
                .map(position)
                .max()
                .unwrap_or(0)
                + 1;
            let id = format!("om_sent_{chat}_{next}");
            let sent = json!({"message_id": id, "chat_id": chat, "message_position": next.to_string(),
                              "create_time": chrono::Local::now().format("%Y-%m-%d %H:%M").to_string(),
                              "msg_type": "text", "content": input,
                              "deleted": false, "sender": {"id": world["me"], "name": my_name, "sender_type": "user"}});
            world["messages"]
                .as_array_mut()
                .expect("messages")
                .push(sent);
            write_world(&folder, &world);
            ok(&json!({"message_id": id, "chat_id": chat}));
        }
        other => {
            println!(
                "{}",
                json!({"ok": false, "error": {"message": format!("fake_lark: no command {other:?}")}})
            );
            std::process::exit(2);
        }
    }
}
