//! UnifyTerm's SSH plugin: the hosts of the person's `~/.ssh/config` (and the files it includes),
//! grouped by file; whether each answers (a TCP connection and the server's banner, no login);
//! connections in UnifyTerm tabs running the system's `ssh`; the tunnels the config declares,
//! started and stopped by the person; and the public keys with which the agent holds. Agents read
//! the hosts and the tunnels. The person's SSH files are never written, and a private key file is
//! never opened.
//!
//! The design: `docs/design-ssh.md`.

mod config;
mod keys;
mod probe;
mod tools;
mod tunnels;
mod words;

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use anyhow::{Context as _, Result, bail};
use serde_json::{Value, json};
use ut_plugin_kit::command::Program;
use ut_plugin_kit::kept::Kept as KeptFile;
use ut_plugin_kit::rpc::{self, Hello, Peer, Refusal, StartedFor};
use ut_plugin_kit::text::{one_line, shortened};

use crate::config::{Config, Host};
use crate::keys::{Agent, Key};
use crate::probe::{Probe, Reach};
use crate::tunnels::{State, Tunnels};
use crate::words::Words;

pub const HOSTS: &str = "hosts";
pub const TUNNELS: &str = "tunnels";
pub const KEYS: &str = "keys";
/// How often a window's run reads the config and the keys again.
const LOOK_EVERY: Duration = Duration::from_secs(10);
const PROBE_DEFAULT: u64 = 5;
const PROBES_AT_ONCE: usize = 8;
/// How long `ssh -G` and `ssh-add -l` may take.
const ASK_WITHIN: Duration = Duration::from_secs(5);
pub const PROBES_FILE: &str = "probes.json";
pub const TUNNELS_FILE: &str = "tunnels.json";
/// What parts of a row's id are put between.
const SEP: char = '\u{1f}';
/// What `ssh -G` shows is cut to this many lines.
const READING_MOST: usize = 400;
/// What a line from others is cut to.
const SAID_MOST: usize = 300;

/// What was read of the person's SSH files.
#[derive(Debug, Default)]
pub struct Read {
    pub config: Config,
    pub keys: Vec<Key>,
    pub agent: Option<Agent>,
}

pub struct Plugin {
    peer: Peer,
    pub words: &'static Words,
    hello: Hello,
    /// The plugin's own folder.
    folder: Option<PathBuf>,
    /// The person's SSH folder, their home, and whether the folder was named in the settings
    /// (then `ssh` is told its config with `-F`).
    ssh_folder: PathBuf,
    home: PathBuf,
    named_folder: bool,
    ssh: std::result::Result<Program, String>,
    ssh_add: std::result::Result<Program, String>,
    step: Duration,
    read: Mutex<Option<Arc<Read>>>,
    /// What probes found, kept in the folder and shared with the other runs.
    probes: KeptFile<BTreeMap<String, Probe>>,
    probing: Mutex<BTreeSet<String>>,
    tunnels: Arc<Tunnels>,
    /// Held while the tunnels are looked at and written: the timer, each tunnel's thread and the
    /// person's start and stop write `tunnels.json`, and the latest look is written last.
    saving: Mutex<()>,
    /// The line at the top as last said.
    said: Mutex<Option<(String, &'static str)>>,
    wake: Mutex<Option<Sender<()>>>,
}

/// The person's home: `USERPROFILE` on Windows, `HOME` elsewhere (either when the other is not
/// set).
fn home() -> PathBuf {
    let order: [&str; 2] = if cfg!(windows) {
        ["USERPROFILE", "HOME"]
    } else {
        ["HOME", "USERPROFILE"]
    };
    order
        .iter()
        .find_map(|name| std::env::var_os(name).filter(|value| !value.is_empty()))
        .map(PathBuf::from)
        .unwrap_or_default()
}

/// A path as written in the config: `~` is the home, a relative one is under the SSH folder.
pub fn expanded(path: &str, home: &Path, folder: &Path) -> PathBuf {
    let path = path.trim();
    if path == "~" {
        return home.to_path_buf();
    }
    if let Some(rest) = path.strip_prefix("~/").or_else(|| path.strip_prefix("~\\")) {
        return home.join(rest);
    }
    let given = Path::new(path);
    if given.is_absolute() {
        given.to_path_buf()
    } else {
        folder.join(given)
    }
}

/// Two paths name the same file: compared as written, with either slash, in any case on Windows.
fn same_file(a: &Path, b: &Path) -> bool {
    let shown = |path: &Path| {
        let text = path.to_string_lossy().replace('\\', "/");
        if cfg!(windows) {
            text.to_lowercase()
        } else {
            text
        }
    };
    shown(a) == shown(b)
}

/// A host reached through another (`ProxyJump`, `ProxyCommand`): its own address says nothing of
/// whether it answers.
pub fn indirect(host: &Host) -> bool {
    host.jump.is_some()
        || host
            .settings
            .iter()
            .any(|(key, value)| key == "proxycommand" && !value.eq_ignore_ascii_case("none"))
}

/// What a probe of `host` is of: its name and port as connected to.
pub fn probe_address(host: &Host) -> String {
    format!("{}:{}", host.hostname, host.port)
}

/// The probe kept for `host`, when it is of the host as the config says it now.
pub fn probe_of<'a>(probes: &'a BTreeMap<String, Probe>, host: &Host) -> Option<&'a Probe> {
    probes
        .get(&host.alias)
        .filter(|probe| probe.address == probe_address(host))
}

