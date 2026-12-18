//! UnifyTerm's service discovery plugin: the services of the person's Nacos registries, each with
//! its instances under it, as Nacos sees them (health, weight, enabled, cluster, metadata); and for
//! gRPC instances, whether each really serves and what it serves, asked of the instance itself
//! (gRPC's health service and reflection, through `grpcurl`), only when the person presses `p`.
//! Agents read the same through two tools. Nothing is ever changed in a registry, and no gRPC
//! method is called but health and reflection.
//!
//! The registries are read in the background of the window's run; what was read and probed is
//! kept in the plugin's folder, where the runs for agents read it. The design:
//! `docs/design-discovery.md`.

mod configs;
mod grpc;
mod kept;
mod nacos;
mod tools;
mod words;

use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use anyhow::{Context as _, Result, bail};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use ut_plugin_kit::command::Program;
use ut_plugin_kit::kept::Kept as KeptFile;
use ut_plugin_kit::rpc::{self, Hello, Peer, Refusal};
use ut_plugin_kit::sources::{self, Asked, Entry, FieldValue};
use ut_plugin_kit::text::{one_line, shortened};

use crate::grpc::{Health, Methods, Probe};
use crate::kept::{Kept, Probes, ReadOf, Snapshot};
use crate::nacos::{Instance, Service, Token};
use crate::words::Words;

/// The table of services.
pub const SERVICES: &str = "services";
/// The registries (UnifyTerm 0.21's sources view).
pub const REGISTRIES: &str = "registries";
const REFRESH_DEFAULT: u64 = 30;
const PROBE_DEFAULT: u64 = 5;
/// How long one registry's read may take, its pages and its login together.
pub const READ_WITHIN: Duration = Duration::from_secs(60);
/// How long one request to a registry may take.
const REQUEST_WITHIN: Duration = Duration::from_secs(10);
/// How long UnifyTerm may take to give a secret.
const SECRET_WITHIN: Duration = Duration::from_secs(5);
/// Probes run at once: each runs `grpcurl`.
const PROBES_AT_ONCE: usize = 4;
/// How long one instance's probe may take in all (its describing stops there).
const PROBE_MOST: Duration = Duration::from_secs(60);
/// The file of the registries added in the window.
const ADDED_FILE: &str = "added.json";
/// What parts of a row's id are put between.
const SEP: char = '\u{1f}';
/// What the metadata column is cut to; details show it whole.
const META_MOST: usize = 120;
/// What a reason is cut to in a status line.
const REASON_MOST: usize = 300;
/// How wide a config's details are, of the view (UnifyTerm 0.40).
const DETAILS_SHARE: f64 = 0.5;
const USER_AGENT: &str = concat!(
    "unifyterm-discovery/",
    env!("CARGO_PKG_VERSION"),
    " (+https://github.com/newdee/ut-plugins)"
);

/// A registry: a Nacos server and a namespace in it, and as whom it is read.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Registry {
    pub name: String,
    pub address: String,
    #[serde(default)]
    pub namespace: String,
    #[serde(default)]
    pub username: String,
    /// The name of the secret UnifyTerm keeps the password in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub password_secret: Option<String>,
    /// Named in the settings, not added here.
    #[serde(skip)]
    pub from_settings: bool,
}

impl Registry {
    /// The namespace as Nacos is asked for it: `public` when none is named.
    pub fn namespace(&self) -> &str {
        let namespace = self.namespace.trim();
        if namespace.is_empty() {
            "public"
        } else {
            namespace
        }
    }

    /// What a read of it is of.
    pub fn read_of(&self) -> ReadOf {
        ReadOf {
            address: self.address.clone(),
            namespace: self.namespace().to_owned(),
            username: self.username.clone(),
        }
    }
}

/// The settings that change how it reads and probes.
#[derive(Debug, Clone)]
pub struct Settings {
    pub refresh: Duration,
    pub step: Duration,
}

pub struct Plugin {
    peer: Peer,
    pub words: &'static Words,
    hello: Hello,
    folder: Option<PathBuf>,
    pub settings: Settings,
    /// The registries the settings name, and what in the setting could not be read.
    named: Vec<Registry>,
    problems: Vec<String>,
    /// The registries added, and what probes found: kept in the folder and shared with the
    /// other runs.
    added: KeptFile<Vec<Registry>>,
    snapshot: Mutex<Snapshot>,
    probes: KeptFile<Probes>,
    /// When a run that reads when asked last read each registry, and what it read it as.
    asked_at: Mutex<HashMap<String, (ReadOf, Instant)>>,
    /// The instances being probed, by key.
    probing: Mutex<BTreeSet<String>>,
    /// The registries being read, by name.
    reading: Mutex<BTreeSet<String>>,
    /// Each registry's login, by name, between reads (in memory only), with what it was a login
    /// to: one to another server or as another user is never used.
    tokens: Mutex<HashMap<String, (ReadOf, Token)>>,
    /// Counts the changes to the registries made here (add, update, remove): a login that began
    /// before one is not kept for the next read, whoever it was of.
    edits: AtomicU64,
    client: std::result::Result<nacos::Client, String>,
    grpcurl: std::result::Result<Program, String>,
    wake: Mutex<Option<Sender<()>>>,
    /// The configs' contents and the history shown, in memory only.
    held: Mutex<configs::Held>,
}

impl Plugin {
    fn greeted(hello: &Hello, peer: Peer) -> Self {
        let words = Words::of(hello.chinese());
        let folder = hello.data_dir.clone();
        let (named, problems) = named_registries(hello.settings.get("registries"), words);
        let file = |name: &str| folder.as_ref().map(|dir| dir.join(name));
        let added: KeptFile<Vec<Registry>> = KeptFile::new(file(ADDED_FILE));
        let probes: KeptFile<Probes> = KeptFile::new(file(kept::PROBES_FILE));
        // The window's run starts from what it kept (`registry.json` is the window's). Another
        // run holds in memory only what it read itself (a run for agents reads the window's file
        // at each call, `tools::fresh`), so a stale file is never taken for its own read.
        let window = hello.owns_window();
        let mut snapshot: Snapshot = file(kept::REGISTRY_FILE)
            .filter(|_| window)
            .map(|path| ut_plugin_kit::state::load(&path))
            .unwrap_or_default();
        // A registry changed in the settings, or gone, since: its read and probes are not its.
        let now_added = added.get();
        let mut gone = Vec::new();
        snapshot.retain(|name, kept| {
            let still = named
                .iter()
                .chain(&now_added)
                .any(|registry| registry.name == *name && registry.read_of() == kept.of);
            if !still {
                gone.push(name.clone());
            }
            still
        });
        if !gone.is_empty() {
            let _ = probes.change(|probes| {
                for name in &gone {
                    kept::drop_registry(probes, name);
                }
            });
        }
        Self {
            peer,
            words,
            folder,
            settings: Settings {
                refresh: Duration::from_secs(hello.number(
                    "refresh_seconds",
                    REFRESH_DEFAULT,
                    10,
                    3600,
                )),
                step: Duration::from_secs(hello.number("probe_seconds", PROBE_DEFAULT, 1, 30)),
            },
            named,
            problems,
            added,
            snapshot: Mutex::new(snapshot),
            probes,
            asked_at: Mutex::new(HashMap::new()),
            probing: Mutex::new(BTreeSet::new()),
            reading: Mutex::new(BTreeSet::new()),
            tokens: Mutex::new(HashMap::new()),
            edits: AtomicU64::new(0),
            client: nacos::Client::new(REQUEST_WITHIN, USER_AGENT, hello.proxy.as_deref())
                .map_err(|error| format!("{error:#}")),
            grpcurl: Program::from_setting(hello.settings.get("grpcurl"), "grpcurl", "grpcurl")
                .map_err(|error| format!("{error:#}")),
            wake: Mutex::new(None),
            held: Mutex::new(configs::Held::default()),
            hello: hello.clone(),
        }
    }

    /// The window's run: it reads in rounds and tells the window. Every other run (agents, the
    /// web page) reads when asked and tells nothing.
    pub fn watches(&self) -> bool {
        !self.hello.reads_when_asked()
    }

