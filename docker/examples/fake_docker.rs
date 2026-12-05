//! A pretend docker for the tests: `fake_docker --fake-dir DIR <docker's arguments>`.
//!
//! DIR/world.json holds `version`, `cores`, `containers` (as `docker inspect` gives them),
//! `stats` (by short id: `{"cpu": "38.5%", "mem": "412MiB / 7.6GiB"}`), `logs` (by full id: rows
//! `{"t": RFC 3339, "text", "err": bool}`), `events` (as `docker events --format "{{json .}}"`
//! writes them) and `refuse` (ids whose actions fail). Each call is
//! added to DIR/calls.jsonl, one write a line. DIR/down makes every call say the daemon is not
//! there. A world is changed by writing it whole beside and putting it in place; a read that finds
//! it unreadable tries again.

#![allow(clippy::too_many_lines)]

use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::{Value, json};

const TRIES: u32 = 50;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (dir, args) = match args.split_first() {
        Some((flag, rest)) if flag == "--fake-dir" && !rest.is_empty() => {
            (PathBuf::from(&rest[0]), rest[1..].to_vec())
        }
        _ => {
            eprintln!("usage: fake_docker --fake-dir DIR ARGS…");
            std::process::exit(2);
        }
    };
    log(&dir, &args);
    if dir.join("down").exists() {
        eprintln!(
            "Cannot connect to the Docker daemon at unix:///var/run/docker.sock. Is the docker daemon running?"
        );
        std::process::exit(1);
    }
    let words: Vec<&str> = args.iter().map(String::as_str).collect();
    if dir.join("garbage").exists() && words.first() == Some(&"inspect") {
        println!("<html>a proxy's page</html>");
        return;
    }
    match words.as_slice() {
        ["info", "--format", _] => {
            let world = read_world(&dir);
            println!(
                "{} {}",
                world["version"].as_str().unwrap_or("29.0.0"),
                world["cores"].as_u64().unwrap_or(4)
            );
        }
        ["ps", "-aq", "--no-trunc"] => {
            // `"Unlisted": true`: not listed yet, though `stats` gives it (as docker may, between
            // a container's start and the next list).
            for container in containers(&read_world(&dir))
                .into_iter()
                .filter(|container| container["Unlisted"] != true)
            {
                println!("{}", container["Id"].as_str().unwrap_or_default());
            }
        }
        ["inspect", ids @ ..] => {
            let world = read_world(&dir);
            let found: Vec<Value> = ids
                .iter()
                .filter_map(|id| containers(&world).into_iter().find(|c| c["Id"] == *id))
                .collect();
            println!("{}", Value::Array(found.clone()));
            if found.len() < ids.len() {
                eprintln!("Error: No such object");
                std::process::exit(1);
            }
        }
        [verb @ ("restart" | "stop" | "start"), id] => {
            // Refused before the lock: it changes nothing, and `exit` would leave the lock held
            // (it runs no `Drop`).
            if read_world(&dir)["refuse"]
                .as_array()
                .is_some_and(|ids| ids.iter().any(|r| r == *id))
            {
                eprintln!("Error response from daemon: cannot {verb} container {id}: refused");
                std::process::exit(1);
            }
            // Actions on many containers run at once: each changes the world under the lock, or
            // one would write back a world read before another's change, and undo it.
            let _lock = Lock::take(&dir);
            let mut world = read_world(&dir);
            let state = if *verb == "stop" { "exited" } else { "running" };
            if let Some(rows) = world["containers"].as_array_mut() {
                for row in rows.iter_mut().filter(|row| row["Id"] == *id) {
                    row["State"]["Status"] = json!(state);
                }
            }
            write_world(&dir, &world);
            println!("{id}");
        }
        ["stats", "--format", _] => loop {
            // Its test gone (its folder removed, also when it failed): it ends. Else, with no
            // container running it writes nothing, never learns its reader is gone, and holds the
            // test's error output open for ever.
            if !dir.exists() {
                return;
            }
            // Each round as Docker 27 writes it: the screen cleared, a line a running container,
            // each ended by clearing the rest of the line, then a line cleared and the rest of the
            // screen.
            let world = read_world(&dir);
            // As docker: with no container running it writes nothing, not even the clearing.
            let mut out = String::new();
            let mut cleared = false;
            for container in containers(&world) {
                if container["State"]["Status"] != "running" {
                    continue;
                }
                if !cleared {
                    out.push_str("\u{1b}[2J\u{1b}[H");
                    cleared = true;
                }
                let id = container["Id"].as_str().unwrap_or_default();
                let short = id.get(..12).unwrap_or(id);
                let stats = &world["stats"][short];
                out.push_str(
                    &json!({"ID": short, "Name": container["Name"], "CPUPerc": stats["cpu"].as_str().unwrap_or("0.00%"),
                            "MemUsage": stats["mem"].as_str().unwrap_or("0B / 1GiB")})
                    .to_string(),
                );
                out.push_str("\u{1b}[K\n");
            }
            if cleared {
                out.push_str("\u{1b}[K\n\u{1b}[J");
            }
            let mut stdout = std::io::stdout().lock();
            if stdout
                .write_all(out.as_bytes())
                .and_then(|()| stdout.flush())
                .is_err()
            {
                return;
            }
            drop(stdout);
            std::thread::sleep(Duration::from_millis(200));
        },
        ["events", "--since", since, "--format", _] => {
            // The world's `events` (each as `docker events --format "{{json .}}"` writes it) from
            // `since` (seconds, nanoseconds after a point; the moment itself too, as docker), then
            // each one added to them. DIR/events_end: it ends after the first ones (as docker
            // does when the daemon goes).
            let since = since_nano(since);
            let events = |world: &Value| world["events"].as_array().cloned().unwrap_or_default();
            let mut shown = 0;
            loop {
                if !dir.exists() {
                    return;
                }
                let all = events(&read_world(&dir));
                let mut out = String::new();
                for event in all.iter().skip(shown) {
                    if event["timeNano"].as_i64().unwrap_or(0) >= since {
                        out.push_str(&event.to_string());
                        out.push('\n');
                    }
                }
                shown = shown.max(all.len());
                let mut stdout = std::io::stdout().lock();
                if stdout
                    .write_all(out.as_bytes())
                    .and_then(|()| stdout.flush())
                    .is_err()
                {
                    return;
                }
                drop(stdout);
                if dir.join("events_end").exists() {
                    return;
                }
                std::thread::sleep(Duration::from_millis(150));
            }
        }
        ["logs", rest @ ..] => {
            let follow = rest.contains(&"-f");
            let id = rest.last().copied().unwrap_or_default();
            let since: Option<f64> = rest
                .iter()
                .position(|word| *word == "--since")
                .and_then(|at| rest.get(at + 1))
                .and_then(|value| value.parse().ok());
            let tail: Option<usize> = rest
                .iter()
                .position(|word| *word == "--tail")
                .and_then(|at| rest.get(at + 1))
                .and_then(|value| value.parse().ok());
            let world = read_world(&dir);
            if !containers(&world).iter().any(|c| c["Id"] == id) {
                eprintln!("Error response from daemon: No such container: {id}");
                std::process::exit(1);
            }
            let rows = |world: &Value| -> Vec<Value> {
                world["logs"][id].as_array().cloned().unwrap_or_default()
            };
            let all = rows(&world);
            let mut shown = 0;
            let first: Vec<&Value> = all
                .iter()
                .filter(|row| {
                    since.is_none_or(|since| {
                        let time = chrono::DateTime::parse_from_rfc3339(
                            row["t"].as_str().unwrap_or_default(),
                        )
                        .map_or(0, |t| t.timestamp_millis());
                        // docker's --since takes the moment itself too.
                        #[allow(clippy::cast_precision_loss)]
                        let at = time as f64 / 1000.0;
                        at >= since - 1e-6
                    })
                })
                .collect();
            let skip = tail.map_or(0, |tail| first.len().saturating_sub(tail));
            for row in first.iter().skip(skip) {
                print_row(row);
            }
            shown += all.len();
            if !follow {
                return;
            }
            loop {
                std::thread::sleep(Duration::from_millis(150));
                if !dir.exists() {
                    return;
                }
                let world = read_world(&dir);
                let now = rows(&world);
                for row in now.iter().skip(shown) {
                    print_row(row);
                }
                shown = shown.max(now.len());
                let running = containers(&world)
                    .iter()
                    .any(|c| c["Id"] == id && c["State"]["Status"] == "running");
                if !running {
                    return;
                }
            }
        }
        other => {
            eprintln!("fake_docker does not know {other:?}");
            std::process::exit(2);
        }
    }
}

