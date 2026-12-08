//! What `tailscale status --json` tells, read into machines, and what the table makes of them:
//! rows, numbers, details, and which machines went online or offline.
//!
//! Read as JSON values, not into typed structs: Tailscale adds fields often, and gives `null`
//! for a list it has none of; a field missing or `null` reads as nothing, never as a failed read.

use std::collections::{HashMap, HashSet};

use anyhow::{Context, Result, bail};
use serde_json::{Value, json};
use ut_plugin_kit::text::one_line;

use crate::words::Words;

/// Tailscale's word for a daemon that is up and connected.
pub const RUNNING: &str = "Running";

/// How many reads in a row must agree before a machine is told online or offline: one read
/// alone may catch a moment's change.
pub const HOLD: u32 = 2;

/// At most this many machines are told one by one; more at once are told in one note.
pub const TOLD_ONE_BY_ONE: usize = 3;

/// A machine of the tailnet: this one, or a peer.
// Tailscale's flags, each its own: online, this machine, exit node in use, exit node offered.
#[allow(clippy::struct_excessive_bools)]
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Machine {
    /// Tailscale's stable id (`nXXXX`).
    pub id: String,
    /// Its MagicDNS name's first label, else its host name.
    pub name: String,
    /// Its MagicDNS name, with no dot at the end.
    pub dns: String,
    pub host_name: String,
    pub os: String,
    /// Its Tailscale addresses, IPv4 first as Tailscale gives them.
    pub ips: Vec<String>,
    pub online: bool,
    pub this: bool,
    /// The address it is reached at directly; empty when through a relay or idle.
    pub direct: String,
    /// The relay (DERP) region it is reached through.
    pub relay: String,
    pub owner: String,
    pub tags: Vec<String>,
    pub last_seen: Option<i64>,
    pub created: Option<i64>,
    pub key_expiry: Option<i64>,
    pub received: u64,
    pub sent: u64,
    /// This machine sends its traffic out through it.
    pub exit_node: bool,
    pub exit_offered: bool,
    pub routes: Vec<String>,
}

impl Machine {
    /// Its key has expired by `now`: it cannot connect until it logs in again.
    pub fn expired(&self, now: i64) -> bool {
        self.key_expiry.is_some_and(|expiry| expiry <= now)
    }

    /// What it answers to: its address (the first), else its MagicDNS name.
    pub fn address(&self) -> Option<&str> {
        self.ips
            .first()
            .map(String::as_str)
            .or((!self.dns.is_empty()).then_some(self.dns.as_str()))
    }

    /// Its name for a person to type: its MagicDNS name, else its first address.
    pub fn host(&self) -> Option<&str> {
        if self.dns.is_empty() {
            self.ips.first().map(String::as_str)
        } else {
            Some(&self.dns)
        }
    }

    /// Named so in the settings: by its name, its MagicDNS name or its host name, in any case.
    pub fn named(&self, name: &str) -> bool {
        [&self.name, &self.dns, &self.host_name]
            .iter()
            .any(|own| !own.is_empty() && own.eq_ignore_ascii_case(name.trim()))
    }

    fn reached(&self, words: &Words) -> String {
        if !self.online || self.this {
            String::new()
        } else if !self.direct.is_empty() {
            words.direct.to_owned()
        } else if !self.relay.is_empty() {
            format!("{} {}", words.relay, self.relay)
        } else {
            String::new()
        }
    }

    fn owned_by(&self) -> String {
        if self.tags.is_empty() {
            self.owner.clone()
        } else {
            self.tags.join(", ")
        }
    }
}

/// What a read gave: the daemon's state, and the machines, this one first.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Status {
    /// `Running`, `Stopped`, `NeedsLogin`, `Starting`, `NoState`.
    pub backend: String,
    pub tailnet: String,
    pub machines: Vec<Machine>,
}

impl Status {
    pub fn running(&self) -> bool {
        self.backend == RUNNING
    }

    pub fn machine(&self, id: &str) -> Option<&Machine> {
        self.machines.iter().find(|machine| machine.id == id)
    }