/// Which filters a host is in: all, reachable, unreachable, not probed.
pub fn classes(probe: Option<&Probe>) -> [bool; 4] {
    match probe.map(|probe| &probe.reach) {
        None | Some(Reach::Indirect) => [true, false, false, true],
        Some(reach) if reach.reachable() => [true, true, false, false],
        Some(_) => [true, false, true, false],
    }
}

/// A probe's word for the table.
pub fn reach_word(reach: &Reach, words: &Words) -> String {
    match reach {
        Reach::Ssh { software } => software.clone(),
        Reach::NotSsh { said } => format!("{}: {said}", words.not_ssh),
        Reach::Refused => words.refused.to_owned(),
        Reach::NoAnswer => words.no_answer.to_owned(),
        Reach::NoName { .. } => words.no_name.to_owned(),
        Reach::Indirect => words.indirect.to_owned(),
        Reach::Failed { reason } => reason.clone(),
    }
}

pub fn when_text(at: i64) -> String {
    chrono::DateTime::from_timestamp_millis(at)
        .map(|at| {
            at.with_timezone(&chrono::Local)
                .format("%Y-%m-%d %H:%M:%S")
                .to_string()
        })
        .unwrap_or_default()
}

fn tag(text: &str, color: Option<&str>) -> Value {
    let mut tag = json!({"text": text});
    if let Some(color) = color {
        tag["color"] = json!(color);
    }
    tag
}