    /// Tells the window `view` changed (a run that reads when asked tells nothing).
    pub fn tell_changed(&self, view: &str) {
        if self.watches() {
            self.peer.changed(view, None);
        }
    }

    /// Says `text` in the window's status line (a run that reads when asked says nothing).
    fn tell_status(&self, text: &str, tone: &str) {
        if self.watches() {
            self.peer.status(text, tone);
        }
    }

    fn snapshot(&self) -> MutexGuard<'_, Snapshot> {
        self.snapshot.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn probing(&self) -> MutexGuard<'_, BTreeSet<String>> {
        self.probing.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn reading(&self) -> MutexGuard<'_, BTreeSet<String>> {
        self.reading.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn held(&self) -> MutexGuard<'_, configs::Held> {
        self.held.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Whether the person allowed agents to read configs' contents in this run.
    pub fn contents_allowed(&self) -> bool {
        self.held().allowed
    }

    pub fn allow_contents(&self) {
        self.held().allowed = true;
    }

    /// Asks the person (`person/confirm`): yes, no, or none when they cannot be asked.
    pub fn ask_person(&self, message: &str, within: Duration) -> Option<bool> {
        let answer = self
            .peer
            .ask("person/confirm", &json!({"message": message}), within)
            .ok()?;
        match answer.get("answer").and_then(Value::as_str) {
            Some("yes") => Some(true),
            Some("no") => Some(false),
            _ => None,
        }
    }

    fn tokens(&self) -> MutexGuard<'_, HashMap<String, (ReadOf, Token)>> {
        self.tokens.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Every registry: the settings' first, then those added (by any run: the newest file; one
    /// the settings name now too is the settings').
    pub fn registries(&self) -> Vec<Registry> {
        let mut all = self.named.clone();
        let added = self.added.get();
        all.extend(
            added
                .into_iter()
                .filter(|registry| self.named.iter().all(|kept| kept.name != registry.name)),
        );
        all
    }

    /// What the probes found, as the newest file has them (any run's probes).
    pub fn kept_probes(&self) -> Probes {
        self.probes.get()
    }

    pub fn folder(&self) -> Option<&PathBuf> {
        self.folder.as_ref()
    }

    fn manifest_of(&self) -> Value {
        let words = self.words;
        let mut services = json!({
            "id": SERVICES, "kind": "table", "title": words.services, "filters": words.filters,
            "details": true,
            "columns": [
                {"id": "name", "title": words.name, "kind": "text", "grow": true},
                {"id": "group", "title": words.group, "kind": "text"},
                {"id": "nacos", "title": words.nacos, "kind": "tag"},
                {"id": "grpc", "title": words.grpc, "kind": "tag"},
                {"id": "weight", "title": words.weight, "kind": "number"},
                {"id": "cluster", "title": words.cluster, "kind": "text"},
                {"id": "metadata", "title": words.metadata, "kind": "text"},
                {"id": "probed", "title": words.probed, "kind": "time"}
            ]
        });
        // The tree and the numbers are 0.25's; before, the table shows every row flat, with
        // details.
        if self.hello.host_at_least(0, 25) {
            services["components"] = json!([
                {"type": "stats"},
                {"type": "table", "tree": true},
                {"type": "detail"}
            ]);
        }
        let mut configs = json!({
            "id": configs::CONFIGS, "kind": "table", "title": words.configs, "filters": words.config_filters,
            "details": true,
            "columns": [
                {"id": "name", "title": words.name, "kind": "text", "grow": true},
                {"id": "group", "title": words.group, "kind": "text"},
                {"id": "kind", "title": words.kind, "kind": "tag"},
                {"id": "app", "title": words.app, "kind": "text"},
                {"id": "md5", "title": words.md5, "kind": "text"},
                {"id": "modified", "title": words.modified, "kind": "time"}
            ]
        });
        if self.hello.host_at_least(0, 25) {
            configs["components"] = json!([{"type": "table", "tree": true}, {"type": "detail"}]);
        }
        // Configs are mostly read for their content: wider details (0.40).
        if self.hello.host_at_least(0, 40) {
            configs["detailsShare"] = json!(DETAILS_SHARE);
        }
        let mut history = json!({
            "id": configs::HISTORY, "kind": "table", "title": words.history, "details": true,
            "columns": [
                {"id": "when", "title": words.when_label, "kind": "time"},
                {"id": "operation", "title": words.operation, "kind": "tag"},
                {"id": "by", "title": words.by, "kind": "text"},
                {"id": "from", "title": words.from, "kind": "text"},
                {"id": "config", "title": words.config, "kind": "text", "grow": true}
            ]
        });
        if self.hello.host_at_least(0, 40) {
            history["detailsShare"] = json!(DETAILS_SHARE);
        }
        let mut views = vec![services, configs, history];
        if self.hello.host_at_least(0, 21) {
            views.push(json!({"id": REGISTRIES, "kind": "sources", "title": words.registries,
                "components": [sources::component(&self.fields(), &["namespace", "username", "password"], false)]}));
        }
        json!({
            "protocol": rpc::PROTOCOL,
            "name": "discovery",
            "title": words.title,
            "version": env!("CARGO_PKG_VERSION"),
            "icon": "SD",
            "accent": "cyan",
            "views": views,
            "actions": [
                {"id": "probe", "title": words.probe, "key": "p", "on": "item", "views": [SERVICES]},
                {"id": "versions", "title": words.versions, "key": "v", "on": "item", "views": [configs::CONFIGS]},
                {"id": "refresh", "title": words.refresh, "key": "R", "on": "view", "views": [SERVICES, configs::CONFIGS]}
            ],
            "tools": tools::offered()
        })
    }

    /// A registry's fields in the sources view.
    fn fields(&self) -> Value {
        let words = self.words;
        json!([
            {"id": "name", "label": words.name, "kind": "text", "required": true},
            {"id": "address", "label": words.address, "kind": "text", "required": true, "hint": words.address_hint},
            {"id": "namespace", "label": words.namespace, "kind": "text", "hint": words.namespace_hint},
            {"id": "username", "label": words.username, "kind": "text", "hint": words.username_hint},
            {"id": "password", "label": words.password, "kind": "secret"}
        ])
    }

    // ---- The table ----

    fn rows(&self, params: &Value) -> Result<Value> {
        let words = self.words;
        let view = rpc::text(params, "view")?;
        match view {
            SERVICES => {}
            configs::CONFIGS => return Ok(self.config_rows(params)),
            configs::HISTORY => return Ok(self.history_rows()),
            _ => bail!("no table {view:?}"),
        }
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
        let registries = self.registries();
        let snapshot = self.snapshot().clone();
        let probes = self.kept_probes();
        let probing = self.probing().clone();
        let reading = self.reading().clone();
        let many = registries.len() > 1;
        let mut rows = Vec::new();
        let mut counts = [0_usize; 4];
        for registry in &registries {
            let kept = snapshot.get(&registry.name);
            let services = kept.map_or(&[][..], |kept| &kept.services[..]);
            let registry_id = format!("r{SEP}{}", registry.name);
            // A registry's own row: with more than one; and with one, while it has something to
            // say of what is shown: nothing read, its latest read failed (what is shown is old),
            // or its services were cut.
            let own_row = many
                || services.is_empty()
                || kept.is_some_and(|kept| kept.failure.is_some() || kept.cut);
            if own_row {
                rows.push(self.registry_row(registry, kept, reading.contains(&registry.name)));
            }
            for service in services {
                if !query.as_ref().is_none_or(|query| found(service, query)) {
                    continue;
                }
                let classes = classes(&registry.name, service, &probes);
                for (count, on) in counts.iter_mut().zip(classes) {
                    *count += usize::from(on);
                }
                if !classes[filter] {
                    continue;
                }
                let mut row = self.service_row(&registry.name, service, &probes, &probing);
                if own_row {
                    row["parent"] = json!(registry_id);
                }
                let service_id = row["id"].clone();
                rows.push(row);
                for instance in &service.instances {
                    let mut row =
                        self.instance_row(&registry.name, service, instance, &probes, &probing);
                    row["parent"] = service_id.clone();
                    rows.push(row);
                }
            }
        }
        let counts: serde_json::Map<String, Value> = words
            .filters
            .iter()
            .zip(counts)
            .map(|(name, count)| ((*name).to_owned(), json!(count)))
            .collect();
        Ok(json!({"rows": rows, "counts": counts}))
    }