    /// Why nothing can be shown when the daemon is not running, in the person's words.
    pub fn not_running(&self, words: &Words) -> String {
        match self.backend.as_str() {
            "Stopped" => words.stopped.to_owned(),
            "NeedsLogin" | "NeedsMachineAuth" => words.needs_login.to_owned(),
            "" => words.not_running_bare.to_owned(),
            other => words.not_running.replace("{state}", &one_line(other)),
        }
    }
}

fn text(value: &Value, key: &str) -> String {
    value
        .get(key)
        .and_then(Value::as_str)
        .map(one_line)
        .unwrap_or_default()
}

fn texts(value: &Value, key: &str) -> Vec<String> {
    value
        .get(key)
        .and_then(Value::as_array)
        .map(|all| all.iter().filter_map(Value::as_str).map(one_line).collect())
        .unwrap_or_default()
}

/// A moment as milliseconds; none for Go's zero time (`0001-01-01…`) or what is no time.
fn moment(value: &Value, key: &str) -> Option<i64> {
    let at = chrono::DateTime::parse_from_rfc3339(value.get(key)?.as_str()?).ok()?;
    let millis = at.timestamp_millis();
    (millis > 0).then_some(millis)
}

fn machine(value: &Value, this: bool, owners: &HashMap<String, String>) -> Machine {
    let dns = text(value, "DNSName").trim_end_matches('.').to_owned();
    let host_name = text(value, "HostName");
    let name = dns
        .split('.')
        .next()
        .filter(|label| !label.is_empty())
        .map_or_else(|| host_name.clone(), str::to_owned);
    let owner = value
        .get("UserID")
        .and_then(Value::as_u64)
        .and_then(|id| owners.get(&id.to_string()))
        .cloned()
        .unwrap_or_default();
    Machine {
        id: text(value, "ID"),
        name,
        dns,
        host_name,
        os: text(value, "OS"),
        ips: texts(value, "TailscaleIPs"),
        online: value.get("Online").and_then(Value::as_bool) == Some(true),
        this,
        direct: text(value, "CurAddr"),
        relay: text(value, "Relay"),
        owner,
        tags: texts(value, "Tags"),
        last_seen: moment(value, "LastSeen"),
        created: moment(value, "Created"),
        key_expiry: moment(value, "KeyExpiry"),
        received: value.get("RxBytes").and_then(Value::as_u64).unwrap_or(0),
        sent: value.get("TxBytes").and_then(Value::as_u64).unwrap_or(0),
        exit_node: value.get("ExitNode").and_then(Value::as_bool) == Some(true),
        exit_offered: value.get("ExitNodeOption").and_then(Value::as_bool) == Some(true),
        routes: texts(value, "PrimaryRoutes"),
    }
}

/// Reads what `tailscale status --json` printed.
pub fn parse(printed: &str) -> Result<Status> {
    let all: Value = serde_json::from_str(printed.trim()).context("tailscale printed no JSON")?;
    if !all.is_object() {
        bail!("tailscale printed no status: {}", one_line(printed));
    }
    let owners: HashMap<String, String> = all
        .get("User")
        .and_then(Value::as_object)
        .map(|users| {
            users
                .iter()
                .map(|(id, user)| (id.clone(), text(user, "LoginName")))
                .collect()
        })
        .unwrap_or_default();
    let backend = text(&all, "BackendState");
    // Each machine with the key Tailscale gives it: the peers' map key, this machine's own.
    let mut found: Vec<(String, Machine)> = Vec::new();
    if let Some(own) = all.get("Self").filter(|own| own.is_object()) {
        let mut machine = machine(own, true, &owners);
        machine.online = backend == RUNNING;
        found.push((text(own, "PublicKey"), machine));
    }
    if let Some(peers) = all.get("Peer").and_then(Value::as_object) {
        found.extend(
            peers
                .iter()
                .filter(|(_, peer)| peer.is_object())
                .map(|(key, peer)| (one_line(key), machine(peer, false, &owners))),
        );
    }
    let mut machines = unique(found);
    let tailnet = all
        .pointer("/CurrentTailnet/Name")
        .and_then(Value::as_str)
        .map_or_else(|| text(&all, "MagicDNSSuffix"), one_line);
    order(&mut machines);
    Ok(Status {
        backend,
        tailnet,
        machines,
    })
}

