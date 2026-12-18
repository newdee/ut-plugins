//! UnifyTerm's Tailscale plugin: the machines of your tailnet as a table (online or offline, how
//! each is reached, its address, its owner), a note when one goes online or offline, and ping,
//! SSH in a tab and its page in the admin console. Read with `tailscale status --json`.
//!
//! In a window's run the status is read every `refresh_seconds` in the background, the rows are
//! answered from the last read, and UnifyTerm is told when they changed. A machine is told
//! online or offline once two reads in a row agree. In a run for agents (`ut mcp`) the status is
//! read when asked, at most every `refresh_seconds`.

mod status;
mod words;

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use anyhow::{Result, bail};
use serde_json::{Value, json};
use ut_plugin_kit::command::Program;
use ut_plugin_kit::rpc::{self, ASKED_WITHIN, Hello, Peer, Refusal, StartedFor};
use ut_plugin_kit::text::{one_line, shortened};

use crate::status::{Filter, Machine, Status, Watch};
use crate::words::Words;

/// The table of machines.
pub const MACHINES: &str = "machines";
const REFRESH_DEFAULT: u64 = 10;
/// How long `tailscale status` may take: it asks the local daemon, which answers at once.
const READ_WITHIN: Duration = Duration::from_secs(5);
/// How long a ping may take, and what `tailscale ping` is told to wait.
const PING_WITHIN: Duration = Duration::from_secs(10);
const PING_TIMEOUT: &str = "5s";
/// Where a machine's page is in Tailscale's admin console, by its address.
const ADMIN: &str = "https://login.tailscale.com/admin/machines/";
/// How much of what tailscale printed a refusal quotes.
const SAID_MOST: usize = 300;
/// Where Tailscale puts its command when it is not on PATH.
const KNOWN_PLACES: [&str; 2] = [
    r"C:\Program Files\Tailscale\tailscale.exe",
    "/Applications/Tailscale.app/Contents/MacOS/Tailscale",
];

/// What was read, and what was told.
#[derive(Debug, Default)]
struct Kept {
    /// The last read: when it was made, and what it gave (or why it failed).
    latest: Option<(Instant, std::result::Result<Status, String>)>,
    /// The last read that went with the daemon running: actions find their machines in it
    /// while UnifyTerm keeps showing its rows after a read fails.
    good: Option<Status>,
    watch: Watch,
    /// The line at the top as last said: its text and tone.
    said: Option<(String, &'static str)>,
}

struct Plugin {
    peer: Peer,
    words: &'static Words,
    tailscale: std::result::Result<Program, String>,
    refresh: Duration,
    /// Tell when a machine goes online or offline.
    notify: bool,
    /// Only these machines are told (by name); none: every machine.
    notify_only: Vec<String>,
    /// The command a tab runs to reach a machine, before its name.
    ssh: Vec<String>,
    kept: Mutex<Kept>,
    read: Condvar,
    /// One read at a time.
    reading: Mutex<()>,
    /// A window's run reads in the background.
    watching: AtomicBool,
    /// Wakes the reads in the background (`R`); dropped to end them.
    wake: Mutex<Option<Sender<()>>>,
    hello: Hello,
}

/// The tailscale command: the settings' `tailscale`, else on PATH, else where Tailscale puts it.
fn program_of(setting: Option<&Value>) -> std::result::Result<Program, String> {
    match Program::from_setting(setting, "tailscale", "tailscale") {
        Ok(program) => Ok(program),
        Err(error) => {
            let unset = setting.is_none_or(Value::is_null);
            KNOWN_PLACES
                .iter()
                .map(PathBuf::from)
                .find(|place| unset && place.is_file())
                .map(|program| Program {
                    program,
                    before: Vec::new(),
                })
                .ok_or_else(|| format!("{error:#}"))
        }
    }
}

/// Names from the settings: a name, or a list of them.
fn names_of(setting: Option<&Value>) -> Vec<String> {
    match setting {
        Some(Value::String(one)) => vec![one.clone()],
        Some(Value::Array(many)) => many
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect(),
        _ => Vec::new(),
    }
    .into_iter()
    .map(|name| name.trim().to_owned())
    .filter(|name| !name.is_empty())
    .collect()
}

impl Plugin {
    fn greeted(hello: &Hello, peer: Peer) -> Self {
        let ssh = names_of(hello.settings.get("ssh"));
        Self {
            peer,
            words: Words::of(hello.chinese()),
            tailscale: program_of(hello.settings.get("tailscale")),
            refresh: Duration::from_secs(hello.number("refresh_seconds", REFRESH_DEFAULT, 5, 3600)),
            notify: hello.flag("notify", true),
            notify_only: names_of(hello.settings.get("notify_machines")),
            ssh: if ssh.is_empty() {
                vec!["ssh".to_owned()]
            } else {
                ssh
            },
            kept: Mutex::new(Kept::default()),
            read: Condvar::new(),
            reading: Mutex::new(()),
            watching: AtomicBool::new(false),
            wake: Mutex::new(None),
            hello: hello.clone(),
        }
    }