    fn registry_row(&self, registry: &Registry, kept: Option<&Kept>, reading: bool) -> Value {
        let (state, color) = self.registry_state(kept, reading);
        let mut tag = json!({"text": state});
        if let Some(color) = color {
            tag["color"] = json!(color);
        }
        let mut row = json!({
            "id": format!("r{SEP}{}", registry.name),
            "cells": {
                "name": registry.name,
                "nacos": tag,
                "metadata": format!("{} · {}", registry.address, registry.namespace()),
            }
        });
        if let Some(at) = kept.and_then(|kept| kept.read_at) {
            row["cells"]["probed"] = json!(at);
        }
        row
    }

    /// A registry's state in words, and its color.
    fn registry_state(&self, kept: Option<&Kept>, reading: bool) -> (String, Option<&'static str>) {
        let words = self.words;
        if reading {
            return (words.reading.to_owned(), Some("blue"));
        }
        match kept {
            None => (words.not_read.to_owned(), None),
            Some(kept) if kept.failure.is_some() => (words.read_failed.to_owned(), Some("red")),
            Some(kept) => {
                let version = kept.version.map_or("", nacos::Version::shown);
                (
                    ut_plugin_kit::text::fill(
                        ut_plugin_kit::text::by_count(
                            kept.services.len(),
                            words.read_ok_one,
                            words.read_ok,
                        ),
                        &[
                            ("version", version),
                            ("n", &kept.services.len().to_string()),
                        ],
                    ),
                    Some("green"),
                )
            }
        }
    }

    fn service_row(
        &self,
        registry: &str,
        service: &Service,
        probes: &Probes,
        probing: &BTreeSet<String>,
    ) -> Value {
        let words = self.words;
        let total = service.instances.len();
        let healthy = service
            .instances
            .iter()
            .filter(|instance| instance.healthy && instance.enabled)
            .count();
        let nacos = if total == 0 {
            json!({"text": words.no_instances})
        } else {
            let color = if healthy == total {
                "green"
            } else if healthy == 0 {
                "red"
            } else {
                "yellow"
            };
            json!({"text": format!("{healthy}/{total}"), "color": color})
        };
        let keys: Vec<String> = service
            .instances
            .iter()
            .map(|instance| kept::key(registry, service, instance))
            .collect();
        let found: Vec<&Probe> = keys.iter().filter_map(|key| probes.get(key)).collect();
        let bad = found.iter().filter(|probe| probe_bad(probe)).count();
        let grpc = if keys.iter().any(|key| probing.contains(key)) {
            json!({"text": words.probing, "color": "blue"})
        } else if bad > 0 {
            json!({"text": ut_plugin_kit::text::fill(words.not_serving_count, &[("n", &bad.to_string())]), "color": "red"})
        } else if found.is_empty() {
            if total > 0 && service_looks_grpc(registry, service, probes) {
                json!({"text": words.not_probed})
            } else {
                json!({"text": ""})
            }
        } else if found.len() < total {
            json!({"text": words.some_probed})
        } else if found.iter().all(|probe| probe.health == Health::Serving) {
            json!({"text": words.all_serving, "color": "green"})
        } else {
            json!({"text": words.probed_word})
        };
        let mut row = json!({
            "id": format!("s{SEP}{registry}{SEP}{}@@{}", service.group, service.name),
            "cells": {
                "name": service.name,
                "group": service.group,
                "nacos": nacos,
                "grpc": grpc,
                "metadata": shortened(&metadata_line(&service.metadata), META_MOST),
            }
        });
        if let Some(at) = found.iter().map(|probe| probe.at).max() {
            row["cells"]["probed"] = json!(at);
        }
        if total == 0 {
            row["tone"] = json!("faint");
        } else if classes(registry, service, probes)[1] {
            row["tone"] = json!("red");
        }
        row
    }

    fn instance_row(
        &self,
        registry: &str,
        service: &Service,
        instance: &Instance,
        probes: &Probes,
        probing: &BTreeSet<String>,
    ) -> Value {
        let key = kept::key(registry, service, instance);
        let probe = probes.get(&key);
        let grpc = if probing.contains(&key) {
            json!({"text": self.words.probing, "color": "blue"})
        } else {
            self.health_tag(probe, looks_grpc(instance, probe))
        };
        let mut row = json!({
            "id": format!("i{SEP}{key}"),
            "cells": {
                "name": instance.address(),
                "nacos": self.nacos_tag(instance),
                "grpc": grpc,
                "weight": instance.weight,
                "cluster": instance.cluster,
                "metadata": shortened(&metadata_line(&instance.metadata), META_MOST),
            }
        });
        if let Some(probe) = probe {
            row["cells"]["probed"] = json!(probe.at);
        }
        if !instance.enabled {
            row["tone"] = json!("faint");
        }
        row
    }

    fn nacos_tag(&self, instance: &Instance) -> Value {
        let words = self.words;
        if !instance.enabled {
            json!({"text": words.disabled})
        } else if instance.healthy {
            json!({"text": words.healthy, "color": "green"})
        } else {
            json!({"text": words.unhealthy, "color": "red"})
        }
    }

    /// The last probe's health as a tag; nothing for an instance not probed that does not look
    /// like gRPC.
    fn health_tag(&self, probe: Option<&Probe>, grpc: bool) -> Value {
        let words = self.words;
        match probe.map(|probe| &probe.health) {
            None if grpc => json!({"text": words.not_probed}),
            None => json!({"text": ""}),
            Some(Health::Serving) => json!({"text": "SERVING", "color": "green"}),
            Some(Health::NotServing) => json!({"text": "NOT_SERVING", "color": "red"}),
            Some(Health::Unknown) => json!({"text": "UNKNOWN", "color": "yellow"}),
            Some(Health::NoHealth) => json!({"text": words.no_health, "color": "yellow"}),
            Some(Health::Failed { .. }) => json!({"text": words.unreachable, "color": "red"}),
        }
    }

    fn health_words(&self, health: &Health) -> String {
        let words = self.words;
        match health {
            Health::Serving => "SERVING".to_owned(),
            Health::NotServing => "NOT_SERVING".to_owned(),
            Health::Unknown => "UNKNOWN".to_owned(),
            Health::NoHealth => words.no_health_long.to_owned(),
            Health::Failed { reason } => format!("{}: {reason}", words.unreachable),
        }
    }

    // ---- Details ----

    fn row(&self, params: &Value) -> Result<Value> {
        let words = self.words;
        let view = rpc::text(params, "view")?;
        let id = rpc::text(params, "id")?;
        match view {
            SERVICES => {}
            configs::CONFIGS => return self.config_row(id),
            configs::HISTORY => return self.history_row(id),
            _ => bail!("no table {view:?}"),
        }
        let parts: Vec<&str> = id.split(SEP).collect();
        let registries = self.registries();
        let snapshot = self.snapshot().clone();
        let probes = self.kept_probes();
        let registry = parts
            .get(1)
            .and_then(|name| registries.iter().find(|registry| registry.name == *name))
            .with_context(|| words.gone)?;
        let kept = snapshot.get(&registry.name);
        match parts.first().copied() {
            Some("r") => Ok(self.registry_detail(registry, kept)),
            Some("s") => {
                let service = parts
                    .get(2)
                    .and_then(|name| find_service(kept, name))
                    .with_context(|| words.gone)?;
                Ok(self.service_detail(registry, service, &probes))
            }
            Some("i") => {
                let service = parts
                    .get(2)
                    .and_then(|name| find_service(kept, name))
                    .with_context(|| words.gone)?;
                let instance = parts
                    .get(3)
                    .and_then(|address| {
                        service
                            .instances
                            .iter()
                            .find(|instance| instance.address() == *address)
                    })
                    .with_context(|| words.gone)?;
                let probe = probes.get(&kept::key(&registry.name, service, instance));
                Ok(self.instance_detail(service, instance, probe))
            }
            _ => bail!("{}", words.gone),
        }
    }