/// Every row is found by its id, so no two machines share one: Tailscale's id, else (none, or
/// one already taken) the machine's key, else that with a number.
fn unique(found: Vec<(String, Machine)>) -> Vec<Machine> {
    let mut taken = HashSet::new();
    found
        .into_iter()
        .map(|(key, mut machine)| {
            let mut id = [&machine.id, &key]
                .into_iter()
                .find(|id| !id.is_empty() && !taken.contains(id.as_str()))
                .cloned()
                .unwrap_or_default();
            let base = if id.is_empty() {
                machine.name.clone()
            } else {
                id.clone()
            };
            let mut more = 1;
            while id.is_empty() || taken.contains(&id) {
                more += 1;
                id = format!("{base} {more}");
            }
            taken.insert(id.clone());
            machine.id = id;
            machine
        })
        .collect()
}

/// This machine first, then those online by name, then those offline, the last seen first.
fn order(machines: &mut [Machine]) {
    // When it was last seen tells only of a machine offline (Tailscale may keep an old one).
    let seen = |machine: &Machine| machine.last_seen.filter(|_| !machine.online);
    machines.sort_by(|a, b| {
        b.this
            .cmp(&a.this)
            .then_with(|| b.online.cmp(&a.online))
            .then_with(|| seen(b).cmp(&seen(a)))
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
            .then_with(|| a.id.cmp(&b.id))
    });
}

/// The table's filters, in the order the manifest names them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Filter {
    All,
    Online,
    Offline,
}

impl Filter {
    /// Every filter, in the order of `words.filters`.
    const ALL: [Self; 3] = [Self::All, Self::Online, Self::Offline];

    pub fn named(name: Option<&str>, words: &Words) -> Self {
        match words.filters.iter().position(|word| Some(*word) == name) {
            Some(1) => Self::Online,
            Some(2) => Self::Offline,
            _ => Self::All,
        }
    }

    fn keeps(self, machine: &Machine) -> bool {
        match self {
            Self::All => true,
            Self::Online => machine.online,
            Self::Offline => !machine.online,
        }
    }
}

/// A machine's state as a tag, and the row's tone.
fn state(machine: &Machine, now: i64, words: &Words) -> (Value, Option<&'static str>) {
    if machine.expired(now) {
        (json!({"text": words.expired, "color": "red"}), Some("red"))
    } else if machine.this {
        (json!({"text": words.this_machine, "color": "blue"}), None)
    } else if machine.online {
        (json!({"text": words.online, "color": "green"}), None)
    } else {
        (json!(words.offline), Some("faint"))
    }
}

/// The table's rows: the machines the filter keeps that the query (lowercased) finds.
pub fn rows(
    status: &Status,
    filter: Filter,
    query: Option<&str>,
    now: i64,
    words: &Words,
) -> Vec<Value> {
    status
        .machines
        .iter()
        .filter(|machine| filter.keeps(machine))
        .filter(|machine| found(machine, query))
        .map(|machine| {
            let (tag, tone) = state(machine, now, words);
            let mut row = json!({
                "id": machine.id,
                "cells": {
                    "name": machine.name,
                    "state": tag,
                    "os": machine.os,
                    "address": machine.ips.first().cloned().unwrap_or_default(),
                    "connection": machine.reached(words),
                    "owner": machine.owned_by()
                }
            });
            if let (false, Some(seen)) = (machine.online, machine.last_seen) {
                row["cells"]["seen"] = json!(seen);
            }
            if let Some(tone) = tone {
                row["tone"] = json!(tone);
            }
            row
        })
        .collect()
}

