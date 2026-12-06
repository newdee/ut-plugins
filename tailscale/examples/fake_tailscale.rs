//! A tailscale for the tests: `fake_tailscale --fake-dir DIR ARGS…`. `status --json` prints
//! DIR/status.json as it is; `ping … <address>` prints the line DIR/ping.json gives that address
//! (none: no answer, exit 1; a pong `via DERP` exits 1, as tailscale's does, unless
//! `--until-direct=false`). DIR/down makes every call fail as when the daemon is not running;
//! DIR/slow holds milliseconds to wait first. Each call is added to DIR/calls.jsonl, one line a
//! call, written whole.
//!
//! Every machine, address and person in the tests' status is made up.

use std::io::Write as _;
use std::path::{Path, PathBuf};

use serde_json::{Value, json};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (dir, args) = match args.split_first() {
        Some((flag, rest)) if flag == "--fake-dir" && !rest.is_empty() => {
            (PathBuf::from(&rest[0]), rest[1..].to_vec())
        }
        _ => {
            eprintln!("usage: fake_tailscale --fake-dir DIR ARGS…");
            std::process::exit(2);
        }
    };
    log(&dir, &args);
    if let Ok(slow) = std::fs::read_to_string(dir.join("slow"))
        && let Ok(millis) = slow.trim().parse::<u64>()
    {
        std::thread::sleep(std::time::Duration::from_millis(millis));
    }
    if dir.join("down").exists() {
        eprintln!(
            "failed to connect to local tailscaled; it doesn't appear to be running (sudo systemctl start tailscaled ?)"
        );
        std::process::exit(1);
    }
    let words: Vec<&str> = args.iter().map(String::as_str).collect();
    match words.as_slice() {
        ["status", "--json"] => match std::fs::read_to_string(dir.join("status.json")) {
            Ok(status) => print!("{status}"),
            Err(error) => {
                eprintln!("fake_tailscale: status.json: {error}");
                std::process::exit(1);
            }
        },
        ["ping", .., address] => {
            let pings: Value = std::fs::read_to_string(dir.join("ping.json"))
                .ok()
                .and_then(|text| serde_json::from_str(&text).ok())
                .unwrap_or_else(|| json!({}));
            if let Some(line) = pings.get(*address).and_then(Value::as_str) {
                println!("{line}");
                // As tailscale: a pong through a relay fails unless no direct path is asked for.
                if line.contains("via DERP") && !words.contains(&"--until-direct=false") {
                    eprintln!("direct connection not established");
                    std::process::exit(1);
                }
            } else {
                println!("ping \"{address}\" timed out");
                eprintln!("no reply");
                std::process::exit(1);
            }
        }
        _ => {
            eprintln!("fake_tailscale: unknown call {args:?}");
            std::process::exit(2);
        }
    }
}

fn log(dir: &Path, args: &[String]) {
    let mut line = json!(args).to_string();
    line.push('\n');
    let file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join("calls.jsonl"));
    // One write a call: lines of calls made at once never interleave.
    if let Ok(mut file) = file {
        let _ = file.write_all(line.as_bytes());
    }
}