impl Plugin {
    fn greeted(hello: &Hello, peer: Peer) -> Self {
        let home = home();
        let named = hello
            .settings
            .get("folder")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|folder| !folder.is_empty());
        let ssh_folder = named.map_or_else(
            || home.join(".ssh"),
            |folder| expanded(folder, &home, &home),
        );
        let folder = hello.data_dir.clone();
        let probes = KeptFile::new(folder.as_ref().map(|dir| dir.join(PROBES_FILE)));
        Self {
            peer,
            words: Words::of(hello.chinese()),
            folder,
            ssh_folder,
            home,
            named_folder: named.is_some(),
            ssh: Program::from_setting(hello.settings.get("ssh"), "ssh", "ssh")
                .map_err(|error| format!("{error:#}")),
            ssh_add: Program::from_setting(hello.settings.get("ssh_add"), "ssh_add", "ssh-add")
                .map_err(|error| format!("{error:#}")),
            step: Duration::from_secs(hello.number("probe_seconds", PROBE_DEFAULT, 1, 30)),
            read: Mutex::new(None),
            probes,
            probing: Mutex::new(BTreeSet::new()),
            tunnels: Arc::new(Tunnels::default()),
            saving: Mutex::new(()),
            said: Mutex::new(None),
            wake: Mutex::new(None),
            hello: hello.clone(),
        }
    }

    pub fn for_tools(&self) -> bool {
        self.hello.started_for == StartedFor::Tools
    }

    /// The window's run tells the window; every other run (agents, the web page) tells nothing.
    fn watches(&self) -> bool {
        !self.hello.reads_when_asked()
    }

    /// The tunnels and their states: the window's run's own; another run's, as the window's run
    /// last wrote them (none when no window wrote them lately).
    fn tunnel_states(&self) -> BTreeMap<String, tunnels::Tunnel> {
        if self.hello.owns_window() {
            return self.tunnels.states().clone();
        }
        let kept: tunnels::Kept = self
            .folder
            .as_ref()
            .map(|dir| ut_plugin_kit::state::load(&dir.join(TUNNELS_FILE)))
            .unwrap_or_default();
        if chrono::Utc::now().timestamp_millis() - kept.written < tools::KEPT_FOR_MS {
            kept.tunnels
        } else {
            BTreeMap::new()
        }
    }

    fn probing(&self) -> MutexGuard<'_, BTreeSet<String>> {
        self.probing.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn config_file(&self) -> PathBuf {
        self.ssh_folder.join("config")
    }

    /// What `ssh` is told before the host: the config, when the settings name the folder.
    fn before(&self) -> Vec<String> {
        if self.named_folder {
            vec!["-F".to_owned(), self.config_file().display().to_string()]
        } else {
            Vec::new()
        }
    }

    fn ssh(&self) -> Result<&Program> {
        self.ssh.as_ref().map_err(|why| anyhow::anyhow!("{why}"))
    }

    /// Reads the config (and, with `keys`, the keys and the agent) now.
    fn read_now(&self, keys: bool) -> Read {
        let config = config::read(&self.config_file(), &self.home);
        let (keys, agent) = if keys {
            let agent = match &self.ssh_add {
                Ok(program) => keys::agent(program, ASK_WITHIN),
                Err(why) => Agent::Absent(why.clone()),
            };
            (keys::listed(&self.ssh_folder), Some(agent))
        } else {
            (Vec::new(), None)
        };
        Read {
            config,
            keys,
            agent,
        }
    }

    /// What is known now: a window's run's last read; else read now.
    pub fn current(&self) -> Arc<Read> {
        if let Some(read) = self
            .read
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
        {
            return read;
        }
        Arc::new(self.read_now(!self.for_tools()))
    }

    /// What the probes found, as the newest file has it (any run's probes).
    pub fn kept_probes(&self) -> BTreeMap<String, Probe> {
        self.probes.get()
    }

    /// A window's run reads again, and tells UnifyTerm what changed.
    fn look(&self) {
        let read = Arc::new(self.read_now(true));
        let before = self
            .read
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .replace(Arc::clone(&read));
        let (hosts_changed, keys_changed) = before.as_ref().map_or((true, true), |before| {
            (
                before.config.hosts != read.config.hosts,
                before.keys != read.keys || before.agent != read.agent,
            )
        });
        if hosts_changed {
            self.peer.changed(HOSTS, None);
            self.peer.changed(TUNNELS, None);
        }
        if keys_changed {
            self.peer.changed(KEYS, None);
            self.peer.changed(HOSTS, None);
        }
        self.say(&read.config);
        self.save_tunnels();
    }

    /// The line at the top: how many hosts from which file, and what could not be read.
    fn say(&self, config: &Config) {
        let words = self.words;
        let file = self.config_file();
        let line = if config.files.is_empty() {
            let why = config.problems.first().cloned().unwrap_or_default();
            (
                format!(
                    "{}: {}",
                    words.no_config,
                    shortened(&one_line(&why), SAID_MOST)
                ),
                "wrong",
            )
        } else {
            let mut text = format!(
                "{} {} {}",
                config.hosts.len(),
                words.read_line,
                file.display()
            );
            if config.cut {
                let _ = write!(text, " ({})", words.cut);
            }
            if let Some(problem) = config.problems.first() {
                let _ = write!(
                    text,
                    " · {}: {}",
                    words.problems,
                    shortened(&one_line(problem), SAID_MOST)
                );
                (text, "wrong")
            } else {
                (text, "fine")
            }
        };
        let mut said = self.said.lock().unwrap_or_else(PoisonError::into_inner);
        if said.as_ref() != Some(&line) {
            self.peer.status(&line.0, line.1);
            *said = Some(line);
        }
    }

    pub fn folder_path(&self) -> Option<&PathBuf> {
        self.folder.as_ref()
    }

    pub fn tunnels_kept(&self) -> tunnels::Kept {
        self.tunnels.kept()
    }

    /// Writes `tunnels.json` for the runs for agents. Only the window's run owns tunnels and writes
    /// it: a run for agents (which UnifyTerm stops too) never does, here where it is written.
    fn save_tunnels(&self) {
        if !self.hello.owns_window() {
            return;
        }
        if let Some(dir) = &self.folder {
            let _saving = self.saving.lock().unwrap_or_else(PoisonError::into_inner);
            let _ = ut_plugin_kit::state::save(&dir.join(TUNNELS_FILE), &self.tunnels.kept());
        }
    }

    fn manifest_of(&self) -> Value {
        let words = self.words;
        let mut hosts = json!({
            "id": HOSTS, "kind": "table", "title": words.hosts, "filters": words.filters,
            "details": true,
            "columns": [
                {"id": "name", "title": words.name, "kind": "text", "grow": true},
                {"id": "address", "title": words.address, "kind": "text"},
                {"id": "via", "title": words.via, "kind": "text"},
                {"id": "reach", "title": words.reach, "kind": "tag"},
                {"id": "probed", "title": words.probed, "kind": "time"}
            ]
        });
        if self.hello.host_at_least(0, 25) {
            hosts["components"] = json!([
                {"type": "stats"},
                {"type": "table", "tree": true},
                {"type": "detail"}
            ]);
        }
        let tunnels = json!({
            "id": TUNNELS, "kind": "table", "title": words.tunnels, "details": true,
            "columns": [
                {"id": "name", "title": words.name, "kind": "text", "grow": true},
                {"id": "forwards", "title": words.forwards, "kind": "text"},
                {"id": "state", "title": words.state, "kind": "tag"},
                {"id": "since", "title": words.since, "kind": "time"}
            ]
        });
        let keys = json!({
            "id": KEYS, "kind": "table", "title": words.keys, "details": true,
            "columns": [
                {"id": "name", "title": words.name, "kind": "text", "grow": true},
                {"id": "kind", "title": words.kind, "kind": "text"},
                {"id": "bits", "title": words.bits, "kind": "number"},
                {"id": "fingerprint", "title": words.fingerprint, "kind": "text"},
                {"id": "comment", "title": words.comment, "kind": "text"},
                {"id": "agent", "title": words.in_agent, "kind": "tag"},
                {"id": "hosts", "title": words.used_by, "kind": "text"}
            ]
        });
        json!({
            "protocol": rpc::PROTOCOL,
            "name": "ssh",
            "title": words.title,
            "version": env!("CARGO_PKG_VERSION"),
            "icon": "SH",
            "accent": "green",
            "views": [hosts, tunnels, keys],
            "actions": [
                {"id": "connect", "title": words.connect, "key": "c", "on": "item", "views": [HOSTS]},
                {"id": "probe", "title": words.probe, "key": "p", "on": "item", "many": true, "views": [HOSTS]},
                {"id": "probe_all", "title": words.probe_all, "key": "P", "on": "view", "views": [HOSTS]},
                {"id": "quick", "title": words.quick, "key": "C", "on": "view", "views": [HOSTS],
                 "input": {"form": {"title": words.quick_title, "submit": words.quick_submit, "fields": [
                     {"id": "host", "label": words.quick_field, "kind": "text", "required": true, "hint": words.quick_hint}
                 ]}}},
                {"id": "start", "title": words.start, "key": "u", "on": "item", "views": [TUNNELS]},
                {"id": "stop", "title": words.stop, "key": "x", "on": "item", "views": [TUNNELS]},
                {"id": "refresh", "title": words.refresh, "key": "R", "on": "view", "views": [HOSTS, TUNNELS, KEYS]}
            ],
            "tools": tools::offered()
        })
    }

    // ---- The tables ----

    fn rows(&self, params: &Value) -> Result<Value> {
        match rpc::text(params, "view")? {
            HOSTS => Ok(self.host_rows(params)),
            TUNNELS => Ok(self.tunnel_rows()),
            KEYS => Ok(self.key_rows()),
            view => bail!("no table {view:?}"),
        }
    }

    fn host_rows(&self, params: &Value) -> Value {
        let words = self.words;
        let filter = params
            .get("filter")
            .and_then(Value::as_str)
            .and_then(|filter| words.filters.iter().position(|name| *name == filter))
            .unwrap_or(0);
        let query = params
            .get("query")
            .and_then(Value::as_str)
            .map(|query| query.trim().to_lowercase())
            .filter(|query| !query.is_empty());
        let read = self.current();
        let probes = self.kept_probes();
        let probing = self.probing().clone();
        let tree = self.hello.host_at_least(0, 25);
        let mut rows = Vec::new();
        let mut counts = [0_usize; 4];
        let mut groups: Vec<(&str, Vec<Value>)> = Vec::new();
        for host in &read.config.hosts {
            if !query.as_ref().is_none_or(|query| found_by(host, query)) {
                continue;
            }
            let probe = probe_of(&probes, host);
            let classes = classes(probe);
            for (count, on) in counts.iter_mut().zip(classes) {
                *count += usize::from(on);
            }
            if !classes[filter] {
                continue;
            }
            let row = self.host_row(host, probe, probing.contains(&host.alias));
            match groups.iter_mut().find(|(group, _)| *group == host.group) {
                Some((_, rows)) => rows.push(row),
                None => groups.push((&host.group, vec![row])),
            }
        }
        for (group, hosts) in groups {
            if tree {
                let id = format!("g{SEP}{group}");
                rows.push(json!({"id": id, "cells": {"name": group}}));
                for mut row in hosts {
                    row["parent"] = json!(id);
                    rows.push(row);
                }
            } else {
                rows.extend(hosts);
            }
        }
        let counts: serde_json::Map<String, Value> = words
            .filters
            .iter()
            .zip(counts)
            .map(|(name, count)| ((*name).to_owned(), json!(count)))
            .collect();
        json!({"rows": rows, "counts": counts})
    }

    fn host_row(&self, host: &Host, probe: Option<&Probe>, probing: bool) -> Value {
        let words = self.words;
        let mut cells = json!({
            "name": host.alias,
            "address": host.address(),
            "via": host.jump.clone().unwrap_or_default(),
        });
        if probing {
            cells["reach"] = tag(words.probing, Some("yellow"));
        } else if indirect(host) {
            cells["reach"] = tag(words.indirect, None);
        } else if let Some(probe) = probe {
            let color = if probe.reach.reachable() {
                "green"
            } else {
                "red"
            };
            cells["reach"] = tag(&reach_word(&probe.reach, words), Some(color));
        }
        if let Some(probe) = probe {
            cells["probed"] = json!(probe.at);
        }
        json!({"id": format!("h{SEP}{}", host.alias), "cells": cells})
    }

    fn tunnel_rows(&self) -> Value {
        let read = self.current();
        let states = self.tunnel_states();
        let mut rows = Vec::new();
        let mut shown = BTreeSet::new();
        for host in read
            .config
            .hosts
            .iter()
            .filter(|host| !host.forwards.is_empty())
        {
            shown.insert(host.alias.clone());
            rows.push(self.tunnel_row(&host.alias, &forwards_of(host), states.get(&host.alias)));
        }
        // One running for a host since gone from the config is still shown: it can be stopped.
        for (alias, tunnel) in &states {
            let running = if self.hello.owns_window() {
                self.tunnels.running(alias)
            } else {
                matches!(tunnel.state, State::Starting | State::Running)
            };
            if !shown.contains(alias) && running {
                rows.push(self.tunnel_row(alias, "", Some(tunnel)));
            }
        }
        json!({"rows": rows})
    }

    fn tunnel_row(&self, alias: &str, forwards: &str, tunnel: Option<&tunnels::Tunnel>) -> Value {
        let words = self.words;
        let mut cells = json!({"name": alias, "forwards": forwards});
        let (text, color) = match tunnel.map(|tunnel| &tunnel.state) {
            None | Some(State::Stopped) => (words.stopped.to_owned(), None),
            Some(State::Starting) => (words.starting.to_owned(), Some("yellow")),
            Some(State::Running) => (words.running.to_owned(), Some("green")),
            Some(State::Ended { said }) if said.is_empty() => (words.ended.to_owned(), Some("red")),
            Some(State::Ended { said }) => (format!("{}: {said}", words.ended), Some("red")),
        };
        cells["state"] = tag(&text, color);
        if let Some(tunnel) = tunnel {
            cells["since"] = json!(tunnel.since);
        }
        json!({"id": alias, "cells": cells})
    }

    fn key_rows(&self) -> Value {
        let words = self.words;
        let read = self.current();
        let rows: Vec<Value> = read
            .keys
            .iter()
            .map(|key| {
                let name = key
                    .file
                    .file_name()
                    .map(|name| name.to_string_lossy().into_owned())
                    .unwrap_or_default();
                let held = match &read.agent {
                    Some(Agent::Holds(held)) if held.contains(&key.fingerprint) => {
                        tag(words.yes, Some("green"))
                    }
                    Some(Agent::Holds(_)) => tag(words.no, None),
                    _ => tag(words.agent_absent, None),
                };
                let mut cells = json!({
                    "name": name,
                    "kind": key.kind,
                    "fingerprint": key.fingerprint,
                    "comment": key.comment,
                    "agent": held,
                    "hosts": self.hosts_naming(&read.config, key).join(", "),
                });
                if let Some(bits) = key.bits {
                    cells["bits"] = json!(bits);
                }
                json!({"id": name, "cells": cells})
            })
            .collect();
        json!({"rows": rows})
    }

    /// The hosts whose `IdentityFile` is `key`'s private half.
    fn hosts_naming(&self, config: &Config, key: &Key) -> Vec<String> {
        let private = key.private();
        config
            .hosts
            .iter()
            .filter(|host| {
                host.identity_files
                    .iter()
                    .any(|file| same_file(&expanded(file, &self.home, &self.ssh_folder), &private))
            })
            .map(|host| host.alias.clone())
            .collect()
    }

    fn stats(&self, params: &Value) -> Result<Value> {
        let words = self.words;
        if rpc::text(params, "view")? != HOSTS {
            bail!("no numbers for this view");
        }
        let read = self.current();
        let probes = self.kept_probes();
        let mut reachable = 0;
        let mut unreachable = 0;
        for host in &read.config.hosts {
            let classes = classes(probe_of(&probes, host));
            reachable += usize::from(classes[1]);
            unreachable += usize::from(classes[2]);
        }
        let running = self
            .tunnels
            .states()
            .values()
            .filter(|tunnel| tunnel.state == State::Running)
            .count();
        let held = match &read.agent {
            Some(Agent::Holds(held)) => held.len(),
            _ => 0,
        };
        let toned = |label: &str, value: usize, tone: &str| {
            let mut stat = json!({"label": label, "value": value, "kind": "number"});
            if value > 0 {
                stat["tone"] = json!(tone);
            }
            stat
        };
        Ok(json!({"stats": [
            {"label": words.hosts_count, "value": read.config.hosts.len(), "kind": "number"},
            toned(words.reachable_count, reachable, "green"),
            toned(words.unreachable_count, unreachable, "red"),
            toned(words.running_count, running, "green"),
            {"label": words.agent_count, "value": held, "kind": "number"}
        ]}))
    }

    // ---- Details ----

    fn row(&self, params: &Value) -> Result<Value> {
        let view = rpc::text(params, "view")?;
        let id = rpc::text(params, "id")?;
        let read = self.current();
        match view {
            HOSTS => match id.split_once(SEP) {
                Some(("g", group)) => Ok(self.group_details(&read.config, group)),
                Some(("h", alias)) => {
                    let host = find_host(&read.config, alias).context(self.words.no_host)?;
                    Ok(self.host_details(&read, host))
                }
                _ => bail!("{}", self.words.no_host),
            },
            TUNNELS => Ok(self.tunnel_details(&read.config, id)),
            KEYS => {
                let key = read
                    .keys
                    .iter()
                    .find(|key| {
                        key.file
                            .file_name()
                            .is_some_and(|name| name.to_string_lossy() == id)
                    })
                    .context(self.words.no_host)?;
                Ok(self.key_details(&read, key))
            }
            view => bail!("no table {view:?}"),
        }
    }

    fn group_details(&self, config: &Config, group: &str) -> Value {
        let words = self.words;
        let hosts: Vec<&Host> = config
            .hosts
            .iter()
            .filter(|host| host.group == group)
            .collect();
        // Files of the same name in different folders make one group: each is named.
        let mut files: Vec<String> = Vec::new();
        for host in &hosts {
            let file = host.file.display().to_string();
            if !files.contains(&file) {
                files.push(file);
            }
        }
        let file = files.join(", ");
        let names: Vec<&str> = hosts.iter().map(|host| host.alias.as_str()).collect();
        json!({"title": group, "fields": [
            {"label": words.files, "value": file},
            {"label": words.hosts_count, "value": hosts.len().to_string()}
        ], "text": names.join("\n")})
    }

    fn host_details(&self, read: &Read, host: &Host) -> Value {
        let words = self.words;
        let probes = self.kept_probes();
        let held = match &read.agent {
            Some(Agent::Holds(held)) => Some(held),
            _ => None,
        };
        let identity: Vec<String> = host
            .identity_files
            .iter()
            .map(|file| {
                let path = expanded(file, &self.home, &self.ssh_folder);
                let in_agent = read
                    .keys
                    .iter()
                    .find(|key| same_file(&key.private(), &path))
                    .map(|key| held.is_some_and(|held| held.contains(&key.fingerprint)));
                match in_agent {
                    Some(true) => format!("{file} ({}: {})", words.in_agent, words.yes),
                    Some(false) => format!("{file} ({}: {})", words.in_agent, words.no),
                    None => file.clone(),
                }
            })
            .collect();
        let mut fields = vec![
            (words.group, host.group.clone()),
            (words.address, host.address()),
            (words.via, host.jump.clone().unwrap_or_default()),
            (
                words.written_at,
                format!("{}:{}", host.file.display(), host.line),
            ),
            (words.identity_files, identity.join(", ")),
            (words.forwards, forwards_of(host)),
        ];
        if let Some(probe) = probe_of(&probes, host) {
            fields.push((words.reach, reach_word(&probe.reach, words)));
            fields.push((words.probed, when_text(probe.at)));
        }
        let fields: Vec<Value> = fields
            .into_iter()
            .filter(|(_, value)| !value.is_empty())
            .map(|(label, value)| json!({"label": label, "value": value}))
            .collect();
        let mut text = format!("{}\n", words.settings);
        for (key, value) in &host.settings {
            let _ = writeln!(text, "  {key} {value}");
        }
        if read.config.has_match {
            let _ = write!(text, "\n{}\n", words.match_note);
        }
        let _ = write!(text, "\n{}\n", words.openssh_reading);
        match self.openssh_reading(&host.alias) {
            Ok(reading) => text.push_str(&reading),
            Err(why) => {
                let _ = writeln!(text, "  {}: {why:#}", words.no_reading);
            }
        }
        json!({"title": host.alias, "fields": fields, "text": text})
    }

    /// `ssh -G ALIAS`: OpenSSH's own reading of the host, `Match` blocks too.
    fn openssh_reading(&self, alias: &str) -> Result<String> {
        let mut args: Vec<String> = vec!["-G".to_owned()];
        args.extend(self.before());
        args.push("--".to_owned());
        args.push(alias.to_owned());
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        let printed = self.ssh()?.run(&args, None, &[], ASK_WITHIN)?;
        if !printed.succeeded {
            bail!("{}", shortened(&one_line(printed.err.trim()), SAID_MOST));
        }
        let mut text = String::new();
        for line in printed.out.lines().take(READING_MOST) {
            text.push_str("  ");
            text.push_str(&shortened(&one_line(line), SAID_MOST));
            text.push('\n');
        }
        Ok(text)
    }

    fn tunnel_details(&self, config: &Config, alias: &str) -> Value {
        let words = self.words;
        let host = find_host(config, alias);
        let tunnel = self.tunnel_states().get(alias).cloned();
        let row = self.tunnel_row(
            alias,
            &host.map(forwards_of).unwrap_or_default(),
            tunnel.as_ref(),
        );
        let state = row["cells"]["state"]["text"]
            .as_str()
            .unwrap_or_default()
            .to_owned();
        let mut fields = vec![json!({"label": words.state, "value": state})];
        if let Some(host) = host {
            for forward in &host.forwards {
                fields.push(json!({"label": words.forwards, "value": forward.shown()}));
            }
        }
        if let Some(tunnel) = &tunnel {
            fields.push(json!({"label": words.since, "value": when_text(tunnel.since)}));
        }
        json!({"title": alias, "fields": fields, "text": words.batch_note})
    }

    fn key_details(&self, read: &Read, key: &Key) -> Value {
        let words = self.words;
        let held = match &read.agent {
            Some(Agent::Holds(held)) if held.contains(&key.fingerprint) => words.yes.to_owned(),
            Some(Agent::Holds(_)) => words.no.to_owned(),
            Some(Agent::Absent(why)) => format!("{}: {why}", words.agent_absent),
            None => String::new(),
        };
        let fields: Vec<Value> = [
            (words.kind, key.kind.clone()),
            (
                words.bits,
                key.bits.map(|bits| bits.to_string()).unwrap_or_default(),
            ),
            (words.fingerprint, key.fingerprint.clone()),
            (words.comment, key.comment.clone()),
            (words.in_agent, held),
            (words.files, key.file.display().to_string()),
            (
                words.used_by,
                self.hosts_naming(&read.config, key).join(", "),
            ),
        ]
        .into_iter()
        .filter(|(_, value)| !value.is_empty())
        .map(|(label, value)| json!({"label": label, "value": value}))
        .collect();
        let name = key
            .file
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        json!({"title": name, "fields": fields, "text": ""})
    }

    // ---- Actions ----

    fn act(self: &Arc<Self>, params: &Value) -> Result<Value> {
        let words = self.words;
        match rpc::text(params, "action")? {
            "refresh" => {
                if let Some(wake) = self
                    .wake
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .as_ref()
                {
                    let _ = wake.send(());
                }
                Ok(json!({"note": words.refreshing}))
            }
            "connect" => {
                let read = self.current();
                let alias = host_alias(rpc::text(params, "item")?).context(words.no_host)?;
                let host = find_host(&read.config, alias).context(words.no_host)?;
                let command = self.tab_command(Vec::new(), &host.alias)?;
                Ok(json!({"tab": {"title": host.alias, "command": command}}))
            }
            "quick" => {
                let typed = params
                    .pointer("/form/host")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                let (user, host, port) = quick_target(typed).context(words.bad_quick)?;
                let mut options = Vec::new();
                if let Some(port) = port {
                    options.extend(["-p".to_owned(), port.to_string()]);
                }
                if let Some(user) = user {
                    options.extend(["-l".to_owned(), user]);
                }
                let command = self.tab_command(options, &host)?;
                Ok(json!({"tab": {"title": host, "command": command}}))
            }
            "probe" => {
                let hosts = self.hosts_of(params)?;
                if hosts.is_empty() {
                    bail!("{}", words.no_host);
                }
                let count = self.probe_hosts(hosts);
                Ok(json!({"note": format!("{} ({count})", words.probing_one)}))
            }
            "probe_all" => {
                let read = self.current();
                let count = self.probe_hosts(read.config.hosts.clone());
                Ok(json!({"note": format!("{} ({count})", words.probing_all)}))
            }
            // A tunnel lives as long as the run that started it: only the window's run starts
            // and stops one (the web page's run is stopped when its page goes).
            "start" | "stop" if !self.hello.owns_window() => {
                Ok(json!({"note": words.tunnels_in_window}))
            }
            "start" => {
                let alias = rpc::text(params, "item")?;
                let read = self.current();
                let host = find_host(&read.config, alias).context(words.no_host)?;
                if host.forwards.is_empty() {
                    bail!("{}", words.no_forwards);
                }
                if self.tunnels.running(alias) {
                    bail!("{}", words.already_running);
                }
                let plugin = Arc::clone(self);
                self.tunnels
                    .start(self.ssh()?, &self.before(), alias, move || {
                        plugin.peer.changed(TUNNELS, None);
                        plugin.save_tunnels();
                    })?;
                self.save_tunnels();
                self.peer.changed(TUNNELS, None);
                Ok(json!({"note": format!("{}: {alias}", words.starting)}))
            }
            "stop" => {
                let alias = rpc::text(params, "item")?;
                if self.tunnels.stop(alias).is_err() {
                    bail!("{}", words.not_running);
                }
                self.save_tunnels();
                self.peer.changed(TUNNELS, None);
                Ok(json!({"note": format!("{}: {alias}", words.stopped)}))
            }
            other => bail!("no action {other:?}"),
        }
    }

    /// The hosts an action is on: the marked rows, else the row at the cursor; a group's row
    /// stands for its hosts. Each once.
    fn hosts_of(&self, params: &Value) -> Result<Vec<Host>> {
        let read = self.current();
        let mut ids: Vec<&str> = params
            .get("items")
            .and_then(Value::as_array)
            .map(|items| items.iter().filter_map(Value::as_str).collect())
            .unwrap_or_default();
        if ids.is_empty() {
            ids.push(rpc::text(params, "item")?);
        }
        let mut hosts: Vec<Host> = Vec::new();
        for id in ids {
            let found: Vec<&Host> = match id.split_once(SEP) {
                Some(("g", group)) => read
                    .config
                    .hosts
                    .iter()
                    .filter(|host| host.group == group)
                    .collect(),
                Some(("h", alias)) => find_host(&read.config, alias).into_iter().collect(),
                _ => Vec::new(),
            };
            for host in found {
                if hosts.iter().all(|kept| kept.alias != host.alias) {
                    hosts.push(host.clone());
                }
            }
        }
        Ok(hosts)
    }

    /// What a tab runs: `ssh`, the config named by the setting `folder` (`-F`, as every `ssh` the
    /// plugin runs), the options, then the host after `--` (a host is written by someone: never
    /// where it could be read as an option).
    fn tab_command(&self, options: Vec<String>, host: &str) -> Result<Vec<String>> {
        let ssh = self.ssh()?;
        let mut command = vec![ssh.program.display().to_string()];
        command.extend(ssh.before.iter().cloned());
        command.extend(self.before());
        command.extend(options);
        command.push("--".to_owned());
        command.push(host.to_owned());
        Ok(command)
    }

    /// Probes `hosts` (those being probed already are left), `PROBES_AT_ONCE` at a time; how many
    /// were started.
    fn probe_hosts(self: &Arc<Self>, hosts: Vec<Host>) -> usize {
        let queue: VecDeque<Host> = {
            let mut probing = self.probing();
            hosts
                .into_iter()
                .filter(|host| probing.insert(host.alias.clone()))
                .collect()
        };
        let count = queue.len();
        if count == 0 {
            return 0;
        }
        if self.watches() {
            self.peer.changed(HOSTS, None);
        }
        let queue = Arc::new(Mutex::new(queue));
        for _ in 0..PROBES_AT_ONCE.min(count) {
            let plugin = Arc::clone(self);
            let queue = Arc::clone(&queue);
            std::thread::spawn(move || {
                loop {
                    let next = queue
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .pop_front();
                    let Some(host) = next else { return };
                    plugin.probe_and_keep(&host);
                }
            });
        }
        count
    }

    fn probe_and_keep(&self, host: &Host) {
        let reach = if indirect(host) {
            Reach::Indirect
        } else {
            probe::probe(&host.hostname, host.port, self.step)
        };
        let probe = Probe {
            at: chrono::Utc::now().timestamp_millis(),
            address: probe_address(host),
            reach,
        };
        // On the newest file: what another run probed meanwhile stays. A run for agents writes
        // nothing (it is refused every action before this; held here, where it is written, too).
        if self.hello.person_acts() {
            let _ = self
                .probes
                .change(|probes| probes.insert(host.alias.clone(), probe));
        }
        self.probing().remove(&host.alias);
        if self.watches() {
            self.peer
                .changed(HOSTS, Some(&[format!("h{SEP}{}", host.alias)]));
        }
    }
}