    fn registry_detail(&self, registry: &Registry, kept: Option<&Kept>) -> Value {
        let words = self.words;
        let (state, _) = self.registry_state(kept, self.reading().contains(&registry.name));
        let mut fields = vec![
            field(words.state, state),
            field(words.address, registry.address.clone()),
            field(words.namespace, registry.namespace().to_owned()),
            field(words.username, registry.username.clone()),
        ];
        if let Some(kept) = kept {
            if let Some(version) = kept.version {
                fields.push(field(words.version, format!("Nacos {}", version.shown())));
            }
            if let Some(at) = kept.read_at {
                fields.push(field(words.read_at, when(at)));
            }
            fields.push(field(words.services, kept.services.len().to_string()));
        }
        let mut text = String::new();
        if let Some(failure) = kept.and_then(|kept| kept.failure.as_ref()) {
            text.push_str(failure);
            if kept.is_some_and(|kept| kept.read_at.is_some()) {
                text.push_str("\n\n");
                text.push_str(words.old_read);
            }
        }
        if kept.is_some_and(|kept| kept.cut) {
            if !text.is_empty() {
                text.push_str("\n\n");
            }
            text.push_str(words.cut);
        }
        fields.retain(|field| {
            field["value"]
                .as_str()
                .is_some_and(|value| !value.is_empty())
        });
        json!({"title": registry.name, "fields": fields, "text": text})
    }

    fn service_detail(&self, registry: &Registry, service: &Service, probes: &Probes) -> Value {
        let words = self.words;
        let total = service.instances.len();
        let healthy = service
            .instances
            .iter()
            .filter(|instance| instance.healthy && instance.enabled)
            .count();
        let mut fields = vec![
            field(words.namespace, registry.namespace().to_owned()),
            field(words.group, service.group.clone()),
            field(words.registry, registry.name.clone()),
            field(
                words.instances,
                ut_plugin_kit::text::fill(
                    words.healthy_of,
                    &[("healthy", &healthy.to_string()), ("n", &total.to_string())],
                ),
            ),
            field(words.protect, format!("{}", service.protect)),
        ];
        if !service.metadata.is_empty() {
            fields.push(field(words.metadata, metadata_line(&service.metadata)));
        }
        // The methods as the first instance that listed them answered.
        let listed = service.instances.iter().find_map(|instance| {
            let probe = probes.get(&kept::key(&registry.name, service, instance))?;
            matches!(probe.methods, Methods::Listed { .. }).then_some(probe)
        });
        let text = match listed {
            Some(probe) => format!(
                "{}\n\n{}",
                ut_plugin_kit::text::fill(
                    words.methods_of,
                    &[("address", &probe.address), ("at", &when(probe.at))]
                ),
                methods_text(&probe.methods, words)
            ),
            None if total == 0 => words.no_instances_long.to_owned(),
            None => words.press_p_service.to_owned(),
        };
        json!({"title": service.name, "fields": fields, "text": text})
    }

    fn instance_detail(
        &self,
        service: &Service,
        instance: &Instance,
        probe: Option<&Probe>,
    ) -> Value {
        let words = self.words;
        let nacos = if !instance.enabled {
            words.disabled
        } else if instance.healthy {
            words.healthy
        } else {
            words.unhealthy
        };
        let (address, tls) = target_of(instance);
        let mut fields = vec![
            field(words.nacos, nacos.to_owned()),
            field(words.weight, format!("{}", instance.weight)),
            field(words.cluster, instance.cluster.clone()),
            field(
                words.grpc_address,
                if tls {
                    format!("{address} (TLS)")
                } else {
                    address
                },
            ),
        ];
        if !instance.metadata.is_empty() {
            fields.push(field(words.metadata, metadata_line(&instance.metadata)));
        }
        let text = match probe {
            None if self.grpcurl.is_err() => words.needs_grpcurl.to_owned(),
            None => words.press_p_instance.to_owned(),
            Some(probe) => {
                fields.push(field(words.grpc, self.health_words(&probe.health)));
                fields.push(field(words.probed, when(probe.at)));
                methods_text(&probe.methods, words)
            }
        };
        json!({"title": format!("{} · {}", service.name, instance.address()), "fields": fields, "text": text})
    }

    fn stats(&self, params: &Value) -> Result<Value> {
        let words = self.words;
        let view = rpc::text(params, "view")?;
        if view != SERVICES {
            bail!("no numbers for {view:?}");
        }
        let snapshot = self.snapshot().clone();
        let probes = self.kept_probes();
        let (mut services, mut instances, mut unhealthy, mut disabled, mut unprobed) =
            (0, 0, 0, 0, 0);
        for registry in self.registries() {
            let Some(kept) = snapshot.get(&registry.name) else {
                continue;
            };
            for service in &kept.services {
                services += 1;
                for instance in &service.instances {
                    instances += 1;
                    let probe = probes.get(&kept::key(&registry.name, service, instance));
                    if !instance.enabled {
                        disabled += 1;
                    } else if !instance.healthy || probe.is_some_and(probe_bad) {
                        unhealthy += 1;
                    }
                    if probe.is_none() && looks_grpc(instance, None) {
                        unprobed += 1;
                    }
                }
            }
        }
        let mut bad = json!({"label": words.unhealthy_count, "value": unhealthy, "kind": "number"});
        if unhealthy > 0 {
            bad["tone"] = json!("red");
        }
        Ok(json!({"stats": [
            {"label": words.services_count, "value": services, "kind": "number"},
            {"label": words.instances_count, "value": instances, "kind": "number"},
            bad,
            {"label": words.disabled_count, "value": disabled, "kind": "number"},
            {"label": words.unprobed_count, "value": unprobed, "kind": "number"}
        ]}))
    }

    // ---- Actions ----

    fn act(self: &Arc<Self>, params: &Value) -> Result<Value> {
        let words = self.words;
        match rpc::text(params, "action")? {
            "versions" => self.versions(rpc::text(params, "item")?),
            "refresh" => {
                // Contents asked again too: a 2.x list gives no md5 to tell a changed one by.
                self.held().contents.clear();
                if self.watches() {
                    self.wake();
                } else {
                    self.asked_at().clear();
                    self.read_if_old();
                }
                Ok(json!({"note": words.rereading}))
            }
            "probe" => {
                let id = rpc::text(params, "item")?;
                let program = match &self.grpcurl {
                    Ok(program) => program.clone(),
                    Err(why) => bail!("{}: {why}", words.needs_grpcurl),
                };
                let (registry, targets) = self.targets_of(id)?;
                // Before any is marked as probing: a refusal here leaves none marked for ever.
                let protos = self.protos()?;
                let queue: VecDeque<(String, Instance)> = {
                    let mut probing = self.probing();
                    targets
                        .into_iter()
                        .filter(|(key, _)| probing.insert(key.clone()))
                        .collect()
                };
                if queue.is_empty() {
                    return Ok(json!({"note": words.already_probing}));
                }
                let count = queue.len();
                self.tell_changed(SERVICES);
                let queue = Arc::new(Mutex::new(queue));
                for _ in 0..PROBES_AT_ONCE.min(count) {
                    let plugin = Arc::clone(self);
                    let queue = Arc::clone(&queue);
                    let program = program.clone();
                    let protos = protos.clone();
                    let registry = registry.clone();
                    std::thread::spawn(move || {
                        loop {
                            let next = queue
                                .lock()
                                .unwrap_or_else(PoisonError::into_inner)
                                .pop_front();
                            let Some((key, instance)) = next else { return };
                            plugin.probe_and_keep(&program, &protos, &registry, &key, &instance);
                        }
                    });
                }
                Ok(
                    json!({"note": ut_plugin_kit::text::fill(ut_plugin_kit::text::by_count(count, words.probing_one, words.probing_n), &[("n", &count.to_string())])}),
                )
            }
            other => bail!("no action {other:?}"),
        }
    }

