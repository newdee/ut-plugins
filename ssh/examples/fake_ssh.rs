//! A pretend `ssh` and `ssh-add` for the plugin's tests. Nothing here connects anywhere.
//!
//! `fake_ssh --as ssh|ssh-add --log FILE [--agent FILE] ARGS...`
//!
//! Options are read as OpenSSH reads them (getopt): up to `--` or the first word that is not an
//! option; an option that takes a value takes the next word. A word read as an unknown option is
//! an error, as OpenSSH's. Every call is logged as one line: `ssh|ssh-add ARGS (host HOST)`.
//!
//! As ssh:
//! - `-G HOST`: prints a reading (`hostname`, `user`, `port`); host `broken` fails.
//! - `-N HOST`: a tunnel. Host `fails` says "Host key verification failed." and ends (255);
//!   others listen on a port of their own, log `listening PORT`, and run until ended.
//!
//! As ssh-add (`-l -E sha256`): no `--agent` file: no agent (exit 2); an empty file: no
//! identities (exit 1); else the file's lines.

use std::io::Write as _;
use std::net::TcpListener;
use std::time::Duration;

fn log(file: &str, line: &str) {
    if file.is_empty() {
        return;
    }
    let mut opened = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(file)
        .expect("the log");
    // One write for the whole line: lines of calls at once never interleave.
    opened
        .write_all(format!("{line}\n").as_bytes())
        .expect("logged");
}

fn main() {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let mut role = String::from("ssh");
    let mut log_file = String::new();
    let mut agent: Option<String> = None;
    loop {
        match args.first().map(String::as_str) {
            Some("--as") => {
                role = args.get(1).cloned().unwrap_or_default();
                args.drain(..2);
            }
            Some("--log") => {
                log_file = args.get(1).cloned().unwrap_or_default();
                args.drain(..2);
            }
            Some("--agent") => {
                agent = args.get(1).cloned();
                args.drain(..2);
            }
            _ => break,
        }
    }
    let (flags, at) = options(&role, &args, &log_file);
    let host = args.get(at).cloned().unwrap_or_default();
    log(
        &log_file,
        &format!("{role} {} (host {host})", args.join(" ")),
    );
    act(&role, &flags, &host, agent.as_deref(), &log_file);
}

/// The options as OpenSSH's getopt reads them, and where the first word after them is.
fn options(role: &str, args: &[String], log_file: &str) -> (Vec<String>, usize) {
    // OpenSSH's options: those that take a value, and those that do not.
    let (with_value, alone) = if role == "ssh" {
        ("BbcDEeFIiJLlmOoPpQRSWw", "46AaCfGgKkMNnqsTtVvXxYy")
    } else {
        ("Eest", "cDdKLlqvXx")
    };
    let mut flags: Vec<String> = Vec::new();
    let mut at = 0;
    while at < args.len() {
        let word = &args[at];
        if word == "--" {
            at += 1;
            break;
        }
        let Some(letters) = word.strip_prefix('-').filter(|rest| !rest.is_empty()) else {
            break;
        };
        let mut chars = letters.chars();
        while let Some(letter) = chars.next() {
            if with_value.contains(letter) {
                let rest: String = chars.collect();
                let value = if rest.is_empty() {
                    at += 1;
                    args.get(at).cloned().unwrap_or_default()
                } else {
                    rest
                };
                flags.push(format!("-{letter}{value}"));
                break;
            } else if alone.contains(letter) {
                flags.push(format!("-{letter}"));
            } else {
                log(
                    log_file,
                    &format!("{role} {} (unknown option -{letter})", args.join(" ")),
                );
                eprintln!("{role}: illegal option -- {letter}");
                std::process::exit(255);
            }
        }
        at += 1;
    }
    (flags, at)
}

fn act(role: &str, flags: &[String], host: &str, agent: Option<&str>, log_file: &str) {
    if role == "ssh-add" {
        match agent.map(std::fs::read_to_string) {
            None | Some(Err(_)) => {
                eprintln!("Error connecting to agent: No such file or directory");
                std::process::exit(2);
            }
            Some(Ok(text)) if text.trim().is_empty() => {
                println!("The agent has no identities.");
                std::process::exit(1);
            }
            Some(Ok(text)) => print!("{text}"),
        }
        return;
    }
    if flags.iter().any(|flag| flag == "-G") {
        if host == "broken" {
            eprintln!("ssh: cannot read the config");
            std::process::exit(255);
        }
        println!("host {host}\nhostname {host}.example\nuser made-up\nport 22");
        return;
    }
    if flags.iter().any(|flag| flag == "-N") {
        if host == "fails" {
            eprintln!("Host key verification failed.");
            std::process::exit(255);
        }
        let listener = TcpListener::bind("127.0.0.1:0").expect("a port");
        let port = listener.local_addr().expect("its address").port();
        log(log_file, &format!("listening {port} for {host}"));
        std::thread::spawn(move || for _ in listener.incoming() {});
        loop {
            std::thread::sleep(Duration::from_secs(1));
        }
    }
    eprintln!("fake ssh: nothing to do");
    std::process::exit(255);
}