/// Whether the query (lowercased) finds the machine: in its name, DNS name, system, owner, an
/// address or a tag.
fn found(machine: &Machine, query: Option<&str>) -> bool {
    query.is_none_or(|query| {
        [&machine.name, &machine.dns, &machine.os, &machine.owner]
            .into_iter()
            .chain(&machine.ips)
            .chain(&machine.tags)
            .any(|text| text.to_lowercase().contains(query))
    })
}

/// How many machines each filter keeps of those the query finds, by the filter's name (UnifyTerm
/// 0.32 shows them beside the filters): the rows each filter gives.
pub fn counts(
    status: &Status,
    query: Option<&str>,
    words: &Words,
) -> serde_json::Map<String, Value> {
    Filter::ALL
        .iter()
        .zip(words.filters)
        .map(|(filter, name)| {
            let kept = status
                .machines
                .iter()
                .filter(|machine| filter.keeps(machine) && found(machine, query))
                .count();
            (name.to_owned(), json!(kept))
        })
        .collect()
}

/// The numbers above the table (UnifyTerm 0.25), of every machine whatever the filter.
pub fn stats(status: &Status, now: i64, words: &Words) -> Value {
    let peers = || status.machines.iter().filter(|machine| !machine.this);
    let online = peers().filter(|machine| machine.online).count();
    let offline = peers().filter(|machine| !machine.online).count();
    let direct = peers()
        .filter(|machine| machine.online && !machine.direct.is_empty())
        .count();
    let relayed = peers()
        .filter(|machine| machine.online && machine.direct.is_empty() && !machine.relay.is_empty())
        .count();
    let expired = status
        .machines
        .iter()
        .filter(|machine| machine.expired(now))
        .count();
    let toned = |label: &str, value: usize, tone: &str| {
        let mut stat = json!({"label": label, "value": value, "kind": "number"});
        if value > 0 {
            stat["tone"] = json!(tone);
        }
        stat
    };
    json!({"stats": [
        toned(words.online_count, online, "green"),
        {"label": words.offline_count, "value": offline, "kind": "number"},
        {"label": words.direct_count, "value": direct, "kind": "number"},
        toned(words.relayed_count, relayed, "yellow"),
        toned(words.expired_count, expired, "red")
    ]})
}

/// A size in bytes for a person: `0 B`, `12.3 KiB`, `4.0 GiB`.
fn size(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KiB", "MiB", "GiB", "TiB"];
    // A size shown to one decimal: f64's 52 bits are more than enough.
    #[allow(clippy::cast_precision_loss)]
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} B")
    } else {
        format!("{value:.1} {}", UNITS[unit])
    }
}

/// A machine's details.
pub fn details(machine: &Machine, now: i64, words: &Words) -> Value {
    let when = |at: Option<i64>| {
        at.and_then(chrono::DateTime::from_timestamp_millis)
            .map(|at| {
                at.with_timezone(&chrono::Local)
                    .format("%Y-%m-%d %H:%M")
                    .to_string()
            })
            .unwrap_or_default()
    };
    let (tag, _) = state(machine, now, words);
    let state_word = tag
        .get("text")
        .and_then(Value::as_str)
        .or(tag.as_str())
        .unwrap_or_default()
        .to_owned();
    let mut fields = vec![
        (words.state, state_word),
        (words.dns_name, machine.dns.clone()),
        (words.addresses, machine.ips.join(", ")),
        (words.os, machine.os.clone()),
        (words.owner, machine.owner.clone()),
        (words.tags, machine.tags.join(", ")),
        (words.connection, {
            let reached = machine.reached(words);
            if machine.direct.is_empty() || reached.is_empty() {
                reached
            } else {
                format!("{reached} {}", machine.direct)
            }
        }),
        (
            words.last_seen,
            when(machine.last_seen.filter(|_| !machine.online)),
        ),
        (words.added, when(machine.created)),
        (words.key_expires, when(machine.key_expiry)),
        (
            words.exit_node,
            if machine.exit_node {
                words.exit_in_use.to_owned()
            } else if machine.exit_offered {
                words.exit_offered.to_owned()
            } else {
                String::new()
            },
        ),
        (words.routes, machine.routes.join(", ")),
    ];
    if !machine.this {
        fields.push((words.received, size(machine.received)));
        fields.push((words.sent, size(machine.sent)));
    }
    let fields: Vec<Value> = fields
        .into_iter()
        .filter(|(_, value)| !value.is_empty())
        .map(|(label, value)| json!({"label": label, "value": value}))
        .collect();
    json!({"title": machine.name, "fields": fields, "text": ""})
}