    /// The registry of a row, and the instances it stands for, by key: an instance's own, a
    /// service's all.
    fn targets_of(&self, id: &str) -> Result<(Registry, Vec<(String, Instance)>)> {
        let words = self.words;
        let parts: Vec<&str> = id.split(SEP).collect();
        if parts.first() == Some(&"r") {
            bail!("{}", words.probe_what);
        }
        let snapshot = self.snapshot().clone();
        let registry = parts.get(1).copied().with_context(|| words.gone)?;
        let service = parts
            .get(2)
            .and_then(|name| find_service(snapshot.get(registry), name))
            .with_context(|| words.gone)?;
        let instances: Vec<&Instance> = match parts.first().copied() {
            Some("s") => service.instances.iter().collect(),
            Some("i") => {
                let address = parts.get(3).copied().unwrap_or_default();
                service
                    .instances
                    .iter()
                    .filter(|instance| instance.address() == address)
                    .collect()
            }
            _ => Vec::new(),
        };
        if instances.is_empty() {
            bail!("{}", words.no_instances_long);
        }
        let current = self
            .registries()
            .into_iter()
            .find(|each| each.name == registry)
            .with_context(|| words.gone)?;
        let targets = instances
            .into_iter()
            .map(|instance| (kept::key(registry, service, instance), instance.clone()))
            .collect();
        Ok((current, targets))
    }

    /// The folder of the health service's proto, written now.
    fn protos(&self) -> Result<PathBuf> {
        let dir = self
            .folder
            .clone()
            .unwrap_or_else(|| std::env::temp_dir().join("unifyterm-discovery"))
            .join("protos");
        std::fs::create_dir_all(&dir).with_context(|| format!("making {}", dir.display()))?;
        let file = dir.join(grpc::HEALTH_FILE);
        if std::fs::read_to_string(&file).ok().as_deref() != Some(grpc::HEALTH_PROTO) {
            ut_plugin_kit::state::write_whole(&file, grpc::HEALTH_PROTO.as_bytes())?;
        }
        Ok(dir)
    }

    /// Probes one instance (already marked as probing), keeps what was found, and tells
    /// UnifyTerm.
    fn probe_and_keep(
        &self,
        program: &Program,
        protos: &std::path::Path,
        registry: &Registry,
        key: &str,
        instance: &Instance,
    ) {
        let words = self.words;
        let (address, tls) = target_of(instance);
        let prober = grpc::Prober {
            program,
            protos,
            step: self.settings.step,
            until: Instant::now() + PROBE_MOST,
        };
        let probe = match prober.probe(&address, tls, now()) {
            Ok(probe) => probe,
            Err(why) => {
                // Nothing is known of the instance: what it was is kept as it was.
                self.probing().remove(key);
                self.tell_changed(SERVICES);
                self.tell_status(
                    &shortened(&format!("{}: {why}", words.needs_grpcurl), REASON_MOST),
                    "wrong",
                );
                return;
            }
        };
        let note = format!("{address}: {}", self.health_words(&probe.health));
        let tone = if probe.health == Health::Serving {
            "fine"
        } else {
            "wrong"
        };
        let saved = {
            let snapshot = self.snapshot();
            // The registry changed, or the instance left, while it was probed: the probe is not
            // of anything shown now, and is not kept.
            let shown = self.is_current(registry)
                && snapshot.get(&registry.name).is_some_and(|kept| {
                    kept.services.iter().any(|service| {
                        service
                            .instances
                            .iter()
                            .any(|each| kept::key(&registry.name, service, each) == key)
                    })
                });
            // On the newest file: what another run probed meanwhile stays.
            shown.then(|| {
                self.probes
                    .change(|all| all.insert(key.to_owned(), probe))
                    .map(drop)
            })
        };
        self.probing().remove(key);
        self.tell_changed(SERVICES);
        let Some(saved) = saved else { return };
        match saved {
            Ok(()) => self.tell_status(&shortened(&one_line(&note), REASON_MOST), tone),
            Err(error) => self.tell_status(&format!("{}: {error:#}", words.not_kept), "wrong"),
        }
    }

    /// Keeps what the window's run read, for agents (`registry.json` is the window's: another
    /// run keeps its reads in memory).
    fn save_snapshot(&self, snapshot: &Snapshot) -> Result<()> {
        match &self.folder {
            Some(dir) if self.hello.owns_window() => {
                ut_plugin_kit::state::save(&dir.join(kept::REGISTRY_FILE), snapshot)
            }
            _ => Ok(()),
        }
    }

    /// Drops the probes of `name`'s instances (a run for agents changes no file).
    fn drop_probes(&self, name: &str) {
        if self.hello.person_acts() {
            let _ = self
                .probes
                .change(|probes| kept::drop_registry(probes, name));
        }
    }

    fn asked_at(&self) -> MutexGuard<'_, HashMap<String, (ReadOf, Instant)>> {
        self.asked_at.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Where nothing reads in rounds: reads each registry not read as it is now, or not within
    /// `refresh_seconds` (one failing waits as long).
    fn read_if_old(&self) {
        if self.watches() {
            return;
        }
        for registry in self.registries() {
            let of = registry.read_of();
            let fresh = self
                .asked_at()
                .get(&registry.name)
                .is_some_and(|(read_of, at)| {
                    *read_of == of && at.elapsed() < self.settings.refresh
                });
            if fresh {
                continue;
            }
            self.asked_at()
                .insert(registry.name.clone(), (of, Instant::now()));
            self.reading().insert(registry.name.clone());
            let read = self.read_registry(&registry, Instant::now() + READ_WITHIN);
            self.keep_read(&registry, read);
        }
    }

    // ---- Reading the registries ----

    fn wake(&self) {
        if let Some(wake) = self
            .wake
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_ref()
        {
            let _ = wake.send(());
        }
    }

    /// Reads one registry by `until`: its password from UnifyTerm, its login kept between reads.
    pub fn read_registry(
        &self,
        registry: &Registry,
        until: Instant,
    ) -> std::result::Result<nacos::Read, String> {
        let hint = self
            .snapshot()
            .get(&registry.name)
            .and_then(|kept| kept.version);
        self.logged_in(registry, |client, target, token| {
            client.read(target, token, hint, until)
        })
    }

    /// The Nacos version the window's last read of `registry` found (a read of it as it is now).
    pub fn version_of(&self, registry: &Registry) -> Option<nacos::Version> {
        self.snapshot()
            .get(&registry.name)
            .filter(|kept| kept.of == registry.read_of())
            .and_then(|kept| kept.version)
    }

    /// One request to a registry of a known version (none: not read yet), with its login.
    pub fn with_nacos<T>(
        &self,
        registry: &Registry,
        version: Option<nacos::Version>,
        until: Instant,
        ask: impl FnOnce(
            &nacos::Client,
            &nacos::Target<'_>,
            &mut Option<Token>,
            nacos::Version,
        ) -> std::result::Result<T, nacos::Failure>,
    ) -> std::result::Result<T, String> {
        let version = version.ok_or_else(|| self.words.not_read.to_owned())?;
        if Instant::now() >= until {
            return Err(self.reason(&nacos::Failure::Slow));
        }
        self.logged_in(registry, |client, target, token| {
            ask(client, target, token, version)
        })
    }

    /// Runs `ask` with the registry's password (from UnifyTerm) and its login kept between
    /// requests: a login to another server or as another user, or one begun before a change made
    /// here, is not kept.
    fn logged_in<T>(
        &self,
        registry: &Registry,
        ask: impl FnOnce(
            &nacos::Client,
            &nacos::Target<'_>,
            &mut Option<Token>,
        ) -> std::result::Result<T, nacos::Failure>,
    ) -> std::result::Result<T, String> {
        let words = self.words;
        let client = self.client.as_ref().map_err(Clone::clone)?;
        let password = match &registry.password_secret {
            None => None,
            Some(name) => match self.peer.secret(name, SECRET_WITHIN) {
                Ok(Some(password)) => Some(password),
                Ok(None) => return Err(words.secret_gone.to_owned()),
                Err(error) => return Err(format!("{}: {error:#}", words.secret_unread)),
            },
        };
        let target = nacos::Target {
            address: &registry.address,
            namespace: registry.namespace(),
            username: &registry.username,
            password: password.as_deref(),
        };
        let edits = self.edits.load(Ordering::SeqCst);
        let of = registry.read_of();
        let mut token = self
            .tokens()
            .remove(&registry.name)
            .filter(|(made_for, _)| *made_for == of)
            .map(|(_, token)| token);
        let answer = ask(client, &target, &mut token);
        if let Some(token) = token {
            // Asked with the logins held: a change counts first, then drops the login.
            let mut tokens = self.tokens();
            if self.edits.load(Ordering::SeqCst) == edits {
                tokens.insert(registry.name.clone(), (of, token));
            }
        }
        answer.map_err(|failure| self.reason(&failure))
    }
    /// A read's failure in the plugin's words.
    pub fn reason(&self, failure: &nacos::Failure) -> String {
        let words = self.words;
        let with = |lead: &str, said: &str| {
            if said.is_empty() {
                lead.to_owned()
            } else {
                format!("{lead}: {said}")
            }
        };
        match failure {
            nacos::Failure::NotNacos => words.not_nacos.to_owned(),
            nacos::Failure::Refused(said) => with(words.refused, said),
            nacos::Failure::Status(status, said) => {
                with(&format!("{} {status}", words.http_said), said)
            }
            nacos::Failure::Nacos(code, message) => {
                with(&format!("{} {code}", words.nacos_said), message)
            }
            nacos::Failure::Network(said) => with(words.unreachable_registry, said),
            nacos::Failure::Malformed(said) => with(words.malformed, said),
            nacos::Failure::NoConfig => words.config_gone.to_owned(),
            nacos::Failure::Slow => {
                ut_plugin_kit::text::fill(words.slow, &[("n", &READ_WITHIN.as_secs().to_string())])
            }
        }
    }

