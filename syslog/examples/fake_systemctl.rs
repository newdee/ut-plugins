//! A pretend `systemctl` for the tests: `fake_systemctl --fake-dir DIR show --no-pager -p … UNIT`.
//!
//! DIR/units.json holds each unit's properties (`{"unit": {"ActiveState": "failed", …}}`); it
//! prints those asked for as `Name=value`, as `systemctl show` does.

use std::path::PathBuf;

use serde_json::{Map, Value};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (dir, args) = match args.split_first() {
        Some((flag, rest)) if flag == "--fake-dir" && !rest.is_empty() => {
            (PathBuf::from(&rest[0]), rest[1..].to_vec())
        }
        _ => {
            eprintln!("usage: fake_systemctl --fake-dir DIR ARGS…");
            std::process::exit(2);
        }
    };
    let units: Map<String, Value> = std::fs::read_to_string(dir.join("units.json"))
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default();
    let asked: Vec<&str> = args
        .iter()
        .position(|arg| arg == "-p")
        .and_then(|at| args.get(at + 1))
        .map(|names| names.split(',').collect())
        .unwrap_or_default();
    let Some(unit) = args.last() else { return };
    let properties = units.get(unit).and_then(Value::as_object);
    for name in asked {
        let value = properties
            .and_then(|all| all.get(name))
            .and_then(Value::as_str)
            .unwrap_or_default();
        println!("{name}={value}");
    }
}
