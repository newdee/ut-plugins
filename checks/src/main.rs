//! UnifyTerm's checks plugin: health checks of sites and ports (HTTP, TCP, TLS) on a timer while
//! UnifyTerm runs, the certificates they serve and the domains they are under, with the days
//! left; a notice when one goes down, comes back, or nears its end. It changes nothing anywhere.
//! The design: `docs/design-checks.md`.

mod domains;
mod history;
mod model;
mod probe;
mod tls;
mod view;
mod words;

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt::Write as _;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use anyhow::{Context as _, Result, bail};
use serde_json::{Value, json};
use ut_plugin_kit::kept::Kept as KeptFile;
use ut_plugin_kit::rpc::{self, Hello, Peer, Refusal};
use ut_plugin_kit::sources::{self, Asked, Entry, FieldValue};
use ut_plugin_kit::text::{by_count, fill, one_line};

use crate::domains::Bootstrap;
use crate::history::{History, Registration, Served};
use crate::model::{ADDED_FILE, CHECKS_MOST, Check, Kind, SEP};
use crate::probe::Setting;
use crate::words::Words;

const LIST: &str = "list";
const CHECKS: &str = "checks";
const CERTIFICATES: &str = "certificates";
const DOMAINS: &str = "domains";
/// The most checks run at once.
const AT_ONCE: usize = 8;
/// How often the timer looks for checks due.
const TICK: Duration = Duration::from_secs(1);
/// How often the domains are looked at.
const DOMAINS_TICK: Duration = Duration::from_mins(1);
const SECRET_WITHIN: Duration = Duration::from_secs(5);
const OPEN_WITHIN: Duration = Duration::from_secs(10);
/// A domain read again after a day, or after an hour when it could not be read.
const DOMAIN_EVERY_MS: i64 = 24 * 60 * 60 * 1000;
const DOMAIN_RETRY_MS: i64 = 60 * 60 * 1000;
/// IANA's bootstrap file read again after a week.
const BOOTSTRAP_EVERY_MS: i64 = 7 * 24 * 60 * 60 * 1000;
/// Each RDAP or WHOIS question's time.
const DOMAIN_WITHIN: Duration = Duration::from_secs(10);
/// Days left under which a certificate or a domain is expiring.
const EXPIRING_DAYS: i64 = 30;
/// Days left under which it is red.
const URGENT_DAYS: i64 = 7;
const SLOW_DEFAULT: u64 = 2000;

fn guard<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn now_millis() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

pub struct Plugin {
    words: &'static Words,
    peer: Peer,
    hello: Hello,
    folder: Option<PathBuf>,
    named: Vec<Check>,
    problems: Vec<String>,
    /// The checks added, kept in the folder and shared with the other runs.
    added: KeptFile<Vec<Check>>,
    /// What this run found. The window's run keeps it in `history.json`; another run keeps it
    /// in memory, shown over the window's file where it is newer.
    history: Mutex<History>,
    /// Held while the history is copied and written: the writes land in the order of the copies.
    saving: Mutex<()>,
    /// Checks being run now.
    running: Mutex<HashSet<String>>,
    in_flight: AtomicUsize,
    /// When each check is due next (milliseconds); absent: now.
    due: Mutex<HashMap<String, i64>>,
    wake: Mutex<Option<Sender<()>>>,
    wake_domains: Mutex<Option<Sender<()>>>,
    /// Domains to read now, whatever their age (`R` in the domains view).
    domains_now: Mutex<bool>,
    slow_ms: u64,
    extra_roots: Option<PathBuf>,
    bootstrap_url: String,
    whois_root: String,
    user_agent: String,
}