    /// Reads every registry in the window's run, keeps what was read, and tells UnifyTerm.
    fn read_all(&self) {
        let registries = self.registries();
        {
            let names: BTreeSet<&str> = registries
                .iter()
                .map(|registry| registry.name.as_str())
                .collect();
            let mut snapshot = self.snapshot();
            snapshot.retain(|name, _| names.contains(name.as_str()));
        }
        for registry in &registries {
            self.reading().insert(registry.name.clone());
            self.tell_changed(SERVICES);
            let read = self.read_registry(registry, Instant::now() + READ_WITHIN);
            self.keep_read(registry, read);
        }
    }

    /// Keeps one registry's read (or its failure, its last good read kept), drops the probes of
    /// instances gone, and tells UnifyTerm.
    fn keep_read(&self, registry: &Registry, read: std::result::Result<nacos::Read, String>) {
        let words = self.words;
        let at = now();
        let failed_now = {
            let mut snapshot = self.snapshot();
            // Removed or changed while it was read: what was read is not this registry's.
            if !self.is_current(registry) {
                drop(snapshot);
                self.reading().remove(&registry.name);
                return;
            }
            let entry = snapshot.entry(registry.name.clone()).or_default();
            // A read of something else is no last good read of this.
            if entry.of != registry.read_of() {
                *entry = Kept {
                    of: registry.read_of(),
                    ..Kept::default()
                };
            }
            let was_failing = entry.failure.is_some();
            let failed_now = match read {
                Ok(read) => {
                    // Written only when an instance probed is gone (a run for agents writes none).
                    let mut probes = self.kept_probes();
                    if kept::drop_gone(&mut probes, &registry.name, &read.services)
                        && self.hello.person_acts()
                    {
                        let _ = self.probes.change(|probes| {
                            kept::drop_gone(probes, &registry.name, &read.services);
                        });
                    }
                    // The configs' failure keeps their last good list, as a registry's does.
                    let (configs, configs_cut, configs_failure) = match read.configs {
                        Ok((configs, cut)) => (configs, cut, None),
                        Err(failure) => (
                            std::mem::take(&mut entry.configs),
                            entry.configs_cut,
                            Some(self.reason(&failure)),
                        ),
                    };
                    *entry = Kept {
                        of: registry.read_of(),
                        version: Some(read.version),
                        services: read.services,
                        cut: read.cut,
                        read_at: Some(at),
                        failure: None,
                        configs,
                        configs_cut,
                        configs_failure,
                    };
                    None
                }
                Err(reason) => {
                    entry.failure = Some(reason.clone());
                    (!was_failing).then_some(reason)
                }
            };
            if let Err(error) = self.save_snapshot(&snapshot) {
                self.tell_status(&format!("{}: {error:#}", words.not_kept), "wrong");
            }
            failed_now
        };
        self.reading().remove(&registry.name);
        self.tell_changed(SERVICES);
        self.tell_changed(configs::CONFIGS);
        if self.hello.host_at_least(0, 21) {
            self.tell_changed(REGISTRIES);
        }
        if let Some(reason) = failed_now {
            self.tell_status(
                &shortened(
                    &one_line(&format!("{}: {reason}", registry.name)),
                    REASON_MOST,
                ),
                "wrong",
            );
        }
    }

    // ---- The registries view ----

    fn sources_asked(&self, method: &str, params: &Value) -> Result<Value> {
        let words = self.words;
        let asked = Asked::read(params)?;
        if asked.view != REGISTRIES {
            bail!("no sources view {:?}", asked.view);
        }
        match method {
            "sources/list" => Ok(sources::listed(&self.entries(), &[])),
            "sources/add" => self.add(&asked),
            "sources/update" => {
                let id = asked.id()?;
                if self.named.iter().any(|registry| registry.name == id) {
                    bail!("{}", words.in_settings);
                }
                // On the newest file: what another run changed meanwhile stays.
                self.added.change(|added| -> Result<()> {
                    let registry = added
                        .iter_mut()
                        .find(|registry| registry.name == id)
                        .with_context(|| words.gone)?;
                    if asked.fields.contains_key("namespace") {
                        registry.namespace = one_line(asked.text("namespace"));
                    }
                    if asked.fields.contains_key("username") {
                        registry.username = one_line(asked.text("username"));
                    }
                    match asked.fields.get("password") {
                        Some(FieldValue::Secret(name)) => {
                            registry.password_secret = Some(name.clone());
                        }
                        Some(FieldValue::Text(text)) if text.trim().is_empty() => {
                            registry.password_secret = None;
                        }
                        _ => {}
                    }
                    Ok(())
                })??;
                // Another account or namespace: the old login and read are not this one's.
                self.forget_login(id);
                {
                    let mut snapshot = self.snapshot();
                    snapshot.remove(id);
                    let _ = self.save_snapshot(&snapshot);
                }
                self.drop_probes(id);
                self.tell_changed(SERVICES);
                self.tell_changed(REGISTRIES);
                self.wake();
                Ok(json!({"note": words.changed}))
            }
            "sources/remove" => {
                let id = asked.id()?;
                if self.named.iter().any(|registry| registry.name == id) {
                    bail!("{}", words.in_settings);
                }
                self.added.change(|added| -> Result<()> {
                    let at = added
                        .iter()
                        .position(|registry| registry.name == id)
                        .with_context(|| words.gone)?;
                    added.remove(at);
                    Ok(())
                })??;
                self.forget_login(id);
                {
                    let mut snapshot = self.snapshot();
                    snapshot.remove(id);
                    let _ = self.save_snapshot(&snapshot);
                }
                self.drop_probes(id);
                self.tell_changed(SERVICES);
                self.tell_changed(REGISTRIES);
                Ok(json!({"note": words.removed}))
            }
            other => bail!("no method {other:?}"),
        }
    }

    /// `sources/add`: a name not taken, an http(s) address; read at once in the background.
    fn add(&self, asked: &Asked) -> Result<Value> {
        let words = self.words;
        let name = one_line(asked.text("name"));
        if name.is_empty() {
            bail!("{}", words.name_needed);
        }
        if name.contains(SEP) {
            bail!("{}", words.name_needed);
        }
        let address = one_line(asked.text("address"));
        if !nacos::is_address(&address) {
            bail!("{}", words.not_an_address);
        }
        let password_secret = match asked.fields.get("password") {
            Some(FieldValue::Secret(secret)) => Some(secret.clone()),
            _ => None,
        };
        let registry = Registry {
            name: name.clone(),
            address,
            namespace: one_line(asked.text("namespace")),
            username: one_line(asked.text("username")),
            password_secret,
            from_settings: false,
        };
        // On the newest file: a name another run took meanwhile is refused.
        self.added.change(|added| {
            let taken = self
                .named
                .iter()
                .chain(added.iter())
                .any(|one| one.name == name);
            if taken {
                bail!("{}", words.taken);
            }
            added.push(registry);
            Ok(())
        })??;
        // A login of one removed under this name, and still under way, is not this one's.
        self.forget_login(&name);
        self.tell_changed(SERVICES);
        self.tell_changed(REGISTRIES);
        self.wake();
        Ok(json!({"id": name, "note": words.added_reading}))
    }