/// What was told of each machine, and the changes not yet held long enough.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Watch {
    /// By id: online or not, as last told (or as first read).
    told: HashMap<String, bool>,
    /// By id: the state that differs from what was told, and in how many reads in a row.
    seen: HashMap<String, (bool, u32)>,
}

impl Watch {
    /// The machines `wanted` that went online or offline and stayed so for [`HOLD`] reads: the
    /// first read is taken as it is; this machine and machines new or gone are not told.
    pub fn changes(&mut self, status: &Status, wanted: impl Fn(&Machine) -> bool) -> Vec<Machine> {
        let mut changed = Vec::new();
        let mut here = Vec::new();
        for machine in status.machines.iter().filter(|machine| !machine.this) {
            here.push(machine.id.clone());
            let Some(&told) = self.told.get(&machine.id) else {
                self.told.insert(machine.id.clone(), machine.online);
                continue;
            };
            if told == machine.online {
                self.seen.remove(&machine.id);
                continue;
            }
            let entry = self
                .seen
                .entry(machine.id.clone())
                .or_insert((machine.online, 0));
            if entry.0 == machine.online {
                entry.1 += 1;
            } else {
                *entry = (machine.online, 1);
            }
            if entry.1 >= HOLD {
                self.seen.remove(&machine.id);
                self.told.insert(machine.id.clone(), machine.online);
                if wanted(machine) {
                    changed.push(machine.clone());
                }
            }
        }
        self.told.retain(|id, _| here.contains(id));
        self.seen.retain(|id, _| here.contains(id));
        changed
    }
}

/// The notes to give for machines that went online or offline: one a machine, or one for all
/// that went the same way when more than [`TOLD_ONE_BY_ONE`] did.
pub fn notes(changed: &[Machine], words: &Words) -> Vec<Value> {
    let mut notes = Vec::new();
    for online in [true, false] {
        let went: Vec<&Machine> = changed
            .iter()
            .filter(|machine| machine.online == online)
            .collect();
        let said = if online {
            words.went_online
        } else {
            words.went_offline
        };
        if went.len() > TOLD_ONE_BY_ONE {
            let many = if online {
                words.many_online
            } else {
                words.many_offline
            };
            let names: Vec<&str> = went.iter().map(|machine| machine.name.as_str()).collect();
            notes.push(json!({"view": crate::MACHINES,
                              "title": many.replace("{n}", &went.len().to_string()),
                              "body": names.join(", ")}));
        } else {
            for machine in went {
                notes.push(json!({"view": crate::MACHINES, "item": machine.id,
                                  "title": machine.name, "body": said}));
            }
        }
    }
    notes
}

#[cfg(test)]
mod tests {
    use super::*;

    const AT: &str = "2026-12-01T09:00:00Z";

    fn peer(id: &str, name: &str, online: bool) -> Value {
        json!({"ID": id, "DNSName": format!("{name}.example.ts.net."), "HostName": name, "OS": "linux",
               "TailscaleIPs": ["100.64.0.9", "fd7a:115c:a1e0::9"], "Online": online, "UserID": 1,
               "CurAddr": "", "Relay": "fra", "LastSeen": if online { "0001-01-01T00:00:00Z" } else { AT },
               "Created": AT, "RxBytes": 2048, "TxBytes": 0})
    }