impl Plugin {
    fn greeted(hello: &Hello, peer: Peer) -> Self {
        let words = Words::of(hello.chinese());
        let folder = hello.data_dir.clone();
        let (named, mut problems) = model::named(hello.settings.get("checks"), words);
        let load = |file: &str| folder.as_ref().map(|dir| dir.join(file));
        let added_file: KeptFile<Vec<Check>> = KeptFile::new(load(ADDED_FILE));
        let (added, past) = model::kept(&named, added_file.get(), words);
        problems.extend(past);
        let all: Vec<Check> = named.iter().chain(added.iter()).cloned().collect();
        // The window's run goes on from its file; another run starts with nothing of its own.
        let history = Self::history_of(
            load(history::FILE)
                .filter(|_| hello.owns_window())
                .map(|path| ut_plugin_kit::state::load(&path))
                .unwrap_or_default(),
            &all,
        );
        let setting = |key: &str, default: &str| {
            hello
                .settings
                .get(key)
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|text| !text.is_empty())
                .unwrap_or(default)
                .to_owned()
        };
        Self {
            words,
            peer,
            folder,
            named,
            problems,
            added: added_file,
            history: Mutex::new(history),
            saving: Mutex::new(()),
            running: Mutex::new(HashSet::new()),
            in_flight: AtomicUsize::new(0),
            due: Mutex::new(HashMap::new()),
            wake: Mutex::new(None),
            wake_domains: Mutex::new(None),
            domains_now: Mutex::new(false),
            slow_ms: hello.number("slow_ms", SLOW_DEFAULT, 1, 60_000),
            extra_roots: Some(setting("ca_file", ""))
                .filter(|path| !path.is_empty())
                .map(PathBuf::from),
            bootstrap_url: setting("rdap_bootstrap", domains::BOOTSTRAP),
            whois_root: setting("whois_server", domains::WHOIS_ROOT),
            user_agent: format!("unifyterm-checks/{}", env!("CARGO_PKG_VERSION")),
            hello: hello.clone(),
        }
    }

    /// The window's run: it checks on its timer and tells the window. Every other run (agents,
    /// the web page) checks when asked and tells nothing.
    fn watches(&self) -> bool {
        !self.hello.reads_when_asked()
    }

    /// Every check: the settings' first, then those added (by any run: the newest file, read as
    /// `model::kept` reads it, so every run sees the same checks).
    fn checks(&self) -> Vec<Check> {
        let mut all = self.named.clone();
        all.extend(model::kept(&self.named, self.added.get(), self.words).0);
        all
    }

    /// What is known: the window's run's own; another run's, as the window's run last saved it,
    /// with what this run found itself where that is newer.
    fn kept(&self) -> History {
        let (Some(dir), false) = (&self.folder, self.hello.owns_window()) else {
            return guard(&self.history).clone();
        };
        let mut known = Self::history_of(
            ut_plugin_kit::state::load(&dir.join(history::FILE)),
            &self.checks(),
        );
        let own = guard(&self.history);
        let last = |kept: &history::Kept| kept.points.last().map_or(i64::MIN, |point| point.at);
        for (name, mine) in &own.checks {
            if known
                .checks
                .get(name)
                .is_none_or(|theirs| last(theirs) < last(mine))
            {
                known.checks.insert(name.clone(), mine.clone());
            }
        }
        for (place, mine) in &own.certificates {
            if known
                .certificates
                .get(place)
                .is_none_or(|theirs| theirs.at < mine.at)
            {
                known.certificates.insert(place.clone(), mine.clone());
            }
        }
        for (name, mine) in &own.domains {
            if known
                .domains
                .get(name)
                .is_none_or(|theirs| theirs.at < mine.at)
            {
                known.domains.insert(name.clone(), mine.clone());
            }
        }
        drop(own);
        Self::history_of(known, &self.checks())
    }

    /// Where nothing checks on a timer: starts each check not checked within its time (as far
    /// as this run or the window's file knows), at most [`AT_ONCE`] running; its rows say
    /// "checking" until it ends.
    fn check_if_old(self: &Arc<Self>) {
        if self.watches() {
            return;
        }
        let known = self.kept();
        let now = now_millis();
        for check in self.checks() {
            if check.kind == Kind::Domain || self.in_flight.load(Ordering::SeqCst) >= AT_ONCE {
                continue;
            }
            let every = i64::try_from(check.every_seconds())
                .unwrap_or(i64::MAX)
                .saturating_mul(1000);
            let old = known
                .checks
                .get(&check.name)
                .and_then(|kept| kept.points.last())
                .is_none_or(|point| now - point.at >= every);
            if old && guard(&self.running).insert(check.name.clone()) {
                self.start_one(check);
            }
        }
    }

    fn save<T: serde::Serialize>(&self, file: &str, value: &T) -> Result<()> {
        let dir = self.folder.as_ref().with_context(|| self.words.no_folder)?;
        ut_plugin_kit::state::save(&dir.join(file), value)
    }

    /// Writes `history.json`: the window's run's only (another run keeps what it found in
    /// memory; the window's history is not overwritten with it).
    fn save_history(&self) {
        if !self.hello.owns_window() {
            return;
        }
        let _one_at_a_time = guard(&self.saving);
        let history = guard(&self.history).clone();
        let _ = self.save(history::FILE, &history);
    }

    /// The header a check sends, from UnifyTerm's secrets or the environment.
    fn header(&self, check: &Check) -> Result<Option<String>> {
        let words = self.words;
        let header = if let Some(name) = &check.header_secret {
            match self.peer.secret(name, SECRET_WITHIN) {
                Ok(Some(value)) => value,
                Ok(None) => bail!("{}", words.secret_gone),
                Err(error) => bail!("{}: {error:#}", words.secret_unread),
            }
        } else if let Some(variable) = &check.header_env {
            std::env::var(variable)
                .ok()
                .with_context(|| fill(words.env_unset, &[("name", variable)]))?
        } else {
            return Ok(None);
        };
        match header.split_once(':') {
            Some((name, _)) if !name.trim().is_empty() && !name.contains(char::is_whitespace) => {
                Ok(Some(header))
            }
            _ => bail!("{}", words.header_bad),
        }
    }

    // ---- Running the checks ----

    /// Starts every check that is due, at most [`AT_ONCE`] running.
    fn run_due(self: &Arc<Self>, all: bool) {
        let now = now_millis();
        let checks = self.checks();
        let names: HashSet<String> = checks.iter().map(|one| one.name.clone()).collect();
        guard(&self.due).retain(|name, _| names.contains(name));
        // A check another run removed leaves nothing behind for a later one of its name.
        guard(&self.history)
            .checks
            .retain(|name, _| names.contains(name));
        for check in checks {
            if check.kind == Kind::Domain || self.in_flight.load(Ordering::SeqCst) >= AT_ONCE {
                continue;
            }
            let due = guard(&self.due).get(&check.name).copied().unwrap_or(0);
            if !all && due > now {
                continue;
            }
            if !guard(&self.running).insert(check.name.clone()) {
                continue;
            }
            self.start_one(check);
        }
    }

    fn start_one(self: &Arc<Self>, check: Check) {
        self.in_flight.fetch_add(1, Ordering::SeqCst);
        let plugin = Arc::clone(self);
        std::thread::spawn(move || {
            plugin.run_one(&check);
            guard(&plugin.running).remove(&check.name);
            plugin.in_flight.fetch_sub(1, Ordering::SeqCst);
            plugin.wake();
        });
    }

    /// Runs `check` once and takes in what it found.
    fn run_one(&self, check: &Check) {
        let now = now_millis();
        let every = i64::try_from(check.every_seconds())
            .unwrap_or(i64::MAX)
            .saturating_mul(1000);
        guard(&self.due).insert(check.name.clone(), now.saturating_add(every));
        let (outcome, chain) = match self.header(check) {
            Ok(header) => {
                let setting = Setting {
                    proxy: self.hello.proxy.as_deref(),
                    user_agent: &self.user_agent,
                    header: header.as_deref(),
                    extra_roots: self.extra_roots.as_deref(),
                };
                probe::run(check, &setting, now)
            }
            Err(error) => (
                probe::Outcome {
                    at: now,
                    error: Some(one_line(&format!("{error:#}"))),
                    ..probe::Outcome::default()
                },
                None,
            ),
        };
        self.take(check, outcome, chain);
    }

    /// Keeps what a run found, and tells what it calls for.
    fn take(&self, check: &Check, outcome: probe::Outcome, chain: Option<tls::Chain>) {
        let words = self.words;
        let error = outcome.error.clone().unwrap_or_default();
        let at = outcome.at;
        let mut notices = Vec::new();
        {
            let mut history = guard(&self.history);
            // A check removed or changed while it ran: what it found is not the listed one's.
            // Asked under the history's lock, which a removal takes after unlisting it.
            if !self.checks().contains(check) {
                return;
            }
            let kept = history.checks.entry(check.name.clone()).or_default();
            let down_since = kept
                .changes
                .last()
                .filter(|change| !change.up)
                .map(|change| change.at);
            match kept.take(outcome) {
                Some(false) => {
                    notices.push((fill(words.went_down, &[("name", &check.name)]), error));
                }
                Some(true) => {
                    let body = down_since
                        .map(|since| fill(words.down_for, &[("for", &view::lasted(at - since))]))
                        .unwrap_or_default();
                    notices.push((fill(words.came_up, &[("name", &check.name)]), body));
                }
                None => {}
            }
            if let (Some(chain), Some((host, port))) = (chain, check.host_port()) {
                let place = format!("{host}:{port}");
                if let Some(leaf) = chain.certificates.first() {
                    let days = tls::days_left(leaf.not_after, at);
                    let key = format!("cert{SEP}{place}{SEP}{}", leaf.not_after);
                    if history::passed(&mut history.told, &key, days).is_some() {
                        let title = if days < 0 {
                            fill(words.cert_ended, &[("host", &place)])
                        } else {
                            fill(
                                words.cert_ends,
                                &[("host", &place), ("days", &days.to_string())],
                            )
                        };
                        notices.push((title, String::new()));
                    }
                }
                history.certificates.insert(place, Served { at, chain });
            }
        }
        if self.watches() {
            for (title, body) in notices {
                self.peer.notify(
                    "notify",
                    &json!({"view": CHECKS, "title": title, "body": body}),
                );
            }
        }
        self.told();
    }

    /// Tells UnifyTerm the views changed: the rows, the tab's count, the status line.
    fn told(&self) {
        if !self.watches() {
            return;
        }
        for one in [LIST, CHECKS, CERTIFICATES, DOMAINS] {
            self.peer.changed(one, None);
        }
        let (down, expiring) = self.trouble_counts();
        self.peer.notify(
            "badge",
            &json!({"view": CHECKS, "count": u32::try_from(down).unwrap_or(u32::MAX)}),
        );
        let words = self.words;
        let count = self.checks().len();
        let mut line = format!(
            "{count} {}",
            by_count(count, words.check_one, words.checks_many)
        );
        if down > 0 {
            let _ = write!(line, " · {down} {}", words.down);
        }
        if expiring > 0 {
            let _ = write!(line, " · {expiring} {}", words.expiring);
        }
        for problem in &self.problems {
            let _ = write!(line, " · {problem}");
        }
        let tone = if down > 0 || !self.problems.is_empty() {
            "wrong"
        } else {
            "fine"
        };
        self.peer.status(&line, tone);
    }

    fn wake(&self) {
        if let Some(wake) = guard(&self.wake).as_ref() {
            let _ = wake.send(());
        }
    }

    // ---- Domains ----

    /// The history as both runs take it from the plugin's folder: only what `checks` use (one
    /// taken out leaves nothing behind for a later check of its name, host or domain), and each
    /// check's points and changes within their bounds (a file edited by hand).
    fn history_of(mut history: History, checks: &[Check]) -> History {
        let places: HashSet<String> = checks
            .iter()
            .filter(|check| check.has_certificate())
            .filter_map(Check::host_port)
            .map(|(host, port)| format!("{host}:{port}"))
            .collect();
        let domains = Self::domain_names(checks);
        history
            .checks
            .retain(|name, _| checks.iter().any(|check| &check.name == name));
        for kept in history.checks.values_mut() {
            kept.bound();
        }
        history
            .certificates
            .retain(|place, _| places.contains(place));
        history.domains.retain(|name, _| domains.contains_key(name));
        history.told.retain(|key| {
            let mut parts = key.split(SEP);
            match (parts.next(), parts.next()) {
                (Some("cert"), Some(place)) => places.contains(place),
                (Some("domain"), Some(name)) => domains.contains_key(name),
                _ => false,
            }
        });
        history
    }

    /// The registrable domains of the checks, each with the checks under it.
    fn domain_names(checks: &[Check]) -> BTreeMap<String, Vec<String>> {
        let mut found: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for check in checks {
            if let Some(domain) = check
                .host_name()
                .and_then(|host| domains::registrable(&host))
            {
                found.entry(domain).or_default().push(check.name.clone());
            }
        }
        found
    }

    /// Reads the domains that are due (all of them when asked), one at a time.
    fn read_domains(&self) {
        let all = std::mem::take(&mut *guard(&self.domains_now));
        let names = Self::domain_names(&self.checks());
        let now = now_millis();
        let due: Vec<String> = {
            let history = guard(&self.history);
            names
                .keys()
                .filter(|name| {
                    all || history.domains.get(*name).is_none_or(|known| {
                        let every = if known.error.is_some() {
                            DOMAIN_RETRY_MS
                        } else {
                            DOMAIN_EVERY_MS
                        };
                        now - known.at >= every
                    })
                })
                .cloned()
                .collect()
        };
        if due.is_empty() {
            return;
        }
        let agent: ureq::Agent = {
            let mut config = ureq::Agent::config_builder()
                .http_status_as_error(false)
                .timeout_global(Some(DOMAIN_WITHIN))
                .user_agent(&self.user_agent);
            // Said both ways: ureq's default takes a proxy from the environment (`ALL_PROXY`, …).
            if ut_plugin_kit::address::is_loopback(&self.bootstrap_url) {
                config = config.proxy(None);
            } else if let Some(proxy) = self
                .hello
                .proxy
                .as_deref()
                .and_then(|proxy| ureq::Proxy::new(proxy).ok())
            {
                config = config.proxy(Some(proxy));
            }
            config.build().into()
        };
        let bootstrap = self.bootstrap(&agent, now);
        for name in due {
            let read = domains::read(&agent, &bootstrap, &self.whois_root, &name, DOMAIN_WITHIN);
            let at = now_millis();
            let registration = match read {
                Ok(domain) => Registration {
                    at,
                    domain: Some(domain),
                    error: None,
                },
                Err(error) => Registration {
                    at,
                    domain: guard(&self.history)
                        .domains
                        .get(&name)
                        .and_then(|known| known.domain.clone()),
                    error: Some(one_line(&format!("{error:#}"))),
                },
            };
            self.take_domain(&name, registration);
        }
        self.save_history();
        self.told();
    }

    /// IANA's bootstrap file: as kept when it is not a week old, else read again (kept as it was
    /// when it cannot be).
    fn bootstrap(&self, agent: &ureq::Agent, now: i64) -> Bootstrap {
        let kept = guard(&self.history).bootstrap.clone();
        if !kept.services.is_empty() && now - kept.at < BOOTSTRAP_EVERY_MS {
            return kept;
        }
        let read = agent
            .get(&self.bootstrap_url)
            .call()
            .ok()
            .filter(|answer| answer.status().is_success())
            .and_then(|mut answer| {
                answer
                    .body_mut()
                    .with_config()
                    .limit(4 * 1024 * 1024)
                    .read_to_vec()
                    .ok()
            })
            .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok());
        match read {
            Some(answer) => {
                let mut bootstrap = Bootstrap::of(&answer);
                bootstrap.at = now;
                guard(&self.history).bootstrap = bootstrap.clone();
                bootstrap
            }
            None => kept,
        }
    }

    fn take_domain(&self, name: &str, registration: Registration) {
        let words = self.words;
        let mut notice = None;
        {
            let mut history = guard(&self.history);
            if let Some(ends) = registration.domain.as_ref().and_then(|domain| domain.ends) {
                let days = tls::days_left(ends, registration.at);
                let key = format!("domain{SEP}{name}{SEP}{ends}");
                if history::passed(&mut history.told, &key, days).is_some() {
                    notice = Some(if days < 0 {
                        fill(words.domain_ended, &[("domain", name)])
                    } else {
                        fill(
                            words.domain_ends,
                            &[("domain", name), ("days", &days.to_string())],
                        )
                    });
                }
            }
            history.domains.insert(name.to_owned(), registration);
        }
        if let Some(title) = notice
            && self.watches()
        {
            self.peer.notify(
                "notify",
                &json!({"view": DOMAINS, "title": title, "body": ""}),
            );
        }
    }

    // ---- Actions ----

    fn act(self: &Arc<Self>, params: &Value) -> Result<Value> {
        let words = self.words;
        let action = rpc::text(params, "action")?;
        let item = params
            .get("item")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let marked: Vec<String> = params
            .get("items")
            .and_then(Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .filter_map(Value::as_str)
                    .map(str::to_owned)
                    .collect()
            })
            .unwrap_or_default();
        match action {
            "check_now" => {
                let ids = if marked.is_empty() {
                    vec![item.to_owned()]
                } else {
                    marked
                };
                let checks = self.checks();
                let mut chosen: Vec<Check> = Vec::new();
                for id in &ids {
                    let parts: Vec<&str> = id.split(SEP).collect();
                    let found: Vec<&Check> = match parts.as_slice() {
                        ["c", name] => checks.iter().filter(|one| one.name == *name).collect(),
                        ["g", group] => checks.iter().filter(|one| one.group == *group).collect(),
                        _ => Vec::new(),
                    };
                    chosen.extend(
                        found
                            .into_iter()
                            .filter(|one| one.kind != Kind::Domain)
                            .cloned(),
                    );
                }
                if chosen.is_empty() {
                    bail!("{}", words.on_a_check);
                }
                if self.watches() {
                    for check in &chosen {
                        guard(&self.due).insert(check.name.clone(), 0);
                    }
                    self.wake();
                } else {
                    for check in &chosen {
                        if guard(&self.running).insert(check.name.clone()) {
                            self.start_one(check.clone());
                        }
                    }
                }
                Ok(json!({"note": fill(words.checking, &[("count", &chosen.len().to_string())])}))
            }
            "check_all" => {
                if self.watches() {
                    guard(&self.due).clear();
                    self.wake();
                } else {
                    self.run_due(true);
                }
                let count = self
                    .checks()
                    .iter()
                    .filter(|one| one.kind != Kind::Domain)
                    .count();
                Ok(json!({"note": fill(words.checking, &[("count", &count.to_string())])}))
            }
            "read_domains" => {
                *guard(&self.domains_now) = true;
                if let Some(wake) = guard(&self.wake_domains).as_ref() {
                    let _ = wake.send(());
                } else {
                    // No timer's thread here: read in one of its own (a read takes seconds).
                    let plugin = Arc::clone(self);
                    std::thread::spawn(move || plugin.read_domains());
                }
                let count = Self::domain_names(&self.checks()).len();
                Ok(json!({"note": fill(words.reading_domains, &[("count", &count.to_string())])}))
            }
            "open" => {
                let name = item
                    .strip_prefix(&format!("c{SEP}"))
                    .with_context(|| words.on_a_check)?;
                let check = self
                    .checks()
                    .into_iter()
                    .find(|one| one.name == name)
                    .with_context(|| words.gone)?;
                if check.kind != Kind::Http {
                    bail!("{}", words.not_http);
                }
                self.peer.open(&check.target, OPEN_WITHIN)?;
                Ok(json!({}))
            }
            other => bail!("no action {other:?}"),
        }
    }

    // ---- The list of checks (sources) ----

    fn sources_asked(&self, method: &str, params: &Value) -> Result<Value> {
        let words = self.words;
        let asked = Asked::read(params)?;
        if asked.view != LIST {
            bail!("no sources view {:?}", asked.view);
        }
        match method {
            "sources/list" => Ok(sources::listed(&self.entries(), &[])),
            "sources/add" => self.add(&asked),
            "sources/update" => {
                let id = asked.id()?.to_owned();
                if self.named.iter().any(|one| one.name == id) {
                    bail!("{}", words.in_settings);
                }
                let before = self
                    .added
                    .get()
                    .into_iter()
                    .find(|one| one.name == id)
                    .with_context(|| words.gone)?;
                let changed = model::normalized(self.changed(&before, &asked)?);
                model::sound(&changed, words)?;
                self.folder.as_ref().with_context(|| words.no_folder)?;
                // On the newest file: what another run changed meanwhile stays.
                self.added.change(|added| -> Result<()> {
                    let one = added
                        .iter_mut()
                        .find(|one| one.name == id)
                        .with_context(|| words.gone)?;
                    *one = changed.clone();
                    Ok(())
                })??;
                if self.watches() {
                    guard(&self.due).insert(id, 0);
                    self.wake();
                } else if changed.kind != Kind::Domain {
                    self.run_one(&changed);
                }
                self.told();
                Ok(json!({"note": words.changed}))
            }
            "sources/remove" => {
                let id = asked.id()?.to_owned();
                if self.named.iter().any(|one| one.name == id) {
                    bail!("{}", words.in_settings);
                }
                self.folder.as_ref().with_context(|| words.no_folder)?;
                self.added.change(|added| -> Result<()> {
                    let at = added
                        .iter()
                        .position(|one| one.name == id)
                        .with_context(|| words.gone)?;
                    added.remove(at);
                    Ok(())
                })??;
                guard(&self.history).checks.remove(&id);
                self.save_history();
                self.told();
                Ok(json!({"note": words.removed}))
            }
            other => bail!("no method {other:?}"),
        }
    }

    /// A number field: none when not given; refused when not a number.
    fn number_of(&self, asked: &Asked, field: &str, label: &str) -> Result<Option<u64>> {
        let text = asked.text(field).trim();
        if text.is_empty() {
            return Ok(None);
        }
        text.parse()
            .map(Some)
            .map_err(|_| anyhow::anyhow!("{}", fill(self.words.number_bad, &[("field", label)])))
    }

    /// `before` with the fields `asked` gives.
    fn changed(&self, before: &Check, asked: &Asked) -> Result<Check> {
        let words = self.words;
        let mut check = before.clone();
        for (field, into) in [
            ("target", &mut check.target),
            ("group", &mut check.group),
            ("method", &mut check.method),
            ("expect", &mut check.expect),
            ("contains", &mut check.contains),
        ] {
            if asked.fields.contains_key(field) {
                asked.text(field).clone_into(into);
            }
        }
        if asked.fields.contains_key("kind") {
            check.kind = Kind::of(asked.text("kind")).with_context(|| words.kind_choice)?;
        }
        if asked.fields.contains_key("insecure") {
            check.insecure = asked.text("insecure") == "yes";
        }
        if let Some(every) = self.number_of(asked, "every", words.every)? {
            check.every = every;
        }
        if let Some(timeout) = self.number_of(asked, "timeout", words.timeout)? {
            check.timeout = timeout;
        }
        match asked.fields.get("header") {
            Some(FieldValue::Secret(name)) => check.header_secret = Some(name.clone()),
            Some(FieldValue::Text(text)) if text.trim().is_empty() => check.header_secret = None,
            _ => {}
        }
        Ok(check)
    }

    fn add(&self, asked: &Asked) -> Result<Value> {
        let words = self.words;
        let mut check = self.changed(
            &Check {
                name: asked.text("name").to_owned(),
                kind: Kind::Http,
                ..Check::default()
            },
            asked,
        )?;
        check = model::normalized(check);
        model::sound(&check, words)?;
        let name = check.name.clone();
        // Marked running before it is listed: the timer leaves its first run to this one.
        let marked = guard(&self.running).insert(name.clone());
        let unmark = || {
            if marked {
                guard(&self.running).remove(&name);
            }
        };
        // Asked and listed under the file's lock: two adds of one name (any runs') cannot both
        // pass.
        let listed = self
            .folder
            .as_ref()
            .with_context(|| words.no_folder)
            .and_then(|_| {
                self.added.change(|added| {
                    if self
                        .named
                        .iter()
                        .chain(added.iter())
                        .any(|one| one.name == name)
                    {
                        bail!("{}", words.taken);
                    }
                    if self.named.len() + added.len() >= CHECKS_MOST {
                        bail!("{}", words.checks_most);
                    }
                    added.push(check.clone());
                    Ok(())
                })?
            });
        if let Err(error) = listed {
            unmark();
            return Err(error);
        }
        // Checked once now, to show how it is; one that fails is still added: it may be down now.
        if check.kind != Kind::Domain {
            self.run_one(&check);
        }
        unmark();
        self.save_history();
        if check.kind == Kind::Domain
            && let Some(wake) = guard(&self.wake_domains).as_ref()
        {
            let _ = wake.send(());
        }
        let state = view::state_word(words, &check, &self.kept(), self.slow_ms, now_millis()).0;
        self.told();
        Ok(json!({"id": name, "note": fill(words.added, &[("state", &state)])}))
    }

    fn entries(&self) -> Vec<Entry> {
        let history = self.kept();
        let now = now_millis();
        self.checks()
            .into_iter()
            .map(|check| {
                let mut fields: Vec<(String, FieldValue)> = [
                    ("name", check.name.clone()),
                    ("kind", check.kind.name().to_owned()),
                    ("target", check.target.clone()),
                    ("group", check.group.clone()),
                    ("method", check.method.clone()),
                    ("expect", check.expect.clone()),
                    ("contains", check.contains.clone()),
                    ("every", check.every.to_string()),
                    ("timeout", check.timeout.to_string()),
                    (
                        "insecure",
                        if check.insecure { "yes" } else { "no" }.to_owned(),
                    ),
                ]
                .into_iter()
                .map(|(field, value)| (field.to_owned(), FieldValue::Text(value)))
                .collect();
                if let Some(secret) = &check.header_secret {
                    fields.push(("header".to_owned(), FieldValue::Secret(secret.clone())));
                }
                let (state, tone) =
                    view::state_word(self.words, &check, &history, self.slow_ms, now);
                let tone = match tone {
                    "green" => "fine",
                    "red" => "wrong",
                    _ => "waiting",
                };
                let kept = history.checks.get(&check.name);
                Entry {
                    id: check.name.clone(),
                    fields,
                    from: if check.from_settings {
                        sources::From::Settings
                    } else {
                        sources::From::Here
                    },
                    state: Some((state, tone)),
                    read: kept.and_then(|kept| kept.last.as_ref()).map(|last| last.at),
                    count: None,
                }
            })
            .collect()
    }
}