/// `docker events --since`'s time: seconds, with up to nine digits of them after a point.
fn since_nano(since: &str) -> i64 {
    let (seconds, part) = since.split_once('.').unwrap_or((since, ""));
    let seconds: i64 = seconds.parse().unwrap_or(0);
    let part: String = part.chars().chain(std::iter::repeat('0')).take(9).collect();
    seconds * 1_000_000_000 + part.parse::<i64>().unwrap_or(0)
}

fn print_row(row: &Value) {
    let line = format!(
        "{} {}\n",
        row["t"].as_str().unwrap_or_default(),
        row["text"].as_str().unwrap_or_default()
    );
    if row["err"] == true {
        let mut err = std::io::stderr().lock();
        let _ = err.write_all(line.as_bytes());
        let _ = err.flush();
    } else {
        let mut out = std::io::stdout().lock();
        let _ = out.write_all(line.as_bytes());
        let _ = out.flush();
    }
}

/// The world's lock, held while it is read, changed and written back: a file made only when it is
/// not there, naming who holds it. One not let go (a call that died holding it) is not taken: the
/// next call says so after 5 s, and fails.
struct Lock(PathBuf);

impl Lock {
    fn take(dir: &Path) -> Self {
        let path = dir.join("world.lock");
        for _ in 0..TRIES * 10 {
            if let Ok(mut file) = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&path)
            {
                // Who holds it, for the message of one that waits too long.
                let _ = write!(
                    file,
                    "{} {:?}",
                    std::process::id(),
                    std::env::args().collect::<Vec<_>>()
                );
                return Self(path);
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        // Not taken: said, not gone on without it (and another's lock not removed after).
        let holder = std::fs::read_to_string(&path).unwrap_or_default();
        eprintln!(
            "fake docker: {} still held after 5 s, by {holder}",
            path.display()
        );
        std::process::exit(1)
    }
}

impl Drop for Lock {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

fn containers(world: &Value) -> Vec<Value> {
    world["containers"].as_array().cloned().unwrap_or_default()
}

fn read_world(dir: &Path) -> Value {
    for _ in 0..TRIES {
        let read = std::fs::read_to_string(dir.join("world.json"))
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok());
        if let Some(world) = read {
            return world;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    json!({})
}

fn write_world(dir: &Path, world: &Value) {
    let beside = dir.join(format!("world.json.{}", std::process::id()));
    if std::fs::write(&beside, world.to_string()).is_err() {
        return;
    }
    for _ in 0..TRIES {
        if std::fs::rename(&beside, dir.join("world.json")).is_ok() {
            return;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    let _ = std::fs::remove_file(&beside);
}

fn log(dir: &Path, args: &[String]) {
    if let Ok(mut file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join("calls.jsonl"))
    {
        let mut line = json!({"args": args, "pid": std::process::id()}).to_string();
        line.push('\n');
        let _ = file.write_all(line.as_bytes());
    }
}