    /// UnifyTerm draws a line of numbers above a table (0.25).
    fn numbers(&self) -> bool {
        self.hello.host_at_least(0, 25)
    }

    fn kept(&self) -> MutexGuard<'_, Kept> {
        self.kept.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn tailscale(&self) -> Result<&Program> {
        self.tailscale
            .as_ref()
            .map_err(|why| anyhow::anyhow!("{why}"))
    }

    fn manifest_of(&self) -> Value {
        let words = self.words;
        let mut machines = json!({
            "id": MACHINES, "kind": "table", "title": words.machines, "filters": words.filters,
            "details": true, "place": "side",
            "columns": [
                {"id": "name", "title": words.name, "kind": "text", "grow": true},
                {"id": "state", "title": words.state, "kind": "tag"},
                {"id": "os", "title": words.os, "kind": "text"},
                {"id": "address", "title": words.address, "kind": "text"},
                {"id": "connection", "title": words.connection, "kind": "text"},
                {"id": "owner", "title": words.owner, "kind": "text"},
                {"id": "seen", "title": words.last_seen, "kind": "time"}
            ]
        });
        if self.hello.host_at_least(0, 22) {
            // Agents read the rows: names, states, systems, addresses, owners.
            machines["agents"] = json!("read");
        }
        if self.numbers() {
            machines["components"] = json!([
                {"type": "stats"},
                {"type": "table"},
                {"type": "detail"}
            ]);
        }
        json!({
            "protocol": rpc::PROTOCOL,
            "name": "tailscale",
            "title": words.title,
            "version": env!("CARGO_PKG_VERSION"),
            "icon": "TS",
            "accent": "blue",
            "views": [machines],
            "actions": [
                {"id": "ping", "title": words.ping, "key": "p", "on": "item", "views": [MACHINES]},
                {"id": "ssh", "title": words.ssh, "key": "c", "on": "item", "views": [MACHINES]},
                {"id": "web", "title": words.web, "key": "w", "on": "item", "views": [MACHINES]},
                {"id": "refresh", "title": words.refresh, "key": "R", "on": "view", "views": [MACHINES]}
            ]
        })
    }

    /// Reads the status now, keeps it, and tells UnifyTerm what changed: the table, the line at
    /// the top, the machines that went online or offline.
    fn read_now(&self) {
        let _one = self.reading.lock().unwrap_or_else(PoisonError::into_inner);
        let read = self
            .tailscale()
            .and_then(|program| {
                let printed = program.run(&["status", "--json"], None, &[], READ_WITHIN)?;
                if printed.out.trim().is_empty() && !printed.succeeded {
                    bail!("{}", shortened(&one_line(&printed.err), SAID_MOST));
                }
                status::parse(&printed.out)
            })
            .map_err(|why| format!("{why:#}"));
        let words = self.words;
        let (changed, notes, line) = {
            let mut kept = self.kept();
            let shown = |read: &std::result::Result<Status, String>| {
                read.as_ref().map(without_counters).map_err(Clone::clone)
            };
            let changed =
                kept.latest.as_ref().map(|(_, before)| shown(before)) != Some(shown(&read));
            let mut notes = Vec::new();
            let line = match &read {
                Ok(status) if status.running() => {
                    kept.good = Some(status.clone());
                    if self.notify && self.watching.load(Ordering::Relaxed) {
                        let only = &self.notify_only;
                        let went = kept.watch.changes(status, |machine: &Machine| {
                            only.is_empty() || only.iter().any(|name| machine.named(name))
                        });
                        notes = status::notes(&went, words);
                    }
                    let text = if status.tailnet.is_empty() {
                        words.connected.to_owned()
                    } else {
                        format!("{} · {}", words.connected, status.tailnet)
                    };
                    (text, "fine")
                }
                Ok(status) => (status.not_running(words), "wrong"),
                Err(why) => (format!("{}: {why}", words.unreadable), "wrong"),
            };
            let line = (kept.said.as_ref() != Some(&line)).then(|| {
                kept.said = Some(line.clone());
                line
            });
            kept.latest = Some((Instant::now(), read));
            (changed, notes, line)
        };
        self.read.notify_all();
        // The window's run tells the window; one that reads when asked tells nothing.
        if !self.watching.load(Ordering::Relaxed) {
            return;
        }
        if changed {
            self.peer.changed(MACHINES, None);
        }
        if let Some((text, tone)) = line {
            self.peer.status(&text, tone);
        }
        for note in notes {
            self.peer.notify("notify", &note);
        }
    }

