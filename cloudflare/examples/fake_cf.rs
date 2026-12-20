//! A pretend `cf` (Cloudflare's CLI) for the tests: `fake_cf --fake-dir DIR <cf's arguments>`.
//! It answers as the real cf 1.1 does: a call's `result` as JSON on standard output, a list's
//! paging as `result_info: {…}` on standard error, and a failure in cf's box on standard error
//! with exit code 1 (the forms read from the real cf against a pretend API).
//!
//! DIR/world.json holds a made-up Cloudflare:
//! - `signed_out`: true when cf has no sign-in; `token_invalid`: signed in with a token Cloudflare
//!   no longer takes (whoami's `tokenValid` false); `who`: whoami's `email`.
//! - `accounts`, `zones`: lists as the API gives them; `records`: by zone id.
//! - `workers`, `pages`, `d1`, `kv`, `tunnels`: by account id, each a list; `r2`: by account id,
//!   `{"buckets": […]}`.
//! - `not_json`: `{"<account> <command>": true}` answers that call with words that are not JSON.
//! - `failing`: `{"<account> <command>": "words"}` (`-` for no account) fails that call with
//!   Cloudflare's code 10000 and those words.
//! - `tail`: by Worker, the events `observability tail` prints; a Worker not there ends the tail
//!   with cf's words.
//! - `tail_flood`: a Worker whose tail is never quiet: numbered lines, 100 every 5 ms.
//!
//! Each call is added to DIR/calls.jsonl: its arguments and the account it was in
//! (`CLOUDFLARE_ACCOUNT_ID`), and whether telemetry was off. DIR/slow holds milliseconds to wait
//! before answering. `observability tail` prints the Worker's events, then DIR/tail-more's lines
//! as they are added, until stopped.

use std::io::Write as _;
use std::path::{Path, PathBuf};

use serde_json::{Value, json};