    fn status(peers: &[Value]) -> String {
        let peers: serde_json::Map<String, Value> = peers
            .iter()
            .enumerate()
            .map(|(at, peer)| (format!("key{at}"), peer.clone()))
            .collect();
        json!({"BackendState": "Running", "MagicDNSSuffix": "example.ts.net",
               "Self": {"ID": "n0", "DNSName": "atlas.example.ts.net.", "HostName": "atlas", "OS": "windows",
                        "TailscaleIPs": ["100.64.0.1"], "Online": false, "UserID": 1},
               "Peer": peers, "User": {"1": {"LoginName": "lin@example.com"}}})
        .to_string()
    }

    #[test]
    fn a_status_is_read_into_machines_this_one_first_then_online_then_offline() {
        let read = parse(&status(&[
            peer("n2", "cedar", false),
            peer("n1", "birch", true),
            peer("n3", "Aspen", true),
        ]))
        .expect("read");
        let names: Vec<&str> = read.machines.iter().map(|m| m.name.as_str()).collect();
        assert_eq!(names, ["atlas", "Aspen", "birch", "cedar"]);
        let mut seen_before = peer("n4", "zinnia", true);
        seen_before["LastSeen"] = json!(AT);
        let read_too = parse(&status(&[seen_before, peer("n1", "birch", true)])).expect("read");
        let names: Vec<&str> = read_too.machines.iter().map(|m| m.name.as_str()).collect();
        assert_eq!(
            names,
            ["atlas", "birch", "zinnia"],
            "online: by name, whatever was seen"
        );
        let atlas = &read.machines[0];
        assert!(
            atlas.this && atlas.online,
            "this machine is online while running"
        );
        assert_eq!(atlas.owner, "lin@example.com");
        let cedar = &read.machines[3];
        assert_eq!(cedar.dns, "cedar.example.ts.net");
        assert_eq!(cedar.last_seen, Some(1_796_115_600_000));
        assert_eq!(
            read.machines[1].last_seen, None,
            "Go's zero time is no time"
        );
        assert_eq!(read.tailnet, "example.ts.net");
    }

    #[test]
    fn nulls_and_missing_fields_read_as_nothing() {
        let printed = json!({"BackendState": "Running", "Self": null, "User": null,
            "Peer": {"k": {"ID": "n5", "DNSName": null, "HostName": "bare", "TailscaleIPs": null,
                           "Tags": null, "Online": null, "LastSeen": "not a time", "RxBytes": null}}})
        .to_string();
        let read = parse(&printed).expect("read");
        assert_eq!(read.machines.len(), 1);
        let bare = &read.machines[0];
        assert_eq!(
            (bare.name.as_str(), bare.online, bare.last_seen),
            ("bare", false, None)
        );
        assert!(bare.ips.is_empty() && bare.tags.is_empty());
        assert!(parse("[]").is_err());
        assert!(parse("not JSON").is_err());
    }