/// The plugin as the protocol's loop holds it: shared with the timer's threads.
struct Shared(Arc<Plugin>);

impl rpc::Plugin for Shared {
    fn manifest(&self) -> Value {
        view::manifest(&self.0)
    }

    fn answer(&self, method: &str, params: &Value) -> std::result::Result<Value, Refusal> {
        let plugin = &self.0;
        // A run for agents acts on nothing and changes no list: held here, whatever is asked.
        if !plugin.hello.person_acts() && (method == "action/run" || method.starts_with("sources/"))
        {
            return Err(anyhow::anyhow!("{}", plugin.words.agents_only_read).into());
        }
        // The web page's run checks what is old before it answers (a run for agents checks
        // nothing: it reads what the window's run keeps).
        if plugin.hello.person_acts()
            && matches!(
                method,
                "rows/list" | "row/get" | "stats/get" | "series/list"
            )
        {
            plugin.check_if_old();
        }
        match method {
            "rows/list" => Ok(view::rows(plugin, params)?),
            "row/get" => Ok(view::row(plugin, params)?),
            "stats/get" => Ok(view::stats(plugin, params)?),
            "series/list" => Ok(view::series(plugin, params)?),
            "action/run" => Ok(plugin.act(params)?),
            method @ ("sources/list" | "sources/add" | "sources/update" | "sources/remove") => {
                Ok(plugin.sources_asked(method, params)?)
            }
            other => Err(Refusal::no_method(other)),
        }
    }