#[allow(clippy::too_many_lines)] // One command after another, as cf has them.
fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (dir, args) = match args.split_first() {
        Some((flag, rest)) if flag == "--fake-dir" && !rest.is_empty() => {
            (PathBuf::from(&rest[0]), rest[1..].to_vec())
        }
        _ => {
            eprintln!("usage: fake_cf --fake-dir DIR ARGS…");
            std::process::exit(2);
        }
    };
    let account = std::env::var("CLOUDFLARE_ACCOUNT_ID").unwrap_or_default();
    log(&dir, &args, &account);
    let _running = Running::new(&dir);
    if let Ok(slow) = std::fs::read_to_string(dir.join("slow"))
        && let Ok(millis) = slow.trim().parse::<u64>()
    {
        std::thread::sleep(std::time::Duration::from_millis(millis));
    }
    let world: Value = std::fs::read_to_string(dir.join("world.json"))
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or(Value::Null);
    // The options taken out: what is left is the command.
    let mut words: Vec<&str> = Vec::new();
    let mut options: Vec<(String, String)> = Vec::new();
    let mut at = 0;
    while at < args.len() {
        let arg = args[at].as_str();
        if let Some((name, value)) = arg.strip_prefix("--").and_then(|one| one.split_once('=')) {
            // As cf (yargs) reads it: the value bound to its option, whatever it starts with.
            options.push((name.to_owned(), value.to_owned()));
            at += 1;
        } else if let Some(name) = arg.strip_prefix("--") {
            options.push((
                name.to_owned(),
                args.get(at + 1).cloned().unwrap_or_default(),
            ));
            at += 2;
        } else {
            words.push(arg);
            at += 1;
        }
    }
    let option = |name: &str| {
        options
            .iter()
            .find(|(one, _)| one == name)
            .map(|(_, value)| value.clone())
    };
    let command = words.join(" ");
    let signed_out = world["signed_out"] == true;
    if command == "auth whoami" {
        if signed_out {
            print(&json!({"authenticated": false, "error": "Not logged in",
                          "profile": {"name": "default", "source": "default", "overridden": false}}));
        } else {
            print(&json!({"authenticated": true, "email": world["who"],
                          "tokenValid": world["token_invalid"] != true, "accounts": [],
                          "profile": {"name": option("profile").unwrap_or_else(|| "default".into()),
                                      "source": "default", "overridden": false}}));
        }
        return;
    }
    if signed_out {
        eprintln!(
            "\n┌ Error\n│ No authentication token found.\n│\n│ Please set one of the following:\n│   1. Set the CLOUDFLARE_API_TOKEN environment variable\n│   2. Run 'cf auth login' to authenticate via OAuth\n│\n│ For API tokens, visit: https://dash.cloudflare.com/profile/api-tokens\n└\n"
        );
        leave(1);
    }
    let place = if account.is_empty() {
        "-"
    } else {
        account.as_str()
    };
    if let Some(said) = world["failing"][format!("{place} {command}")].as_str() {
        api_error(10000, said, 403);
    }
    if world["not_json"][format!("{place} {command}")] == true {
        println!("made-up words, not JSON");
        leave(0);
    }
    let of_account = |key: &str| world[key][&account].as_array().cloned().unwrap_or_default();
    match command.as_str() {
        "accounts list" => paged(
            world["accounts"].as_array().cloned().unwrap_or_default(),
            &option,
        ),
        "zones list" => paged(
            world["zones"].as_array().cloned().unwrap_or_default(),
            &option,
        ),
        "dns records list" => {
            let zone = option("zone").unwrap_or_default();
            let Some(records) = world["records"][&zone].as_array() else {
                api_error(
                    7003,
                    &format!("Could not route to /client/v4/zones/{zone}/dns_records"),
                    404,
                );
            };
            paged(records.clone(), &option);
        }
        "workers list" => paged(of_account("workers"), &option),
        "pages list" => {
            // Pages gives 10 a page at most, whatever is asked.
            let mut capped = options.clone();
            for (name, value) in &mut capped {
                if name == "per-page" {
                    *value = value.parse::<usize>().unwrap_or(10).min(10).to_string();
                }
            }
            let capped_option = |name: &str| {
                capped
                    .iter()
                    .find(|(one, _)| one == name)
                    .map(|(_, value)| value.clone())
            };
            paged(of_account("pages"), &capped_option);
        }
        "d1 list" => paged(of_account("d1"), &option),
        "kv namespaces list" => paged(of_account("kv"), &option),
        "tunnels list" => {
            // cf 1.2 refuses `--tun-types` ("Unknown arguments: tun-types, tunTypes").
            assert_eq!(option("tun-types"), None);
            assert_eq!(option("is-deleted").as_deref(), Some("false"));
            paged(of_account("tunnels"), &option);
        }
        "r2 buckets list" => {
            let mut answer = world["r2"][&account].clone();
            if answer.is_null() {
                answer = json!({"buckets": []});
            }
            eprintln!("result_info: {}", json!({"cursor": "", "per_page": 1000}));
            print(&answer);
        }
        "observability tail" => {
            let worker = option("worker").unwrap_or_default();
            let Some(events) = world["tail"][&worker].as_array() else {
                api_error(
                    10007,
                    &format!("This Worker does not exist on your account. ({worker})"),
                    404,
                );
            };
            eprintln!("Connected. Press Ctrl-C to stop.");
            for event in events {
                println!("{event}");
            }
            // A Worker never quiet: numbered lines, 100 every 5 ms, until stopped.
            if world["tail_flood"] == worker.as_str() {
                let mut out = std::io::stdout().lock();
                let mut at: u64 = 0;
                loop {
                    let _ = writeln!(out, r#"{{"message": ["flood {at}"]}}"#);
                    at += 1;
                    if at.is_multiple_of(100) {
                        let _ = out.flush();
                        std::thread::sleep(std::time::Duration::from_millis(5));
                    }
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
        _ => {
            eprintln!("\n┌ Error\n│ fake_cf: no answer for {command}\n└\n");
            leave(1);
        }
    }
}

/// A page of `items` as `--page` and `--per-page` ask (cf's default: 20), its paging on standard
/// error.
fn paged(items: Vec<Value>, option: &dyn Fn(&str) -> Option<String>) {
    let per_page = option("per-page")
        .and_then(|one| one.parse::<usize>().ok())
        .unwrap_or(20)
        .max(1);
    let page = option("page")
        .and_then(|one| one.parse::<usize>().ok())
        .unwrap_or(1)
        .max(1);
    let total = items.len();
    let pages = total.div_ceil(per_page).max(1);
    let shown: Vec<Value> = items
        .into_iter()
        .skip((page - 1) * per_page)
        .take(per_page)
        .collect();
    eprintln!(
        "result_info: {}",
        json!({"page": page, "per_page": per_page, "count": shown.len(), "total_count": total,
               "total_pages": pages})
    );
    print(&json!(shown));
}

fn api_error(code: u32, said: &str, status: u16) -> ! {
    eprintln!("\n┌ APIError\n│ [{code}] {said} [code: {code}]\n│ {status} · HTTP\n└\n");
    leave(1);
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

fn log(dir: &Path, args: &[String], account: &str) {
    if let Ok(mut file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join("calls.jsonl"))
    {
        let telemetry = std::env::var("CF_SEND_TELEMETRY").unwrap_or_default();
        let proxy = std::env::var("HTTPS_PROXY").unwrap_or_default();
        let delegation = std::env::var("CF_DELEGATION").unwrap_or_default();
        // One write for the whole line: the plugin runs several calls at once.
        let line = format!(
            "{}\n",
            json!({"args": args, "account": account, "telemetry": telemetry, "proxy": proxy,
                   "delegation": delegation})
        );
        let _ = file.write_all(line.as_bytes());
    }
}