    /// The status as known now, for an answer: in a window's run the background's last read
    /// (the first waited for up to `within`); else read now when older than `refresh_seconds`.
    fn now(&self, within: Duration) -> Result<Status> {
        let words = self.words;
        if !self.watching.load(Ordering::Relaxed) {
            let stale = self
                .kept()
                .latest
                .as_ref()
                .is_none_or(|(at, _)| at.elapsed() >= self.refresh);
            if stale {
                self.read_now();
            }
        }
        let kept = self.kept();
        let (kept, _) = self
            .read
            .wait_timeout_while(kept, within, |kept| kept.latest.is_none())
            .unwrap_or_else(PoisonError::into_inner);
        match &kept.latest {
            None => bail!("{}", words.reading),
            Some((_, Err(why))) => bail!("{}: {why}", words.unreadable),
            Some((_, Ok(status))) if !status.running() => bail!("{}", status.not_running(words)),
            Some((_, Ok(status))) => Ok(status.clone()),
        }
    }

    /// A machine an action is for: from the last read that went (UnifyTerm keeps showing its
    /// rows after a read fails), else from a read now.
    fn machine(&self, id: &str) -> Result<Machine> {
        let good = self.kept().good.clone();
        let status = match good {
            Some(status) => status,
            None => self.now(ASKED_WITHIN)?,
        };
        status
            .machine(id)
            .cloned()
            .ok_or_else(|| anyhow::anyhow!("{}: {id}", self.words.no_machine))
    }

    fn rows(&self, params: &Value) -> Result<Value> {
        let view = rpc::text(params, "view")?;
        if view != MACHINES {
            bail!("no table {view:?}");
        }
        let filter = Filter::named(params.get("filter").and_then(Value::as_str), self.words);
        let query = params
            .get("query")
            .and_then(Value::as_str)
            .map(|query| query.trim().to_lowercase())
            .filter(|query| !query.is_empty());
        let status = self.now(ASKED_WITHIN)?;
        let now = chrono::Utc::now().timestamp_millis();
        Ok(json!({
            "rows": status::rows(&status, filter, query.as_deref(), now, self.words),
            "counts": status::counts(&status, query.as_deref(), self.words)
        }))
    }

    fn row(&self, params: &Value) -> Result<Value> {
        let view = rpc::text(params, "view")?;
        if view != MACHINES {
            bail!("no table {view:?}");
        }
        let id = rpc::text(params, "id")?;
        let status = self.now(ASKED_WITHIN)?;
        let Some(machine) = status.machine(id) else {
            bail!("{}: {id}", self.words.no_machine);
        };
        let now = chrono::Utc::now().timestamp_millis();
        Ok(status::details(machine, now, self.words))
    }

    fn stats(&self, params: &Value) -> Result<Value> {
        let view = rpc::text(params, "view")?;
        if view != MACHINES {
            bail!("no numbers for {view:?}");
        }
        let status = self.now(ASKED_WITHIN)?;
        let now = chrono::Utc::now().timestamp_millis();
        Ok(status::stats(&status, now, self.words))
    }