/// A host found by a query: its alias, address, jump host or group contain it.
pub fn found_by(host: &Host, query: &str) -> bool {
    [
        host.alias.as_str(),
        &host.address(),
        host.jump.as_deref().unwrap_or_default(),
        &host.group,
    ]
    .iter()
    .any(|text| text.to_lowercase().contains(query))
}

pub fn find_host<'a>(config: &'a Config, alias: &str) -> Option<&'a Host> {
    config.hosts.iter().find(|host| host.alias == alias)
}

fn host_alias(id: &str) -> Option<&str> {
    match id.split_once(SEP) {
        Some(("h", alias)) => Some(alias),
        _ => None,
    }
}

pub fn forwards_of(host: &Host) -> String {
    host.forwards
        .iter()
        .map(config::Forward::shown)
        .collect::<Vec<_>>()
        .join(", ")
}

/// `[user@]host[:port]`, `[v6]:port` too. None when it could be read as an option or holds a
/// space or a control character.
fn quick_target(typed: &str) -> Option<(Option<String>, String, Option<u16>)> {
    let typed = typed.trim();
    if typed.is_empty() || typed.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return None;
    }
    let (user, rest) = match typed.rsplit_once('@') {
        Some((user, rest)) => (Some(user.to_owned()), rest),
        None => (None, typed),
    };
    let (host, port) = if let Some(inner) = rest.strip_prefix('[') {
        let (host, after) = inner.split_once(']')?;
        let port = match after {
            "" => None,
            after => Some(after.strip_prefix(':')?.parse::<u16>().ok()?),
        };
        (host.to_owned(), port)
    } else if rest.matches(':').count() == 1 {
        let (host, port) = rest.split_once(':')?;
        (host.to_owned(), Some(port.parse::<u16>().ok()?))
    } else {
        (rest.to_owned(), None)
    };
    if host.is_empty() || host.starts_with('-') || port == Some(0) {
        return None;
    }
    if user
        .as_deref()
        .is_some_and(|user| user.is_empty() || user.starts_with('-'))
    {
        return None;
    }
    Some((user, host, port))
}