    /// For the web page: checks run when asked and kept in memory (the history is the
    /// window's), the list changed on the newest file, nothing told.
    fn knows_web(&self) -> bool {
        true
    }

    fn start(self: Arc<Self>) {
        let plugin = Arc::clone(&self.0);
        // Only the window's run checks on a timer: another reads what it keeps, or checks when
        // asked.
        if !plugin.hello.owns_window() {
            return;
        }
        let (wake, woken) = std::sync::mpsc::channel();
        *guard(&plugin.wake) = Some(wake);
        let (wake_domains, domains_woken) = std::sync::mpsc::channel();
        *guard(&plugin.wake_domains) = Some(wake_domains);
        plugin.told();
        let timer = Arc::clone(&plugin);
        std::thread::spawn(move || {
            let mut saved = now_millis();
            loop {
                timer.run_due(false);
                if now_millis() - saved >= 60_000 {
                    timer.save_history();
                    saved = now_millis();
                }
                if !rpc::rest(&woken, TICK) {
                    return;
                }
            }
        });
        std::thread::spawn(move || {
            loop {
                plugin.read_domains();
                if !rpc::rest(&domains_woken, DOMAINS_TICK) {
                    return;
                }
            }
        });
    }

    fn stop(&self) {
        *guard(&self.0.wake) = None;
        *guard(&self.0.wake_domains) = None;
        self.0.save_history();
    }
}