    /// Whether `registry` is still one of the registries, as it was: same address, namespace,
    /// user and secret. Asked under the snapshot's lock, which `sources/update` and
    /// `sources/remove` clear it under, so no change slips in between.
    fn is_current(&self, registry: &Registry) -> bool {
        self.registries().iter().any(|each| each == registry)
    }

    /// Drops `name`'s login, and any login under way, so the next read logs in afresh.
    fn forget_login(&self, name: &str) {
        self.edits.fetch_add(1, Ordering::SeqCst);
        self.tokens().remove(name);
    }

    /// The registries as the sources view shows them.
    fn entries(&self) -> Vec<Entry> {
        let snapshot = self.snapshot().clone();
        let reading = self.reading().clone();
        let mut entries = Vec::new();
        for registry in self.registries() {
            let kept = snapshot.get(&registry.name);
            let (state, _) = self.registry_state(kept, reading.contains(&registry.name));
            let tone = if reading.contains(&registry.name) || kept.is_none() {
                "waiting"
            } else if kept.is_some_and(|kept| kept.failure.is_some()) {
                "wrong"
            } else {
                "fine"
            };
            let state = match kept.and_then(|kept| kept.failure.as_ref()) {
                Some(failure) => shortened(&format!("{state}: {failure}"), REASON_MOST),
                None => state,
            };
            let mut fields = vec![
                ("name".to_owned(), FieldValue::Text(registry.name.clone())),
                (
                    "address".to_owned(),
                    FieldValue::Text(registry.address.clone()),
                ),
                (
                    "namespace".to_owned(),
                    FieldValue::Text(registry.namespace.clone()),
                ),
                (
                    "username".to_owned(),
                    FieldValue::Text(registry.username.clone()),
                ),
            ];
            if let Some(secret) = &registry.password_secret {
                fields.push(("password".to_owned(), FieldValue::Secret(secret.clone())));
            }
            entries.push(Entry {
                id: registry.name.clone(),
                fields,
                from: if registry.from_settings {
                    sources::From::Settings
                } else {
                    sources::From::Here
                },
                state: Some((state, tone)),
                read: kept.and_then(|kept| kept.read_at),
                count: kept.map(|kept| u64::try_from(kept.services.len()).unwrap_or(u64::MAX)),
            });
        }
        entries
    }
}

/// The registries the setting `registries` names: `[{name, address, namespace?, username?}]`;
/// and what in it could not be read.
fn named_registries(setting: Option<&Value>, words: &Words) -> (Vec<Registry>, Vec<String>) {
    let mut registries: Vec<Registry> = Vec::new();
    let mut problems = Vec::new();
    let Some(setting) = setting else {
        return (registries, problems);
    };
    let Some(list) = setting.as_array() else {
        problems.push(words.setting_not_list.to_owned());
        return (registries, problems);
    };
    for (n, item) in list.iter().enumerate() {
        let text = |key: &str| {
            item.get(key)
                .and_then(Value::as_str)
                .map(one_line)
                .unwrap_or_default()
        };
        let name = text("name");
        let address = text("address");
        if name.is_empty() || name.contains(SEP) || !nacos::is_address(&address) {
            problems.push(ut_plugin_kit::text::fill(
                words.setting_entry_bad,
                &[("n", &(n + 1).to_string())],
            ));
            continue;
        }
        if registries.iter().any(|registry| registry.name == name) {
            problems.push(ut_plugin_kit::text::fill(
                words.setting_entry_twice,
                &[("name", &name)],
            ));
            continue;
        }
        registries.push(Registry {
            name,
            address,
            namespace: text("namespace"),
            username: text("username"),
            password_secret: None,
            from_settings: true,
        });
    }
    (registries, problems)
}

/// Whether a service matches a search: its name, group, an instance's address, or metadata.
fn found(service: &Service, query: &str) -> bool {
    let has = |text: &str| text.to_lowercase().contains(query);
    has(&service.name)
        || has(&service.group)
        || service
            .instances
            .iter()
            .any(|instance| has(&instance.address()) || has(&metadata_line(&instance.metadata)))
        || has(&metadata_line(&service.metadata))
}

/// Which filters a service is in: all, trouble, gRPC, no instances.
fn classes(registry: &str, service: &Service, probes: &Probes) -> [bool; 4] {
    let trouble = service.instances.iter().any(|instance| {
        !instance.healthy
            || !instance.enabled
            || probes
                .get(&kept::key(registry, service, instance))
                .is_some_and(probe_bad)
    });
    [
        true,
        trouble,
        service_looks_grpc(registry, service, probes),
        service.instances.is_empty(),
    ]
}

fn service_looks_grpc(registry: &str, service: &Service, probes: &Probes) -> bool {
    service.instances.iter().any(|instance| {
        looks_grpc(
            instance,
            probes.get(&kept::key(registry, service, instance)),
        )
    })
}

/// Whether a probe found the instance not serving, or could not ask it.
fn probe_bad(probe: &Probe) -> bool {
    matches!(probe.health, Health::NotServing | Health::Failed { .. })
}

/// The metadata's value for `names`, any case.
fn meta<'a>(metadata: &'a BTreeMap<String, String>, names: &[&str]) -> Option<&'a str> {
    metadata
        .iter()
        .find(|(key, _)| names.iter().any(|name| key.eq_ignore_ascii_case(name)))
        .map(|(_, value)| value.trim())
}

/// Whether an instance speaks gRPC: its metadata says so, or a probe found a gRPC server.
fn looks_grpc(instance: &Instance, probe: Option<&Probe>) -> bool {
    let said = meta(&instance.metadata, &["protocol"]).is_some_and(|protocol| {
        ["grpc", "tri", "triple"]
            .iter()
            .any(|name| protocol.eq_ignore_ascii_case(name))
    }) || meta(&instance.metadata, &["gRPC_port", "grpc.port"]).is_some();
    said || probe.is_some_and(|probe| probe.health.answered())
}

/// Where an instance is probed, and whether over TLS: its metadata's gRPC port when it names one,
/// else its port; TLS when its metadata says so.
fn target_of(instance: &Instance) -> (String, bool) {
    let port = meta(&instance.metadata, &["gRPC_port", "grpc.port"])
        .and_then(|port| port.parse::<u16>().ok())
        .unwrap_or(instance.port);
    let tls = meta(&instance.metadata, &["tls", "secure", "ssl"])
        .is_some_and(|value| value.eq_ignore_ascii_case("true"));
    let address = Instance {
        port,
        ..instance.clone()
    }
    .address();
    (address, tls)
}

/// A service by `GROUP@@name` in a registry's read.
fn find_service<'a>(kept: Option<&'a Kept>, grouped: &str) -> Option<&'a Service> {
    let (group, name) = grouped.split_once("@@")?;
    kept?
        .services
        .iter()
        .find(|service| service.group == group && service.name == name)
}

/// A detail's field.
fn field(label: &str, value: impl Into<Value>) -> Value {
    json!({"label": label, "value": value.into()})
}

/// Metadata as one line: `key=value, …`.
pub fn metadata_line(metadata: &BTreeMap<String, String>) -> String {
    metadata
        .iter()
        .map(|(key, value)| format!("{}={}", grpc::clean(key, 100), grpc::clean(value, 200)))
        .collect::<Vec<_>>()
        .join(", ")
}

/// A probe's methods as details show them.
fn methods_text(methods: &Methods, words: &Words) -> String {
    match methods {
        Methods::Listed { services, cut } => {
            let mut text = String::new();
            for served in services {
                if !text.is_empty() {
                    text.push_str("\n\n");
                }
                text.push_str(&served.name);
                if served.methods.is_empty() {
                    text.push_str("\n  ");
                    text.push_str(words.no_methods);
                }
                for method in &served.methods {
                    text.push_str("\n  ");
                    text.push_str(&method.shown());
                }
            }
            if services.is_empty() {
                text.push_str(words.no_services);
            }
            if *cut {
                text.push_str("\n\n");
                text.push_str(words.services_cut);
            }
            text
        }
        Methods::NoReflection => words.no_reflection.to_owned(),
        Methods::Failed { reason } => format!("{}: {reason}", words.reflection_failed),
        Methods::NotAsked => words.not_asked.to_owned(),
    }
}