/// The plugin as the protocol's loop holds it: shared with the reading and probing threads.
struct Shared(Arc<Plugin>);

impl rpc::Plugin for Shared {
    fn manifest(&self) -> Value {
        self.0.manifest_of()
    }

    fn answer(&self, method: &str, params: &Value) -> std::result::Result<Value, Refusal> {
        let plugin = &self.0;
        // A run for agents probes nothing and starts nothing. Held here, not left to what
        // UnifyTerm asks of it.
        if !plugin.hello.person_acts() && method == "action/run" {
            return Err(anyhow::anyhow!("a run for agents only reads").into());
        }
        match method {
            "rows/list" => Ok(plugin.rows(params)?),
            "row/get" => Ok(plugin.row(params)?),
            "stats/get" if plugin.hello.host_at_least(0, 25) => Ok(plugin.stats(params)?),
            "action/run" => Ok(plugin.act(params)?),
            "tool/call" => Ok(tools::call(plugin, params)),
            other => Err(Refusal::no_method(other)),
        }
    }

    /// For the web page: hosts and keys read when asked, probes shared, the window's tunnels
    /// shown (started and stopped in the window only), nothing told.
    fn knows_web(&self) -> bool {
        true
    }

    fn start(self: Arc<Self>) {
        let plugin = Arc::clone(&self.0);
        if plugin.hello.started_for != StartedFor::Window {
            return;
        }
        let (wake, woken) = std::sync::mpsc::channel();
        *plugin.wake.lock().unwrap_or_else(PoisonError::into_inner) = Some(wake);
        std::thread::spawn(move || {
            loop {
                plugin.look();
                if !rpc::rest(&woken, LOOK_EVERY) {
                    return;
                }
            }
        });
    }