    fn act(&self, params: &Value) -> Result<Value> {
        let words = self.words;
        let action = rpc::text(params, "action")?;
        if action == "refresh" {
            if let Some(wake) = self
                .wake
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .as_ref()
            {
                let _ = wake.send(());
            } else {
                // A run with no reads in the background: the next answer reads.
                self.kept().latest = None;
            }
            return Ok(json!({"note": words.refreshing}));
        }
        let id = rpc::text(params, "item")?;
        let machine = self.machine(id)?;
        match action {
            "ping" => {
                let Some(address) = machine.address() else {
                    bail!("{}", words.no_address);
                };
                let printed = self.tailscale()?.run(
                    // One pong is an answer, through a relay too (by default tailscale fails
                    // when no direct path was made).
                    &[
                        "ping",
                        "--c",
                        "1",
                        "--timeout",
                        PING_TIMEOUT,
                        "--until-direct=false",
                        // The address is the tailnet's word: after `--`, never read as an option.
                        "--",
                        address,
                    ],
                    None,
                    &[],
                    PING_WITHIN,
                )?;
                let said = last_line(&printed.out)
                    .or_else(|| last_line(&printed.err))
                    .unwrap_or_default();
                if printed.succeeded {
                    Ok(json!({"note": format!("{}: {said}", machine.name)}))
                } else {
                    bail!("{} ({}): {said}", words.no_answer, machine.name)
                }
            }
            "ssh" => {
                let Some(host) = machine.host() else {
                    bail!("{}", words.no_address);
                };
                // The name is the tailnet's word: after `--`, never read as an option.
                let mut command = self.ssh.clone();
                command.extend(["--".to_owned(), host.to_owned()]);
                Ok(json!({"tab": {"title": machine.name, "command": command}}))
            }
            "web" => {
                let Some(address) = machine.ips.first() else {
                    bail!("{}", words.no_address);
                };
                self.peer.open(&format!("{ADMIN}{address}"), ASKED_WITHIN)?;
                Ok(json!({"note": words.opened}))
            }
            other => bail!("no action {other:?}"),
        }
    }

    /// Reads in the background until the run ends: every `refresh_seconds`, and when woken (many
    /// wakes during a read make one read more).
    fn watch(&self, woken: &Receiver<()>) {
        loop {
            self.read_now();
            if !rpc::rest(woken, self.refresh) {
                return;
            }
        }
    }
}

/// The status as the table shows it: the traffic counts, which move with every read, left out,
/// so UnifyTerm is told only when something it shows changed.
fn without_counters(status: &Status) -> Status {
    let mut shown = status.clone();
    for machine in &mut shown.machines {
        machine.received = 0;
        machine.sent = 0;
    }
    shown
}

fn last_line(text: &str) -> Option<String> {
    text.lines()
        .map(str::trim)
        .rfind(|line| !line.is_empty())
        .map(|line| shortened(&one_line(line), SAID_MOST))
}

impl rpc::Plugin for Plugin {
    fn manifest(&self) -> Value {
        self.manifest_of()
    }

    fn answer(&self, method: &str, params: &Value) -> std::result::Result<Value, Refusal> {
        match method {
            "rows/list" => Ok(self.rows(params)?),
            "row/get" => Ok(self.row(params)?),
            "stats/get" if self.numbers() => Ok(self.stats(params)?),
            "action/run" => Ok(self.act(params)?),
            other => Err(Refusal::no_method(other)),
        }
    }

    /// For the web page: the status read when asked, nothing told, no notes.
    fn knows_web(&self) -> bool {
        true
    }

    fn start(self: Arc<Self>) {
        if self.hello.started_for != StartedFor::Window {
            return;
        }
        self.watching.store(true, Ordering::Relaxed);
        let (wake, woken) = std::sync::mpsc::channel();
        *self.wake.lock().unwrap_or_else(PoisonError::into_inner) = Some(wake);
        std::thread::spawn(move || self.watch(&woken));
    }

    fn stop(&self) {
        self.wake
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
    }
}

fn main() {
    rpc::serve("unifyterm-tailscale", Plugin::greeted)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_from_the_settings() {
        assert_eq!(names_of(Some(&json!(" birch "))), ["birch"]);
        assert_eq!(names_of(Some(&json!(["a", "", 5, " b "]))), ["a", "b"]);
        assert!(names_of(Some(&json!(true))).is_empty(), "not names");
        assert!(names_of(None).is_empty(), "none");
    }

    #[test]
    fn the_last_line_said() {
        assert_eq!(last_line("one\n\ntwo  \n\n").as_deref(), Some("two"));
        assert_eq!(last_line(" \n"), None);
    }

    #[test]
    fn the_traffic_alone_is_no_change() {
        let machine = Machine {
            id: "n1".into(),
            received: 5,
            ..Machine::default()
        };
        let a = Status {
            machines: vec![machine.clone()],
            ..Status::default()
        };
        let b = Status {
            machines: vec![Machine {
                received: 9,
                ..machine
            }],
            ..Status::default()
        };
        assert_eq!(without_counters(&a), without_counters(&b));
    }
}
