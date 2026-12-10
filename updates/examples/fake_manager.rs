//! A package manager for the tests: `fake_manager DIR NAME ARGS…` prints DIR/NAME.out on its
//! standard output and DIR/NAME.err on its standard error, then ends with the code in
//! DIR/NAME.code (0 when there is none). Each call is added to DIR/calls.txt as a line
//! `NAME ARGS…`. Every package in the tests is made up.

use std::io::Write as _;
use std::path::PathBuf;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [dir, name, rest @ ..] = args.as_slice() else {
        eprintln!("usage: fake_manager DIR NAME ARGS…");
        std::process::exit(2);
    };
    let dir = PathBuf::from(dir);
    if let Ok(mut calls) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join("calls.txt"))
    {
        // One write a line: the managers are asked side by side, into the same file.
        let _ = calls.write_all(format!("{name} {}\n", rest.join(" ")).as_bytes());
    }
    let read = |ending: &str| {
        std::fs::read_to_string(dir.join(format!("{name}.{ending}"))).unwrap_or_default()
    };
    print!("{}", read("out"));
    eprint!("{}", read("err"));
    std::process::exit(read("code").trim().parse().unwrap_or(0));
}