    #[test]
    fn a_stopped_daemon_says_how_to_start_it() {
        let words = Words::of(false);
        let stopped = parse(r#"{"BackendState": "Stopped", "Peer": null}"#).expect("read");
        assert!(!stopped.running());
        assert_eq!(stopped.not_running(words), words.stopped);
        let odd = parse(r#"{"BackendState": "Starting"}"#).expect("read");
        assert_eq!(
            odd.not_running(words),
            "Tailscale is not running (Starting)"
        );
        let unsaid = parse("{}").expect("read");
        assert_eq!(unsaid.not_running(words), "Tailscale is not running");
    }

    #[test]
    fn rows_filters_search_and_numbers() {
        let words = Words::of(false);
        let mut ember = peer("n4", "ember", true);
        ember["CurAddr"] = json!("203.0.113.7:41641");
        ember["Tags"] = json!(["tag:server"]);
        let mut fjord = peer("n5", "fjord", false);
        fjord["KeyExpiry"] = json!("2026-11-01T00:00:00Z");
        let read = parse(&status(&[peer("n1", "birch", true), ember, fjord])).expect("read");
        let now = 1_796_200_000_000;
        let ids = |filter: Filter, query: Option<&str>| -> Vec<String> {
            rows(&read, filter, query, now, words)
                .iter()
                .map(|row| row["id"].as_str().unwrap_or_default().to_owned())
                .collect()
        };
        assert_eq!(ids(Filter::All, None), ["n0", "n1", "n4", "n5"]);
        assert_eq!(ids(Filter::Online, None), ["n0", "n1", "n4"]);
        assert_eq!(ids(Filter::Offline, None), ["n5"]);
        assert_eq!(ids(Filter::All, Some("tag:serv")), ["n4"]);
        assert_eq!(ids(Filter::All, Some("100.64.0.1")), ["n0"]);
        for query in [
            None,
            Some("tag:serv"),
            Some("f"),
            Some("nothing finds this"),
        ] {
            let counts = counts(&read, query, words);
            assert_eq!(counts.len(), 3, "one for each filter");
            for (filter, name) in Filter::ALL.iter().zip(words.filters) {
                assert_eq!(counts[name], ids(*filter, query).len(), "{name} {query:?}");
            }
        }
        let all = rows(&read, Filter::All, None, now, words);
        assert_eq!(all[1]["cells"]["connection"], "relay fra");
        assert_eq!(all[2]["cells"]["connection"], "direct");
        assert_eq!(all[2]["cells"]["owner"], "tag:server");
        assert_eq!(all[3]["cells"]["state"]["text"], "key expired");
        assert_eq!(all[3]["tone"], "red");
        assert_eq!(all[3]["cells"]["seen"], 1_796_115_600_000_i64);
        assert!(
            all[1]["cells"].get("seen").is_none(),
            "online: no last seen"
        );
        let numbers = stats(&read, now, words);
        let values: Vec<i64> = numbers["stats"]
            .as_array()
            .expect("stats")
            .iter()
            .map(|stat| stat["value"].as_i64().unwrap_or(-1))
            .collect();
        assert_eq!(
            values,
            [2, 1, 1, 1, 1],
            "online, offline, direct, relayed, expired"
        );
        assert_eq!(Filter::named(Some("Offline"), words), Filter::Offline);
        assert_eq!(Filter::named(Some("nonsense"), words), Filter::All);
    }

    #[test]
    fn details_leave_out_what_is_not_known() {
        let words = Words::of(false);
        let read = parse(&status(&[peer("n1", "birch", true)])).expect("read");
        let shown = details(&read.machines[1], 0, words);
        let labels: Vec<&str> = shown["fields"]
            .as_array()
            .expect("fields")
            .iter()
            .filter_map(|field| field["label"].as_str())
            .collect();
        assert_eq!(
            labels,
            [
                "State",
                "DNS name",
                "Addresses",
                "OS",
                "Owner",
                "Connection",
                "Added",
                "Received",
                "Sent"
            ]
        );
        assert_eq!(shown["fields"][7]["value"], "2.0 KiB");
        assert_eq!(shown["fields"][8]["value"], "0 B");
        assert_eq!(size(5 * 1024 * 1024 * 1024), "5.0 GiB");
    }

    #[test]
    fn a_machine_is_told_once_it_stays_online_or_offline() {
        let read = |online: bool| parse(&status(&[peer("n1", "birch", online)])).expect("read");
        let mut watch = Watch::default();
        let all = |_: &Machine| true;
        assert!(
            watch.changes(&read(true), all).is_empty(),
            "the first read is taken as it is"
        );
        assert!(
            watch.changes(&read(false), all).is_empty(),
            "one read is not enough"
        );
        assert!(watch.changes(&read(true), all).is_empty(), "a blip");
        assert!(
            watch.changes(&read(false), all).is_empty(),
            "the first of two"
        );
        let went = watch.changes(&read(false), all);
        assert_eq!(went.len(), 1);
        assert!(!went[0].online);
        assert!(watch.changes(&read(false), all).is_empty(), "told once");
        watch.changes(&read(true), all);
        assert!(
            watch.changes(&read(true), |_| false).is_empty(),
            "not wanted"
        );
        // Gone and back: new again, not told.
        watch.changes(&parse(&status(&[])).expect("read"), all);
        assert!(
            watch.changes(&read(false), all).is_empty(),
            "new: taken as it is"
        );
        assert!(watch.changes(&read(false), all).is_empty(), "and stays so");
    }

    #[test]
    fn every_machine_has_its_own_id() {
        let mut all: Value = serde_json::from_str(&status(&[
            peer("n1", "birch", true),
            peer("n2", "cedar", false),
        ]))
        .expect("JSON");
        all["Peer"]["k-again"] = json!({"ID": "n1", "HostName": "birch-again", "Online": true});
        all["Peer"]["k-none-1"] = json!({"HostName": "twin"});
        all["Peer"]["k-none-2"] = json!({"ID": "", "HostName": "twin"});
        all["Peer"]["k-null"] = json!(null);
        all["Peer"]["k-text"] = json!("not a machine");
        let read = parse(&all.to_string()).expect("read");
        let ids: Vec<&str> = read.machines.iter().map(|m| m.id.as_str()).collect();
        let distinct: HashSet<&str> = ids.iter().copied().collect();
        assert_eq!(
            ids.len(),
            6,
            "this machine, five peers, nothing for null or text: {ids:?}"
        );
        assert_eq!(distinct.len(), ids.len(), "{ids:?}");
        assert!(ids.iter().all(|id| !id.is_empty()), "{ids:?}");
        // Two claim n1: the first in Tailscale's order keeps it, the other is found by its key.
        let claimed: Vec<&str> = read
            .machines
            .iter()
            .filter(|m| m.name.starts_with("birch"))
            .map(|m| m.id.as_str())
            .collect();
        assert!(
            claimed.contains(&"n1") && claimed.contains(&"key0") != claimed.contains(&"k-again"),
            "{claimed:?}"
        );
        assert_eq!(
            read.machine("k-none-1").map(|m| m.name.as_str()),
            Some("twin")
        );
        let same = unique(vec![
            (
                String::new(),
                Machine {
                    name: "x".into(),
                    ..Machine::default()
                },
            ),
            (
                String::new(),
                Machine {
                    name: "x".into(),
                    ..Machine::default()
                },
            ),
            (String::new(), Machine::default()),
        ]);
        let ids: Vec<&str> = same.iter().map(|m| m.id.as_str()).collect();
        assert_eq!(ids, ["x 2", "x 3", " 2"], "no key: the name and a number");
    }

    #[test]
    fn this_machine_is_never_told() {
        let read = |online: bool| {
            let mut status = parse(&status(&[peer("n1", "birch", true)])).expect("read");
            status.machines[0].online = online;
            status
        };
        let mut watch = Watch::default();
        for online in [true, false, false, false, true, true, true] {
            assert!(
                watch.changes(&read(online), |_| true).is_empty(),
                "this machine: {online}"
            );
        }
    }

    #[test]
    fn many_machines_at_once_are_one_note() {
        let words = Words::of(false);
        let machine = |id: &str, online: bool| Machine {
            id: id.into(),
            name: id.into(),
            online,
            ..Machine::default()
        };
        let few = notes(&[machine("a", false), machine("b", true)], words);
        assert_eq!(few.len(), 2);
        assert_eq!(few[0]["title"], "b");
        assert_eq!(few[0]["body"], "is online");
        let many: Vec<Machine> = ["a", "b", "c", "d"]
            .iter()
            .map(|id| machine(id, false))
            .collect();
        let one = notes(&many, words);
        assert_eq!(one.len(), 1);
        assert_eq!(one[0]["title"], "4 machines are offline");
        assert_eq!(one[0]["body"], "a, b, c, d");
        assert!(one[0].get("item").is_none());
    }

    #[test]
    fn a_machine_is_named_by_any_of_its_names() {
        let read = parse(&status(&[peer("n1", "birch", true)])).expect("read");
        let birch = &read.machines[1];
        assert!(
            birch.named("BIRCH") && birch.named("birch.example.ts.net") && birch.named(" birch ")
        );
        assert!(!birch.named("") && !birch.named("bir"));
        assert_eq!(birch.host(), Some("birch.example.ts.net"));
        assert_eq!(birch.address(), Some("100.64.0.9"));
    }
}