pub fn now() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

/// A time as details show it, in local time.
fn when(at: i64) -> String {
    chrono::DateTime::from_timestamp_millis(at)
        .map(|at| {
            at.with_timezone(&chrono::Local)
                .format("%Y-%m-%d %H:%M:%S")
                .to_string()
        })
        .unwrap_or_default()
}

/// The plugin as the protocol's loop holds it: shared with the reading and probing threads.
struct Shared(Arc<Plugin>);

impl rpc::Plugin for Shared {
    fn manifest(&self) -> Value {
        self.0.manifest_of()
    }

    fn answer(&self, method: &str, params: &Value) -> std::result::Result<Value, Refusal> {
        let plugin = &self.0;
        // A run for agents probes nothing and never writes the plugin's files. Held here, not
        // left to what UnifyTerm asks of it.
        if !plugin.hello.person_acts() && (method == "action/run" || method.starts_with("sources/"))
        {
            return Err(anyhow::anyhow!("{}", plugin.words.agents_only_read).into());
        }
        // A run that reads when asked reads what is old before it answers from it.
        if matches!(
            method,
            "rows/list" | "row/get" | "stats/get" | "sources/list"
        ) {
            plugin.read_if_old();
        }
        match method {
            "rows/list" => Ok(plugin.rows(params)?),
            "row/get" => Ok(plugin.row(params)?),
            "stats/get" if plugin.hello.host_at_least(0, 25) => Ok(plugin.stats(params)?),
            "action/run" => Ok(plugin.act(params)?),
            "tool/call" => Ok(tools::call(plugin, params)),
            method @ ("sources/list" | "sources/add" | "sources/update" | "sources/remove")
                if plugin.hello.host_at_least(0, 21) =>
            {
                Ok(plugin.sources_asked(method, params)?)
            }
            other => Err(Refusal::no_method(other)),
        }
    }

    /// For the web page: registries read when asked, probes as asked, nothing told, the
    /// registries and the probes changed on the newest files.
    fn knows_web(&self) -> bool {
        true
    }

    fn start(self: Arc<Self>) {
        let plugin = Arc::clone(&self.0);
        let (wake, woken) = std::sync::mpsc::channel();
        *plugin.wake.lock().unwrap_or_else(PoisonError::into_inner) = Some(wake);
        for problem in &plugin.problems {
            plugin.peer.status(problem, "wrong");
        }
        std::thread::spawn(move || {
            loop {
                plugin.read_all();
                if !rpc::rest(&woken, plugin.settings.refresh) {
                    return;
                }
            }
        });
    }
}

fn main() {
    rpc::serve("discovery", |hello, peer| {
        Shared(Arc::new(Plugin::greeted(hello, peer)))
    });
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn instance(port: u16, healthy: bool, enabled: bool, protocol: &str) -> Instance {
        let mut metadata = BTreeMap::new();
        if !protocol.is_empty() {
            metadata.insert("protocol".to_owned(), protocol.to_owned());
        }
        Instance {
            ip: "10.0.0.1".into(),
            port,
            healthy,
            enabled,
            weight: 1.0,
            cluster: "DEFAULT".into(),
            metadata,
        }
    }

    fn service(name: &str, instances: Vec<Instance>) -> Service {
        Service {
            name: name.into(),
            group: "G".into(),
            protect: 0.0,
            metadata: BTreeMap::new(),
            instances,
        }
    }

    /// Every metadata key the README names does what it says, in any case.
    #[test]
    fn metadata_says_grpc_its_port_and_tls() {
        let with = |pairs: &[(&str, &str)]| {
            let mut instance = instance(9000, true, true, "");
            for (key, value) in pairs {
                instance
                    .metadata
                    .insert((*key).to_owned(), (*value).to_owned());
            }
            instance
        };
        for protocol in ["grpc", "GRPC", "tri", "Triple"] {
            assert!(
                looks_grpc(&with(&[("protocol", protocol)]), None),
                "{protocol}"
            );
        }
        for protocol in ["http", "dubbo", ""] {
            assert!(
                !looks_grpc(&with(&[("protocol", protocol)]), None),
                "{protocol}"
            );
        }
        for key in ["gRPC_port", "grpc.port", "GRPC_PORT"] {
            let instance = with(&[(key, "9100")]);
            assert!(looks_grpc(&instance, None), "{key}");
            assert_eq!(
                target_of(&instance),
                ("10.0.0.1:9100".to_owned(), false),
                "{key}"
            );
        }
        // A port that is not one: the instance's own.
        assert_eq!(target_of(&with(&[("gRPC_port", "x")])).0, "10.0.0.1:9000");
        for key in ["tls", "secure", "SSL"] {
            assert!(target_of(&with(&[(key, "TRUE")])).1, "{key}");
            assert!(!target_of(&with(&[(key, "false")])).1, "{key}");
        }
    }

    /// The filters' counts are the services each filter shows, whatever the search, with one
    /// registry or two.
    #[test]
    fn each_count_is_what_its_filter_shows() {
        let folder = tempfile::tempdir().expect("a folder");
        for registries in [
            json!([{"name": "a", "address": "http://192.0.2.1:8848"}]),
            json!([{"name": "a", "address": "http://192.0.2.1:8848"},
                   {"name": "b", "address": "http://192.0.2.2:8848"}]),
        ] {
            let hello = Hello::read(&json!({
                "protocol": 1, "host": {"version": "0.30.0"}, "locale": "en",
                "dataDir": folder.path(), "settings": {"registries": registries}
            }));
            let plugin = Plugin::greeted(&hello, Peer::default());
            let services = vec![
                service("grpc-ok", vec![instance(1, true, true, "grpc")]),
                service("grpc-down", vec![instance(2, false, true, "tri")]),
                service("http-off", vec![instance(3, true, false, "")]),
                service("empty", Vec::new()),
                service("http-ok", vec![instance(4, true, true, "")]),
            ];
            for registry in plugin.registries() {
                plugin.snapshot().insert(
                    registry.name.clone(),
                    Kept {
                        services: services.clone(),
                        read_at: Some(1),
                        ..Kept::default()
                    },
                );
            }
            // A probe that found one not serving: trouble, and gRPC by the probe.
            let probed = &services[4];
            let probe = Probe {
                at: 1,
                address: String::new(),
                tls: false,
                health: Health::NotServing,
                methods: Methods::NotAsked,
            };
            plugin
                .probes
                .change(|probes| probes.insert(kept::key("a", probed, &probed.instances[0]), probe))
                .expect("kept");
            for query in [None, Some("grpc"), Some("ok"), Some("nothing")] {
                let mut seen = Vec::new();
                for (at, filter) in plugin.words.filters.iter().enumerate() {
                    let answer = plugin
                        .rows(&json!({"view": SERVICES, "filter": filter, "query": query}))
                        .expect("rows");
                    let shown = answer["rows"]
                        .as_array()
                        .expect("rows")
                        .iter()
                        .filter(|row| row["id"].as_str().is_some_and(|id| id.starts_with('s')))
                        .count();
                    assert_eq!(
                        answer["counts"][filter], shown,
                        "{filter} {query:?}: {answer}"
                    );
                    seen.push((at, shown));
                    // The tree holds: ids once each, every parent in the same answer.
                    let rows = answer["rows"].as_array().expect("rows");
                    let ids: BTreeSet<&str> =
                        rows.iter().filter_map(|row| row["id"].as_str()).collect();
                    assert_eq!(ids.len(), rows.len(), "{answer}");
                    assert!(
                        rows.iter()
                            .filter_map(|row| row["parent"].as_str())
                            .all(|parent| ids.contains(parent)),
                        "{answer}"
                    );
                }
                // All is the sum of what any filter could hold.
                assert!(
                    seen.iter().all(|(_, shown)| *shown <= seen[0].1),
                    "{seen:?}"
                );
            }
        }
    }
}