fn main() {
    rpc::serve("checks", |hello, peer| {
        Shared(Arc::new(Plugin::greeted(hello, peer)))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::history::{Change, Kept, Point, Registration, Served};

    fn check(name: &str, target: &str) -> Check {
        model::normalized(Check {
            name: name.to_owned(),
            target: target.to_owned(),
            ..Check::default()
        })
    }

    #[test]
    fn the_history_read_keeps_what_the_checks_use_within_bounds() {
        let mut history = History::default();
        let many = Kept {
            points: (0..2_000)
                .rev()
                .map(|at| Point {
                    at,
                    up: true,
                    millis: None,
                })
                .collect(),
            changes: (0..30)
                .map(|at| Change {
                    at,
                    up: at % 2 == 0,
                })
                .collect(),
            ..Kept::default()
        };
        for name in ["shop", "gone"] {
            history.checks.insert(name.to_owned(), many.clone());
        }
        for place in ["shop.example.com:443", "gone.example.org:443"] {
            history
                .certificates
                .insert(place.to_owned(), Served::default());
        }
        for domain in ["example.com", "example.org"] {
            history
                .domains
                .insert(domain.to_owned(), Registration::default());
        }
        for key in [
            "cert\u{1f}shop.example.com:443\u{1f}9\u{1f}30",
            "cert\u{1f}gone.example.org:443\u{1f}9\u{1f}30",
            "domain\u{1f}example.com\u{1f}9\u{1f}7",
            "domain\u{1f}example.org\u{1f}9\u{1f}7",
        ] {
            history.told.insert(key.to_owned());
        }

        let read = Plugin::history_of(history, &[check("shop", "https://shop.example.com/")]);

        assert_eq!(read.checks.keys().collect::<Vec<_>>(), ["shop"]);
        let shop = &read.checks["shop"];
        assert_eq!(shop.points.len(), history::POINTS_MOST);
        assert_eq!(shop.points.first().map(|point| point.at), Some(560));
        assert_eq!(shop.points.last().map(|point| point.at), Some(1_999));
        assert_eq!(shop.changes.len(), history::CHANGES_MOST);
        assert_eq!(shop.changes.first().map(|change| change.at), Some(20));
        assert_eq!(
            read.certificates.keys().collect::<Vec<_>>(),
            ["shop.example.com:443"]
        );
        assert_eq!(read.domains.keys().collect::<Vec<_>>(), ["example.com"]);
        assert_eq!(
            read.told.iter().collect::<Vec<_>>(),
            [
                "cert\u{1f}shop.example.com:443\u{1f}9\u{1f}30",
                "domain\u{1f}example.com\u{1f}9\u{1f}7"
            ]
        );
    }
}