    fn stop(&self) {
        let plugin = &self.0;
        plugin
            .wake
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        plugin.tunnels.stop_all();
        plugin.save_tunnels();
    }
}

fn main() {
    rpc::serve("ssh", |hello, peer| {
        Shared(Arc::new(Plugin::greeted(hello, peer)))
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quick_targets_are_read_and_options_refused() {
        assert_eq!(
            quick_target("deploy@192.0.2.5:2222"),
            Some((Some("deploy".into()), "192.0.2.5".into(), Some(2222)))
        );
        assert_eq!(quick_target("host"), Some((None, "host".into(), None)));
        assert_eq!(
            quick_target("[2001:db8::1]:22"),
            Some((None, "2001:db8::1".into(), Some(22)))
        );
        assert_eq!(
            quick_target("2001:db8::1"),
            Some((None, "2001:db8::1".into(), None))
        );
        for bad in [
            "",
            "-oProxyCommand=calc",
            "a@-oProxyCommand=x",
            "-l@host",
            "host:0",
            "host:99999",
            "a b",
            "@host",
            "[::1",
        ] {
            assert_eq!(quick_target(bad), None, "{bad}");
        }
    }

    #[test]
    fn paths_in_the_config_are_expanded() {
        let home = Path::new("/home/a");
        let folder = Path::new("/home/a/.ssh");
        assert_eq!(
            expanded("~/.ssh/id", home, folder),
            PathBuf::from("/home/a/.ssh/id")
        );
        assert_eq!(
            expanded("id_work", home, folder),
            PathBuf::from("/home/a/.ssh/id_work")
        );
        assert!(same_file(Path::new("/a/b"), Path::new("/a/b")));
    }

    #[test]
    fn a_probe_of_another_address_is_not_the_hosts() {
        let host = Host {
            alias: "web".into(),
            group: "config".into(),
            hostname: "192.0.2.1".into(),
            user: None,
            port: 22,
            jump: None,
            identity_files: Vec::new(),
            forwards: Vec::new(),
            settings: Vec::new(),
            file: PathBuf::new(),
            line: 1,
        };
        let mut probes = BTreeMap::new();
        probes.insert(
            "web".to_owned(),
            Probe {
                at: 1,
                address: "192.0.2.9:22".into(),
                reach: Reach::Refused,
            },
        );
        assert!(probe_of(&probes, &host).is_none());
        assert_eq!(
            classes(probe_of(&probes, &host)),
            [true, false, false, true]
        );
        probes.get_mut("web").expect("kept").address = "192.0.2.1:22".into();
        assert_eq!(
            classes(probe_of(&probes, &host)),
            [true, false, true, false]
        );
    }
}
