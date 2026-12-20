//! UnifyTerm's Cloudflare plugin: the person's zones and their DNS records, Workers and Pages
//! projects, D1, KV and R2, and cloudflared tunnels, over Cloudflare's own `cf` CLI, read only
//! (`docs/design-cloudflare.md`). A zone's traffic and a Worker's invocations come from
//! Cloudflare's GraphQL Analytics API, with a read-only analytics token the person may add.
//!
//! Signing in is cf's (`cf auth login`): the plugin keeps no token of cf's, only which accounts
//! are hidden and the name of the analytics token's secret. In a window's run everything is read
//! in the background every `refresh_seconds`; a run for agents (`ut mcp`) reads when a view is
//! asked for and nothing was read lately, and changes nothing.

mod cli;
mod graphql;
mod model;
mod words;

use std::collections::{BTreeMap, HashMap};
use std::fmt::Write as _;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use anyhow::{Context as _, Result, anyhow, bail};
use serde_json::{Value, json};
use ut_plugin_kit::command::{Following, Printed, Stopper};
use ut_plugin_kit::kept::Kept as SharedFile;
use ut_plugin_kit::rpc::{self, Hello, Peer, Refusal, StartedFor};
use ut_plugin_kit::sources::{self, Asked, Entry, FieldValue};
use ut_plugin_kit::text::{fill, one_line, shortened};

use crate::cli::{CALL_WITHIN, Cf, Listed, Trouble};
use crate::graphql::{Analytics, Traffic, Usage};
use crate::model::{Account, Project, Record, Store, StoreKind, Tunnel, Worker, Zone};
use crate::words::Words;

const ZONES: &str = "zones";
const DNS: &str = "dns";
const WORKERS: &str = "workers";
const STORAGE: &str = "storage";
const TUNNELS: &str = "tunnels";
const LOGS: &str = "logs";
const ACCOUNTS: &str = "accounts";
const TOKEN: &str = "token";
/// The row atop a view when nothing could be read since its rows were.
const TROUBLE_ROW: &str = "!";
/// The views of what is read, refreshed together.
const READ_VIEWS: [&str; 6] = [ZONES, DNS, WORKERS, STORAGE, TUNNELS, ACCOUNTS];
/// Separates the parts of a row's id (no id or name Cloudflare gives holds it).
const SEP: char = '\u{1f}';
const REFRESH_DEFAULT: u64 = 300;
const REFRESH_LEAST: u64 = 60;
const REFRESH_MOST: u64 = 3600;
/// Signed out: how soon cf is asked again, so a sign-in in the tab `l` opened shows soon.
const SIGNED_OUT_AGAIN: Duration = Duration::from_secs(10);
/// The most of each list read; a list cut says so on its row.
const ACCOUNTS_MOST: usize = 50;
const ZONES_MOST: usize = 200;
const RECORDS_MOST: usize = 2000;
const WORKERS_MOST: usize = 500;
/// Pages lists 10 projects a call at most: 5 calls.
const PROJECTS_MOST: usize = 50;
const STORES_MOST: usize = 500;
const TUNNELS_MOST: usize = 200;
/// Each list's page, as the API takes it at most (Pages: 10).
const ZONES_A_PAGE: usize = 50;
const RECORDS_A_PAGE: usize = 500;
const ITEMS_A_PAGE: usize = 100;
const PROJECTS_A_PAGE: usize = 10;
const BUCKETS_A_CALL: usize = 1000;
/// The end of Cloudflare's refusal of an account without R2 ("Please enable R2 through the
/// Cloudflare Dashboard. (10042)").
const R2_NOT_ENABLED: &str = "(10042)";
/// cf processes reading in the background at once (each a node of about 100 MB).
const READS_AT_ONCE: usize = 4;
/// A zone's share of 5xx answers above which it is in trouble.
const ERRORS_TOO_MANY: f64 = 0.01;
/// The details' share of a view's width (UnifyTerm 0.40).
const DETAILS_SHARE: f64 = 0.5;
const OPEN_WITHIN: Duration = Duration::from_secs(5);
const SECRET_WITHIN: Duration = Duration::from_secs(5);
/// Characters of an error shown in a row.
const REASON_MOST: usize = 300;
/// The most lines in one `log/lines` (UnifyTerm drops more), and how long lines are gathered.
const LINES_MOST: usize = 1000;
const GATHER: Duration = Duration::from_millis(100);
/// Characters of a followed log's standard error kept for its end's reason.
const SAID_KEPT: usize = 4000;
/// Characters of a log line shown (an event without a message is shown as its JSON).
const LINE_MOST: usize = 2000;
/// The accounts hidden, and the analytics token's secret, in the plugin's folder.
const HIDDEN_FILE: &str = "hidden.json";
const TOKEN_FILE: &str = "token.json";
const DASH: &str = "https://dash.cloudflare.com";
const ZERO_TRUST: &str = "https://one.dash.cloudflare.com";

fn guard<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn now_millis() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

/// A time in this machine's zone, to the second.
fn when_text(millis: i64) -> String {
    chrono::DateTime::from_timestamp_millis(millis)
        .map(|time| {
            time.with_timezone(&chrono::Local)
                .format("%Y-%m-%d %H:%M:%S")
                .to_string()
        })
        .unwrap_or_default()
}

/// A detail's line: its value on one line, whoever wrote it.
fn field(label: &str, value: &str) -> Value {
    json!({"label": label, "value": one_line(value)})
}

fn id_of(parts: &[&str]) -> String {
    parts.join(&SEP.to_string())
}

/// One list as read: what was read, why the last read failed, whether it was cut.
#[derive(Debug, Clone)]
pub struct Part<T> {
    pub items: Vec<T>,
    pub error: Option<String>,
    pub cut: bool,
}

impl<T> Default for Part<T> {
    fn default() -> Self {
        Self {
            items: Vec::new(),
            error: None,
            cut: false,
        }
    }
}

impl<T: Clone> Part<T> {
    /// What a read came to: its items, or (it failed) the items read before, with why.
    fn of(read: Result<(Vec<T>, bool)>, before: Option<&Self>, words: &Words) -> Self {
        match read {
            Ok((items, cut)) => Self {
                items,
                error: None,
                cut,
            },
            Err(error) => {
                let was = before.cloned().unwrap_or_default();
                Self {
                    error: Some(said(words, &error)),
                    ..was
                }
            }
        }
    }
}

/// What one account's last read came to.
#[derive(Debug, Clone, Default)]
pub struct AccountRead {
    pub workers: Part<Worker>,
    pub projects: Part<Project>,
    /// D1, KV and R2, in [`StoreKind::ALL`]'s order.
    pub stores: [Part<Store>; 3],
    pub tunnels: Part<Tunnel>,
    /// Each Worker's invocations (with an analytics token), or why there are none.
    pub usage: Option<std::result::Result<BTreeMap<String, Usage>, String>>,
}

/// What the last read came to.
#[derive(Debug, Clone, Default)]
pub struct Read {
    pub at: Option<i64>,
    /// Why nothing could be read: cf is signed out, missing, failing.
    pub trouble: Option<Trouble>,
    /// Who cf is signed in as (an email, or how: `CLOUDFLARE_API_TOKEN …`).
    pub who: String,
    pub accounts: Part<Account>,
    pub zones: Part<Zone>,
    /// Each zone's DNS records, by the zone's id.
    pub records: BTreeMap<String, Part<Record>>,
    pub of_account: BTreeMap<String, AccountRead>,
    /// Each zone's traffic (with an analytics token), or why there is none.
    pub traffic: BTreeMap<String, std::result::Result<Traffic, String>>,
    /// Why the analytics token gave nothing at all.
    pub token_error: Option<String>,
    /// The token's entry this read had (another run may change it).
    pub token_used: Option<Kept>,
}

impl Read {
    fn zone(&self, id: &str) -> Option<&Zone> {
        self.zones.items.iter().find(|zone| zone.id == id)
    }

    fn traffic_of(&self, zone: &str) -> Option<&Traffic> {
        self.traffic.get(zone).and_then(|one| one.as_ref().ok())
    }

    fn usage_of(&self, account: &str, worker: &str) -> Option<Usage> {
        self.of_account
            .get(account)?
            .usage
            .as_ref()?
            .as_ref()
            .ok()?
            .get(worker)
            .copied()
    }

    fn zone_in_trouble(&self, zone: &Zone) -> bool {
        self.traffic_of(&zone.id)
            .and_then(Traffic::server_error_share)
            .is_some_and(|share| share > ERRORS_TOO_MANY)
    }

    fn worker_failing(&self, account: &str, worker: &Worker) -> bool {
        self.usage_of(account, &worker.name)
            .is_some_and(|usage| usage.errors > 0.0)
    }
}

/// The analytics token added in the window: its name, and the name of the UnifyTerm secret that
/// holds it.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Kept {
    pub name: String,
    pub secret: String,
}

/// At most `most` holders at once; the others wait for one to leave.
struct Gate {
    busy: Mutex<usize>,
    freed: std::sync::Condvar,
    most: usize,
}

impl Gate {
    fn new(most: usize) -> Self {
        Self {
            busy: Mutex::new(0),
            freed: std::sync::Condvar::new(),
            most,
        }
    }

    fn enter(&self) -> Pass<'_> {
        let mut busy = guard(&self.busy);
        while *busy >= self.most {
            busy = self
                .freed
                .wait(busy)
                .unwrap_or_else(PoisonError::into_inner);
        }
        *busy += 1;
        Pass(self)
    }
}

/// A place in a [`Gate`], left when dropped.
struct Pass<'a>(&'a Gate);

impl Drop for Pass<'_> {
    fn drop(&mut self) {
        *guard(&self.0.busy) -= 1;
        self.0.freed.notify_one();
    }
}

/// A log being followed: what ends it.
struct Stream {
    stopper: Stopper,
}

pub struct Plugin {
    peer: Peer,
    words: &'static Words,
    hello: Hello,
    folder: Option<PathBuf>,
    cf: std::result::Result<Cf, String>,
    analytics: std::result::Result<Analytics, String>,
    refresh: Duration,
    read: Mutex<Read>,
    /// One read at a time.
    reading: Mutex<()>,
    /// The cf processes reading at once.
    reads: Gate,
    /// The accounts hidden (kept in the folder, shared with the other runs).
    hidden: SharedFile<Vec<String>>,
    token: SharedFile<Option<Kept>>,
    wake: Mutex<Option<Sender<()>>>,
    /// The Worker whose logs the view `logs` follows: the one `l` was last on.
    shown_worker: Mutex<Option<String>>,
    streams: Mutex<HashMap<String, Stream>>,
    streams_made: AtomicU64,
}

impl Plugin {
    fn greeted(hello: &Hello, peer: Peer) -> Self {
        let words = Words::of(hello.chinese());
        let profile = hello
            .settings
            .get("profile")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|profile| !profile.is_empty())
            .map(str::to_owned);
        let cf = cli::program(hello.settings.get("cf"))
            .map(|program| Cf {
                program,
                words,
                profile,
                proxy: hello.proxy.clone(),
            })
            // Not found on PATH: how to install it; a setting that names nothing usable: why.
            .map_err(|error| match hello.settings.get("cf") {
                None | Some(Value::Null) => words.no_cli.to_owned(),
                Some(_) => one_line(&format!("{error:#}")),
            });
        let user_agent = format!("unifyterm-cloudflare/{}", env!("CARGO_PKG_VERSION"));
        let folder = hello.data_dir.clone();
        let hidden = SharedFile::new(folder.as_ref().map(|dir| dir.join(HIDDEN_FILE)));
        let token = SharedFile::new(folder.as_ref().map(|dir| dir.join(TOKEN_FILE)));
        Self {
            peer,
            words,
            hello: hello.clone(),
            folder,
            cf,
            analytics: Analytics::new(hello.proxy.as_deref(), &user_agent, words)
                .map_err(|error| format!("{error:#}")),
            refresh: Duration::from_secs(hello.number(
                "refresh_seconds",
                REFRESH_DEFAULT,
                REFRESH_LEAST,
                REFRESH_MOST,
            )),
            read: Mutex::new(Read::default()),
            reading: Mutex::new(()),
            reads: Gate::new(READS_AT_ONCE),
            hidden,
            token,
            wake: Mutex::new(None),
            shown_worker: Mutex::new(None),
            streams: Mutex::new(HashMap::new()),
            streams_made: AtomicU64::new(0),
        }
    }

    /// The window's run: it reads in rounds and tells the window. Every other run (agents, the
    /// web page) reads when asked and tells nothing.
    fn watches(&self) -> bool {
        !self.hello.reads_when_asked()
    }

    fn cf(&self) -> Result<&Cf> {
        self.cf.as_ref().map_err(|why| anyhow!("{why}"))
    }

    /// The accounts hidden: the newest file (another run may have changed it).
    fn hidden(&self) -> Vec<String> {
        self.hidden.get()
    }

    /// The analytics token's entry: the newest file (another run may have changed it).
    fn token(&self) -> Option<Kept> {
        self.token.get()
    }

    /// The token `kept` names, from UnifyTerm's secrets.
    fn token_value(&self, kept: &Kept) -> Result<String> {
        let words = self.words;
        match self.peer.secret(&kept.secret, SECRET_WITHIN) {
            Ok(Some(token)) if !token.trim().is_empty() => Ok(token.trim().to_owned()),
            Ok(_) => bail!("{}", words.secret_gone),
            Err(error) => bail!("{}: {error:#}", words.secret_unread),
        }
    }

    fn read_now(&self) -> Read {
        guard(&self.read).clone()
    }

    /// The accounts shown, with their names, in the order of [`all_accounts`]: all, less the
    /// hidden.
    fn shown_accounts(&self, read: &Read) -> Vec<(String, String)> {
        shown_with(read, &self.hidden())
    }

    // ---- Reading ----

    /// Reads everything again, one read at a time; tells what changed.
    fn read_all(&self) {
        let _one = guard(&self.reading);
        let before = self.read_now();
        let read = self.read_fresh(&before);
        let notices = if self.watches() {
            tunnel_notices(self.words, &before, &read)
        } else {
            Vec::new()
        };
        *guard(&self.read) = read;
        for (title, body) in notices {
            self.peer.notify(
                "notify",
                &json!({"view": TUNNELS, "title": title, "body": body}),
            );
        }
    }

    /// A run that reads when asked (agents, the web page): reads when nothing was read within
    /// `refresh_seconds`, or the token changed (by another run) since the last read.
    fn read_if_old(&self) {
        let fresh = i64::try_from(self.refresh.as_millis()).unwrap_or(i64::MAX);
        let token = self.token();
        let old = {
            let read = guard(&self.read);
            read.at.is_none_or(|at| now_millis() - at >= fresh) || read.token_used != token
        };
        if old {
            self.read_all();
        }
    }

    /// cf's answer, once one of [`READS_AT_ONCE`] places is free.
    fn listed(
        &self,
        account: Option<&str>,
        args: &[&str],
        per_page: usize,
        most: usize,
    ) -> Result<Listed> {
        let cf = self.cf()?;
        let _pass = self.reads.enter();
        cf.list(account, args, per_page, most, CALL_WITHIN)
    }

    #[allow(clippy::too_many_lines)] // Who, then the lists, then the numbers, side by side.
    fn read_fresh(&self, before: &Read) -> Read {
        let words = self.words;
        let mut read = Read {
            at: Some(now_millis()),
            ..Read::default()
        };
        let cf = match self.cf() {
            Ok(cf) => cf,
            Err(error) => {
                read.trouble = Some(Trouble::Failed(format!("{error:#}")));
                return read;
            }
        };
        match cf.json(None, &["auth", "whoami"], CALL_WITHIN) {
            // Not signed in, or signed in with a token Cloudflare no longer takes (expired,
            // revoked): either way `l` signs in again.
            Ok((answer, _))
                if answer.get("authenticated").and_then(Value::as_bool) == Some(false)
                    || answer.get("tokenValid").and_then(Value::as_bool) == Some(false) =>
            {
                read.trouble = Some(Trouble::SignedOut);
            }
            Ok((answer, _)) => {
                read.who = ["email", "authSource"]
                    .iter()
                    .find_map(|key| answer.get(*key).and_then(Value::as_str))
                    .map(one_line)
                    .unwrap_or_default();
            }
            Err(error) => read.trouble = Some(trouble(&error)),
        }
        if let Some(trouble) = read.trouble {
            // Nothing could be read (signed out, cf failing, no network): what was read before
            // stays, the status line and Accounts saying why, as when one list fails.
            return Read {
                trouble: Some(trouble),
                at: read.at,
                ..before.clone()
            };
        }
        let (accounts, zones) = std::thread::scope(|scope| {
            let accounts = scope
                .spawn(|| self.listed(None, &["accounts", "list"], ITEMS_A_PAGE, ACCOUNTS_MOST));
            let zones =
                scope.spawn(|| self.listed(None, &["zones", "list"], ZONES_A_PAGE, ZONES_MOST));
            (joined(accounts, words), joined(zones, words))
        });
        read.accounts = Part::of(
            accounts.map(|listed| items_of(&listed, model::account)),
            Some(&before.accounts),
            words,
        );
        read.zones = Part::of(
            zones.map(|listed| items_of(&listed, model::zone)),
            Some(&before.zones),
            words,
        );
        let shown: Vec<String> = self
            .shown_accounts(&read)
            .into_iter()
            .map(|(id, _)| id)
            .collect();
        let shown_zones: Vec<(String, String)> = read
            .zones
            .items
            .iter()
            .filter(|zone| shown.contains(&zone.account))
            .map(|zone| (zone.id.clone(), zone.account.clone()))
            .collect();
        read.token_used = self.token();
        let token = read.token_used.as_ref().map(|kept| self.token_value(kept));
        let until = now_millis();
        std::thread::scope(|scope| {
            let records: Vec<_> = shown_zones
                .iter()
                .map(|(zone, account)| {
                    let account = Some(account.as_str()).filter(|one| !one.is_empty());
                    scope.spawn(move || {
                        let listed = self.listed(
                            account,
                            &["dns", "records", "list", &format!("--zone={zone}")],
                            RECORDS_A_PAGE,
                            RECORDS_MOST,
                        );
                        (
                            zone.clone(),
                            listed.map(|listed| items_of(&listed, model::record)),
                        )
                    })
                })
                .collect();
            let accounts: Vec<_> = shown
                .iter()
                .map(|account| {
                    let was = before.of_account.get(account);
                    let token = token
                        .as_ref()
                        .map(|one| one.as_ref().map_err(|e| anyhow!("{e:#}")));
                    scope.spawn(move || {
                        (
                            account.clone(),
                            self.read_account(account, was, token, until),
                        )
                    })
                })
                .collect();
            let traffic = match &token {
                Some(Ok(token)) => {
                    let ids: Vec<String> =
                        shown_zones.iter().map(|(zone, _)| zone.clone()).collect();
                    Some(scope.spawn(move || self.read_traffic(token, &ids, until)))
                }
                _ => None,
            };
            for handle in records {
                if let Ok((zone, listed)) = handle.join() {
                    let part = Part::of(listed, before.records.get(&zone), words);
                    read.records.insert(zone, part);
                }
            }
            for handle in accounts {
                if let Ok((account, of)) = handle.join() {
                    read.of_account.insert(account, of);
                }
            }
            match (traffic, &token) {
                (Some(handle), _) => match handle.join() {
                    Ok(Ok(traffic)) => read.traffic = traffic,
                    Ok(Err(why)) => read.token_error = Some(why),
                    Err(_) => read.token_error = Some(words.stopped_on_error.to_owned()),
                },
                (None, Some(Err(error))) => read.token_error = Some(format!("{error:#}")),
                (None, _) => {}
            }
        });
        read
    }

    /// One account's Workers, Pages projects, storage and tunnels, side by side; its Workers'
    /// invocations when there is a token.
    fn read_account(
        &self,
        account: &str,
        was: Option<&AccountRead>,
        token: Option<Result<&String>>,
        until: i64,
    ) -> AccountRead {
        let words = self.words;
        let at = Some(account);
        std::thread::scope(|scope| {
            let workers = scope.spawn(|| {
                self.listed(at, &["workers", "list"], ITEMS_A_PAGE, WORKERS_MOST)
                    .map(|listed| items_of(&listed, model::worker))
            });
            let projects = scope.spawn(|| {
                self.listed(at, &["pages", "list"], PROJECTS_A_PAGE, PROJECTS_MOST)
                    .map(|listed| items_of(&listed, model::project))
            });
            let databases = scope.spawn(|| {
                self.listed(at, &["d1", "list"], ITEMS_A_PAGE, STORES_MOST)
                    .map(|listed| items_of(&listed, model::database))
            });
            let namespaces = scope.spawn(|| {
                self.listed(at, &["kv", "namespaces", "list"], ITEMS_A_PAGE, STORES_MOST)
                    .map(|listed| items_of(&listed, model::namespace))
            });
            let buckets = scope.spawn(|| self.buckets(account));
            let tunnels = scope.spawn(|| {
                self.listed(
                    at,
                    &["tunnels", "list", "--is-deleted", "false"],
                    ITEMS_A_PAGE,
                    TUNNELS_MOST,
                )
                .map(|listed| items_of(&listed, model::tunnel))
            });
            let usage = token.map(|token| {
                let token = token
                    .map(String::as_str)
                    .map_err(|error| anyhow!("{error:#}"));
                scope.spawn(
                    move || -> std::result::Result<BTreeMap<String, Usage>, String> {
                        let token = token.map_err(|error| format!("{error:#}"))?;
                        let analytics = self.analytics.as_ref().map_err(Clone::clone)?;
                        analytics
                            .usage(token, account, until)
                            .map_err(|error| said(words, &error))
                    },
                )
            });
            let was = was.cloned().unwrap_or_default();
            let [databases_were, namespaces_were, buckets_were] = &was.stores;
            AccountRead {
                workers: Part::of(joined(workers, words), Some(&was.workers), words),
                projects: Part::of(joined(projects, words), Some(&was.projects), words),
                stores: [
                    Part::of(joined(databases, words), Some(databases_were), words),
                    Part::of(joined(namespaces, words), Some(namespaces_were), words),
                    Part::of(joined(buckets, words), Some(buckets_were), words),
                ],
                tunnels: Part::of(joined(tunnels, words), Some(&was.tunnels), words),
                usage: usage.map(|handle| {
                    handle
                        .join()
                        .unwrap_or_else(|_| Err(words.stopped_on_error.to_owned()))
                }),
            }
        })
    }

    /// An account's R2 buckets: one call of [`BUCKETS_A_CALL`] (R2 pages with a cursor).
    fn buckets(&self, account: &str) -> Result<(Vec<Store>, bool)> {
        let cf = self.cf()?;
        let _pass = self.reads.enter();
        let most = BUCKETS_A_CALL.to_string();
        let (answer, said) = match cf.json(
            Some(account),
            &["r2", "buckets", "list", "--per-page", &most],
            CALL_WITHIN,
        ) {
            Ok(read) => read,
            // An account that never turned R2 on (it asks for a payment method) has no buckets:
            // not a list that failed.
            Err(error)
                if matches!(error.downcast_ref::<Trouble>(),
                    Some(Trouble::Refused(said)) if said.ends_with(R2_NOT_ENABLED)) =>
            {
                return Ok((Vec::new(), false));
            }
            Err(error) => return Err(error),
        };
        let mut buckets = model::buckets(&answer);
        let more = said.contains("\"cursor\":\"") && !said.contains("\"cursor\":\"\"");
        let cut = more || buckets.len() > STORES_MOST;
        buckets.truncate(STORES_MOST);
        Ok((buckets, cut))
    }

    /// The traffic of `zones`, [`graphql::ZONES_A_QUERY`] a query: each zone's, or why not.
    fn read_traffic(
        &self,
        token: &str,
        zones: &[String],
        until: i64,
    ) -> std::result::Result<BTreeMap<String, std::result::Result<Traffic, String>>, String> {
        let words = self.words;
        let analytics = self.analytics.as_ref().map_err(Clone::clone)?;
        let mut traffic = BTreeMap::new();
        let mut failed: Option<String> = None;
        for chunk in zones.chunks(graphql::ZONES_A_QUERY) {
            match analytics.traffic(token, chunk, until) {
                Ok(found) => traffic.extend(found),
                Err(error) => {
                    let why = said(words, &error);
                    for zone in chunk {
                        traffic.insert(zone.clone(), Err(why.clone()));
                    }
                    failed.get_or_insert(why);
                }
            }
        }
        // Every query failed: the token said so, not the zones.
        match failed {
            Some(why) if traffic.values().all(std::result::Result::is_err) && !zones.is_empty() => {
                Err(why)
            }
            _ => Ok(traffic),
        }
    }

    fn wake(&self) {
        if let Some(wake) = guard(&self.wake).as_ref() {
            let _ = wake.send(());
        }
    }

    /// Reads again soon: the window's rounds woken, else (no rounds) now.
    fn read_soon(&self) {
        if self.watches() {
            self.wake();
        } else {
            self.read_all();
        }
    }

    fn watch(&self, woken: &Receiver<()>) {
        // No cf to run: one read says why in Accounts too; reading again would say the same.
        if self.cf.is_err() {
            self.read_all();
            self.told();
            return;
        }
        self.peer.status(self.words.reading, "waiting");
        loop {
            self.read_all();
            self.told();
            let signed_out = matches!(guard(&self.read).trouble, Some(Trouble::SignedOut));
            let wait = if signed_out {
                SIGNED_OUT_AGAIN
            } else {
                self.refresh
            };
            match woken.recv_timeout(wait) {
                Ok(()) | Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return,
            }
            while woken.try_recv().is_ok() {}
        }
    }

    /// Tells UnifyTerm the views changed: their rows, the tabs' numbers, the status line.
    fn told(&self) {
        if !self.watches() {
            return;
        }
        let read = self.read_now();
        let (text, tone) = self.status_line(&read);
        self.peer.status(&text, tone);
        let shown: Vec<String> = self
            .shown_accounts(&read)
            .into_iter()
            .map(|(id, _)| id)
            .collect();
        let not_active = shown_zones(&read, &shown)
            .filter(|zone| !zone.active())
            .count();
        let trouble = shown
            .iter()
            .filter_map(|account| read.of_account.get(account))
            .flat_map(|of| &of.tunnels.items)
            .filter(|tunnel| tunnel.trouble())
            .count();
        for (view, count) in [(ZONES, not_active), (TUNNELS, trouble)] {
            self.peer.notify(
                "badge",
                &json!({"view": view, "count": u32::try_from(count).unwrap_or(u32::MAX)}),
            );
        }
        for view in READ_VIEWS.iter().chain(&[TOKEN]) {
            self.peer.changed(view, None);
        }
    }

    fn status_line(&self, read: &Read) -> (String, &'static str) {
        let words = self.words;
        if let Err(why) = &self.cf {
            return (why.clone(), "wrong");
        }
        if let Some(trouble) = &read.trouble {
            return (self.trouble_text(trouble), "wrong");
        }
        if read.at.is_none() {
            return (words.reading.to_owned(), "waiting");
        }
        let shown: Vec<String> = self
            .shown_accounts(read)
            .into_iter()
            .map(|(id, _)| id)
            .collect();
        let zones: Vec<&Zone> = shown_zones(read, &shown).collect();
        let not_active = zones.iter().filter(|zone| !zone.active()).count();
        let of: Vec<(&String, &AccountRead)> = shown
            .iter()
            .filter_map(|account| Some((account, read.of_account.get(account)?)))
            .collect();
        let trouble = of
            .iter()
            .flat_map(|(_, one)| &one.tunnels.items)
            .filter(|tunnel| tunnel.trouble())
            .count();
        let failing = of
            .iter()
            .map(|(account, one)| {
                one.workers
                    .items
                    .iter()
                    .filter(|worker| read.worker_failing(account, worker))
                    .count()
                    + one
                        .projects
                        .items
                        .iter()
                        .filter(|project| {
                            project
                                .latest
                                .as_ref()
                                .is_some_and(model::Deployment::failed)
                        })
                        .count()
            })
            .sum::<usize>();
        let text = fill(
            words.status,
            &[
                ("zones", &zones.len().to_string()),
                ("not_active", &not_active.to_string()),
                ("trouble", &trouble.to_string()),
                ("failing", &failing.to_string()),
            ],
        );
        let unread = read.accounts.error.is_some()
            || read.zones.error.is_some()
            || read.token_error.is_some();
        let tone = if trouble > 0 || failing > 0 || unread {
            "wrong"
        } else {
            "fine"
        };
        (text, tone)
    }

    fn trouble_text(&self, trouble: &Trouble) -> String {
        match trouble {
            Trouble::SignedOut => self.words.signed_out.to_owned(),
            Trouble::Refused(said) | Trouble::Failed(said) => said.clone(),
        }
    }

    // ---- The manifest ----

    #[allow(clippy::too_many_lines)] // One view after another, as the design lists them.
    fn manifest_of(&self) -> Value {
        let words = self.words;
        let tree = |id: &str, title: &str, filters: &[&str], columns: Value| {
            json!({"id": id, "kind": "table", "title": title, "filters": filters,
                   "details": true, "detailsShare": DETAILS_SHARE, "columns": columns,
                   "agents": "read",
                   "components": [{"type": "stats"}, {"type": "table", "tree": true},
                                  {"type": "detail"}]})
        };
        let mut zones = tree(
            ZONES,
            words.zones,
            &words.zone_filters,
            json!([
                {"id": "name", "title": words.zone, "kind": "text", "grow": true},
                {"id": "status", "title": words.status_word, "kind": "tag"},
                {"id": "plan", "title": words.plan, "kind": "text"},
                {"id": "requests", "title": words.requests_day, "kind": "number"},
                {"id": "cached", "title": words.cached, "kind": "share"},
                {"id": "errors", "title": words.server_errors, "kind": "share"},
                {"id": "records", "title": words.records, "kind": "number"}
            ]),
        );
        // The requests of the zone at the cursor, an hour at a time, below the details.
        if let Some(components) = zones["components"].as_array_mut() {
            components.push(json!({"type": "chart", "follows": "row"}));
        }
        zones["chart"] = json!({"type": "line", "x": {"kind": "time"},
            "y": {"kind": "number", "title": words.requests, "min": 0},
            "ranges": ["24h", "6h"]});
        let dns = tree(
            DNS,
            words.dns,
            &words.record_filters,
            json!([
                {"id": "name", "title": words.name, "kind": "text", "grow": true},
                {"id": "type", "title": words.kind, "kind": "tag"},
                {"id": "content", "title": words.content, "kind": "text"},
                {"id": "proxied", "title": words.proxy, "kind": "tag"},
                {"id": "ttl", "title": words.ttl, "kind": "text"},
                {"id": "comment", "title": words.comment, "kind": "text"}
            ]),
        );
        let workers = tree(
            WORKERS,
            words.workers_pages,
            &words.worker_filters,
            json!([
                {"id": "name", "title": words.name, "kind": "text", "grow": true},
                {"id": "state", "title": words.state, "kind": "tag"},
                {"id": "requests", "title": words.requests_day, "kind": "number"},
                {"id": "errors", "title": words.errors_day, "kind": "number"},
                {"id": "error_rate", "title": words.error_rate, "kind": "share"},
                {"id": "cpu", "title": words.cpu, "kind": "text"},
                {"id": "source", "title": words.served_at, "kind": "text"},
                {"id": "changed", "title": words.deployed, "kind": "time"}
            ]),
        );
        let storage = tree(
            STORAGE,
            words.storage,
            &words.store_filters,
            json!([
                {"id": "name", "title": words.name, "kind": "text", "grow": true},
                {"id": "kind", "title": words.kind, "kind": "tag"},
                {"id": "size", "title": words.size, "kind": "bytes"},
                {"id": "tables", "title": words.tables, "kind": "number"},
                {"id": "location", "title": words.location, "kind": "text"},
                {"id": "created", "title": words.created, "kind": "time"}
            ]),
        );
        let tunnels = tree(
            TUNNELS,
            words.tunnels,
            &words.tunnel_filters,
            json!([
                {"id": "name", "title": words.name, "kind": "text", "grow": true},
                {"id": "status", "title": words.status_word, "kind": "tag"},
                {"id": "connections", "title": words.connections, "kind": "number"},
                {"id": "places", "title": words.places, "kind": "text"},
                {"id": "up_since", "title": words.up_since, "kind": "time"},
                {"id": "created", "title": words.created, "kind": "time"}
            ]),
        );
        let accounts = json!({"id": ACCOUNTS, "kind": "table", "title": words.accounts,
        "filters": words.account_filters, "details": true,
        "components": [{"type": "table"}, {"type": "detail"}],
        "columns": [
            {"id": "account", "title": words.account, "kind": "text", "grow": true},
            {"id": "shown", "title": words.shown, "kind": "tag"},
            {"id": "id", "title": words.id, "kind": "text"},
            {"id": "zones", "title": words.zones, "kind": "number"},
            {"id": "signed_in", "title": words.signed_in_as, "kind": "text"}
        ]});
        let logs = json!({"id": LOGS, "kind": "log", "title": words.logs, "opened": "from-item",
                          "components": [{"type": "log", "volume": true}]});
        let fields = json!([
            {"id": "name", "label": words.name, "kind": "text", "required": true,
             "hint": words.token_name_hint},
            {"id": "token", "label": words.token_word, "kind": "secret", "required": true,
             "hint": words.token_hint}
        ]);
        let token = json!({"id": TOKEN, "kind": "sources", "title": words.token_view,
            "components": [sources::component(&fields, &["token"], false)]});
        json!({
            "protocol": rpc::PROTOCOL,
            "name": "cloudflare",
            "title": words.title,
            "version": env!("CARGO_PKG_VERSION"),
            "icon": "C",
            "accent": "yellow",
            "views": [zones, dns, workers, storage, tunnels, logs, accounts, token],
            "actions": [
                {"id": "dns", "title": words.its_records, "key": "d", "on": "item", "views": [ZONES]},
                {"id": "logs", "title": words.follow_logs, "key": "l", "on": "item", "views": [WORKERS]},
                {"id": "show", "title": words.show_hide, "key": "w", "on": "item", "views": [ACCOUNTS]},
                {"id": "login", "title": words.sign_in, "key": "l", "on": "item", "views": [ACCOUNTS]},
                {"id": "dashboard", "title": words.dashboard, "key": "T", "on": "item",
                 "views": [ZONES, DNS, WORKERS, STORAGE, TUNNELS, ACCOUNTS]},
                {"id": "refresh", "title": words.refresh, "key": "R", "on": "view",
                 "views": READ_VIEWS}
            ],
            "tools": [],
        })
    }

    // ---- Rows ----

    fn rows(&self, params: &Value) -> Result<Value> {
        let filter = params.get("filter").and_then(Value::as_str);
        let view = rpc::text(params, "view")?;
        let read = self.read_now();
        if view == ACCOUNTS {
            return Ok(self.account_rows(&read, filter));
        }
        let kept = !read.accounts.items.is_empty() || !read.zones.items.is_empty();
        if let Some(trouble) = &read.trouble
            && !kept
        {
            bail!("{}", self.trouble_text(trouble));
        }
        let mut answer = match view {
            ZONES => self.zone_rows(&read, filter),
            DNS => self.record_rows(&read, filter),
            WORKERS => self.worker_rows(&read, filter),
            STORAGE => self.store_rows(&read, filter),
            TUNNELS => self.tunnel_rows(&read, filter),
            other => bail!("no view {other:?}"),
        };
        // Read before, and nothing could be read since: the rows stay, the first saying why.
        if let Some(trouble) = &read.trouble
            && let Some(rows) = answer["rows"].as_array_mut()
        {
            rows.insert(
                0,
                json!({"id": TROUBLE_ROW, "tone": "red",
                       "cells": {"name": self.trouble_text(trouble)}}),
            );
        }
        Ok(answer)
    }

    fn account_rows(&self, read: &Read, filter: Option<&str>) -> Value {
        let words = self.words;
        let at = filter_at(&words.account_filters, filter);
        let mut counts: BTreeMap<&str, u64> = words
            .account_filters
            .iter()
            .map(|name| (*name, 0))
            .collect();
        let mut rows = Vec::new();
        if let Some(trouble) = &read.trouble {
            rows.push(json!({"id": "-", "tone": "red", "cells": {
                "account": self.trouble_text(trouble)}}));
            return json!({"rows": rows, "counts": counts});
        }
        let shown_ids: Vec<String> = self
            .shown_accounts(read)
            .into_iter()
            .map(|(id, _)| id)
            .collect();
        for (id, name) in all_accounts(read) {
            let shown = shown_ids.contains(&id);
            let holds = [true, shown, !shown];
            for (n, holds) in holds.iter().enumerate() {
                if *holds {
                    *counts.entry(words.account_filters[n]).or_default() += 1;
                }
            }
            if !holds[at] {
                continue;
            }
            let zones = read
                .zones
                .items
                .iter()
                .filter(|zone| zone.account == id)
                .count();
            let mut row = json!({"id": id, "cells": {
                "account": one_line(&name),
                "shown": if shown { json!({"text": words.yes, "color": "green"}) } else { json!(words.hidden) },
                "id": id,
                "zones": zones,
                "signed_in": read.who,
            }});
            if !shown {
                row["tone"] = json!("faint");
            }
            rows.push(row);
        }
        if let Some(why) = &read.accounts.error {
            rows.push(json!({"id": "-", "tone": "red", "cells": {
                "account": fill(words.unread, &[("why", why)])}}));
        }
        json!({"rows": rows, "counts": counts})
    }

    /// The rows under the accounts shown: an account's row when more than one is shown, or when
    /// it has something to say (`says`: its state, in the column `state`). Each account's rows
    /// come from `rows_of`; an account with none is left out when a filter is on or several
    /// accounts are shown, unless it says something.
    fn under_accounts(
        &self,
        read: &Read,
        state: &str,
        filtered: bool,
        mut rows_of: impl FnMut(&str) -> (Vec<Value>, Option<Value>),
    ) -> Vec<Value> {
        let shown = self.shown_accounts(read);
        let many = shown.len() > 1;
        let mut rows = Vec::new();
        for (account, name) in &shown {
            let (below, says) = rows_of(account);
            if below.is_empty() && says.is_none() && (filtered || many) {
                continue;
            }
            let has_row = many || says.is_some();
            let account_row = id_of(&["a", account]);
            if has_row {
                let mut cells = json!({"name": one_line(name)});
                if let Some(says) = &says {
                    cells[state] = says.clone();
                }
                rows.push(json!({"id": account_row, "cells": cells}));
            }
            for mut row in below {
                if has_row && row.get("parent").is_none() {
                    row["parent"] = json!(account_row);
                }
                rows.push(row);
            }
        }
        rows
    }

    /// A list's state on its group's row: why it was not read, or that it was cut.
    fn part_state<T>(&self, part: &Part<T>, most: usize) -> Option<Value> {
        match (&part.error, part.cut) {
            (Some(why), _) => {
                Some(json!({"text": fill(self.words.unread, &[("why", why)]), "color": "red"}))
            }
            (None, true) => Some(
                json!({"text": fill(self.words.cut, &[("n", &most.to_string())]), "color": "yellow"}),
            ),
            (None, false) => None,
        }
    }

    fn zone_rows(&self, read: &Read, filter: Option<&str>) -> Value {
        let words = self.words;
        let at = filter_at(&words.zone_filters, filter);
        let mut counts: BTreeMap<&str, u64> =
            words.zone_filters.iter().map(|name| (*name, 0)).collect();
        let zones_state = self.part_state(&read.zones, ZONES_MOST);
        let mut rows = self.under_accounts(read, "status", at != 0, |account| {
            let mut rows = Vec::new();
            for zone in read
                .zones
                .items
                .iter()
                .filter(|zone| zone.account == account)
            {
                let holds = [true, !zone.active(), read.zone_in_trouble(zone)];
                for (n, holds) in holds.iter().enumerate() {
                    if *holds {
                        *counts.entry(words.zone_filters[n]).or_default() += 1;
                    }
                }
                if holds[at] {
                    rows.push(self.zone_row(read, zone));
                }
            }
            (rows, None)
        });
        if let Some(state) = zones_state {
            rows.insert(
                0,
                json!({"id": "-", "tone": "red", "cells": {"name": words.zones, "status": state}}),
            );
        }
        json!({"rows": rows, "counts": counts})
    }

    fn zone_status(&self, zone: &Zone) -> Value {
        let words = self.words;
        if zone.paused {
            return json!({"text": words.paused, "color": "yellow"});
        }
        let word = words.zone_status(&zone.status);
        match zone.status.as_str() {
            "active" => json!({"text": word, "color": "green"}),
            "pending" | "initializing" => json!({"text": word, "color": "yellow"}),
            _ => json!(word),
        }
    }

    fn zone_row(&self, read: &Read, zone: &Zone) -> Value {
        let mut cells = json!({
            "name": one_line(&zone.name),
            "status": self.zone_status(zone),
            "plan": one_line(&zone.plan),
        });
        if let Some(traffic) = read.traffic_of(&zone.id) {
            cells["requests"] = json!(traffic.requests);
            if let Some(share) = traffic.cached_share() {
                cells["cached"] = json!(share);
            }
            if let Some(share) = traffic.server_error_share() {
                cells["errors"] = json!(share);
            }
        }
        if let Some(part) = read.records.get(&zone.id)
            && part.error.is_none()
        {
            cells["records"] = json!(part.items.len());
        }
        let mut row = json!({"id": id_of(&["z", &zone.account, &zone.id]), "cells": cells});
        if read.zone_in_trouble(zone) {
            row["tone"] = json!("red");
        } else if !zone.active() {
            row["tone"] = json!("faint");
        }
        row
    }

    fn record_rows(&self, read: &Read, filter: Option<&str>) -> Value {
        let words = self.words;
        let at = filter_at(&words.record_filters, filter);
        let mut counts: BTreeMap<&str, u64> =
            words.record_filters.iter().map(|name| (*name, 0)).collect();
        let rows = self.under_accounts(read, "type", at != 0, |account| {
            let mut rows = Vec::new();
            for zone in read
                .zones
                .items
                .iter()
                .filter(|zone| zone.account == account)
            {
                let Some(part) = read.records.get(&zone.id) else {
                    continue;
                };
                let zone_row = id_of(&["z", account, &zone.id]);
                let mut below = Vec::new();
                for record in &part.items {
                    let holds = [true, record.proxied, !record.proxied, record.mail()];
                    for (n, holds) in holds.iter().enumerate() {
                        if *holds {
                            *counts.entry(words.record_filters[n]).or_default() += 1;
                        }
                    }
                    if holds[at] {
                        below.push(self.record_row(account, zone, record, &zone_row));
                    }
                }
                let says = self.part_state(part, RECORDS_MOST);
                if below.is_empty() && says.is_none() && at != 0 {
                    continue;
                }
                let mut cells = json!({"name": one_line(&zone.name)});
                if let Some(says) = says {
                    cells["type"] = says;
                }
                rows.push(json!({"id": zone_row, "cells": cells}));
                rows.extend(below);
            }
            (rows, None)
        });
        // The zones' rows are under their account's, the records under their zone's.
        json!({"rows": rows, "counts": counts})
    }

    fn record_row(&self, account: &str, zone: &Zone, record: &Record, parent: &str) -> Value {
        let words = self.words;
        let mut cells = json!({
            "name": one_line(&record.name),
            "type": record.kind,
            "content": one_line(&match record.priority {
                Some(priority) => format!("{priority} {}", record.content),
                None => record.content.clone(),
            }),
            "ttl": ttl_text(words, record.ttl),
            "comment": one_line(&record.comment),
        });
        cells["proxied"] = if record.proxied {
            json!({"text": words.proxied, "color": "yellow"})
        } else {
            json!(words.dns_only)
        };
        json!({"id": id_of(&["r", account, &zone.id, &record.id]), "parent": parent, "cells": cells})
    }

    fn worker_rows(&self, read: &Read, filter: Option<&str>) -> Value {
        let words = self.words;
        let at = filter_at(&words.worker_filters, filter);
        let mut counts: BTreeMap<&str, u64> =
            words.worker_filters.iter().map(|name| (*name, 0)).collect();
        let rows = self.under_accounts(read, "state", at != 0, |account| {
            let Some(of) = read.of_account.get(account) else {
                return (Vec::new(), Some(json!(words.not_read)));
            };
            let mut rows = Vec::new();
            let group = |rows: &mut Vec<Value>,
                         kind: &str,
                         title: &str,
                         below: Vec<Value>,
                         says: Option<Value>| {
                if below.is_empty() && says.is_none() {
                    return;
                }
                let group_row = id_of(&["g", account, kind]);
                let mut cells = json!({"name": title});
                if let Some(says) = says {
                    cells["state"] = says;
                }
                rows.push(json!({"id": group_row, "cells": cells}));
                for mut row in below {
                    row["parent"] = json!(group_row);
                    rows.push(row);
                }
            };
            let mut below = Vec::new();
            for worker in &of.workers.items {
                let failing = read.worker_failing(account, worker);
                let holds = [true, failing];
                for (n, holds) in holds.iter().enumerate() {
                    if *holds {
                        *counts.entry(words.worker_filters[n]).or_default() += 1;
                    }
                }
                if holds[at] {
                    below.push(self.worker_row(read, account, worker));
                }
            }
            let mut says = self.part_state(&of.workers, WORKERS_MOST);
            if says.is_none()
                && let Some(Err(why)) = &of.usage
            {
                says = Some(
                    json!({"text": fill(words.no_numbers, &[("why", why)]), "color": "yellow"}),
                );
            }
            group(&mut rows, "workers", words.workers, below, says);
            let mut below = Vec::new();
            for project in &of.projects.items {
                let failing = project
                    .latest
                    .as_ref()
                    .is_some_and(model::Deployment::failed);
                let holds = [true, failing];
                for (n, holds) in holds.iter().enumerate() {
                    if *holds {
                        *counts.entry(words.worker_filters[n]).or_default() += 1;
                    }
                }
                if holds[at] {
                    below.push(self.project_row(account, project));
                }
            }
            group(
                &mut rows,
                "pages",
                words.pages,
                below,
                self.part_state(&of.projects, PROJECTS_MOST),
            );
            (rows, None)
        });
        json!({"rows": rows, "counts": counts})
    }

    fn worker_row(&self, read: &Read, account: &str, worker: &Worker) -> Value {
        let words = self.words;
        let mut cells = json!({
            "name": one_line(&worker.name),
            "source": one_line(&worker_places(worker).join(", ")),
        });
        if let Some(at) = worker.deployed.or(worker.changed) {
            cells["changed"] = json!(at);
        }
        let failing = read.worker_failing(account, worker);
        if let Some(usage) = read.usage_of(account, &worker.name) {
            cells["requests"] = json!(usage.requests);
            cells["errors"] = json!(usage.errors);
            if let Some(share) = usage.error_share() {
                cells["error_rate"] = json!(share);
            }
            if let Some(cpu) = usage.cpu_median {
                cells["cpu"] = json!(cpu_text(cpu));
            }
        } else if read
            .of_account
            .get(account)
            .is_some_and(|of| of.usage.is_some())
        {
            // Read, and not in GraphQL's answer: no invocations in the day.
            cells["requests"] = json!(0);
            cells["errors"] = json!(0);
        }
        if failing {
            cells["state"] = json!({"text": words.failing, "color": "red"});
        }
        let mut row = json!({"id": id_of(&["w", account, &worker.name]), "cells": cells});
        if failing {
            row["tone"] = json!("red");
        }
        row
    }

    fn project_row(&self, account: &str, project: &Project) -> Value {
        let words = self.words;
        let mut cells = json!({
            "name": one_line(&project.name),
            "source": one_line(&project_places(project).join(", ")),
        });
        if let Some(latest) = &project.latest {
            cells["state"] = deployment_state(words, latest);
            if let Some(at) = latest.created {
                cells["changed"] = json!(at);
            }
        }
        let mut row = json!({"id": id_of(&["p", account, &project.name]), "cells": cells});
        if project
            .latest
            .as_ref()
            .is_some_and(model::Deployment::failed)
        {
            row["tone"] = json!("red");
        }
        row
    }

    fn store_rows(&self, read: &Read, filter: Option<&str>) -> Value {
        let words = self.words;
        let at = filter_at(&words.store_filters, filter);
        let mut counts: BTreeMap<&str, u64> =
            words.store_filters.iter().map(|name| (*name, 0)).collect();
        let rows = self.under_accounts(read, "kind", at != 0, |account| {
            let Some(of) = read.of_account.get(account) else {
                return (Vec::new(), Some(json!(words.not_read)));
            };
            let mut rows = Vec::new();
            for (n, kind) in StoreKind::ALL.iter().enumerate() {
                let part = &of.stores[n];
                *counts.entry(words.store_filters[0]).or_default() += part.items.len() as u64;
                *counts.entry(words.store_filters[n + 1]).or_default() += part.items.len() as u64;
                if at != 0 && at != n + 1 {
                    continue;
                }
                let below: Vec<Value> = part
                    .items
                    .iter()
                    .map(|store| Self::store_row(account, store))
                    .collect();
                let says = self.part_state(part, STORES_MOST);
                if below.is_empty() && says.is_none() {
                    continue;
                }
                let group_row = id_of(&["g", account, kind.letter()]);
                let mut cells = json!({"name": kind.word()});
                if let Some(says) = says {
                    cells["kind"] = says;
                }
                rows.push(json!({"id": group_row, "cells": cells}));
                for mut row in below {
                    row["parent"] = json!(group_row);
                    rows.push(row);
                }
            }
            (rows, None)
        });
        json!({"rows": rows, "counts": counts})
    }

    fn store_row(account: &str, store: &Store) -> Value {
        let mut cells = json!({
            "name": one_line(&store.name),
            "kind": store.kind.word(),
            "location": one_line(&store_place(store)),
        });
        if let Some(size) = store.size {
            cells["size"] = json!(size);
        }
        if let Some(tables) = store.tables {
            cells["tables"] = json!(tables);
        }
        if let Some(at) = store.created {
            cells["created"] = json!(at);
        }
        json!({"id": id_of(&[store.kind.letter(), account, &store.id]), "cells": cells})
    }

    fn tunnel_rows(&self, read: &Read, filter: Option<&str>) -> Value {
        let words = self.words;
        let at = filter_at(&words.tunnel_filters, filter);
        let mut counts: BTreeMap<&str, u64> =
            words.tunnel_filters.iter().map(|name| (*name, 0)).collect();
        let rows = self.under_accounts(read, "status", at != 0, |account| {
            let Some(of) = read.of_account.get(account) else {
                return (Vec::new(), Some(json!(words.not_read)));
            };
            let mut rows = Vec::new();
            for tunnel in &of.tunnels.items {
                let holds = [true, tunnel.trouble(), tunnel.status == "healthy"];
                for (n, holds) in holds.iter().enumerate() {
                    if *holds {
                        *counts.entry(words.tunnel_filters[n]).or_default() += 1;
                    }
                }
                if holds[at] {
                    rows.push(self.tunnel_row(account, tunnel));
                }
            }
            (rows, self.part_state(&of.tunnels, TUNNELS_MOST))
        });
        json!({"rows": rows, "counts": counts})
    }

    fn tunnel_status(&self, tunnel: &Tunnel) -> Value {
        let word = self.words.tunnel_status(&tunnel.status);
        match tunnel.status.as_str() {
            "healthy" => json!({"text": word, "color": "green"}),
            "degraded" => json!({"text": word, "color": "yellow"}),
            "down" => json!({"text": word, "color": "red"}),
            _ => json!(word),
        }
    }

    fn tunnel_row(&self, account: &str, tunnel: &Tunnel) -> Value {
        let mut cells = json!({
            "name": one_line(&tunnel.name),
            "status": self.tunnel_status(tunnel),
            "connections": tunnel.connections.len(),
            "places": one_line(&places_of(tunnel).join(", ")),
        });
        if tunnel.status == "healthy"
            && let Some(at) = tunnel.up_since
        {
            cells["up_since"] = json!(at);
        }
        if let Some(at) = tunnel.created {
            cells["created"] = json!(at);
        }
        let mut row = json!({"id": id_of(&["t", account, &tunnel.id]), "cells": cells});
        if tunnel.trouble() {
            row["tone"] = json!("red");
        } else if tunnel.status == "inactive" {
            row["tone"] = json!("faint");
        }
        row
    }

    // ---- The numbers above the tables ----

    #[allow(clippy::too_many_lines)] // Each view's numbers, one after another.
    fn stats(&self, params: &Value) -> Result<Value> {
        let words = self.words;
        let read = self.read_now();
        let shown: Vec<String> = self
            .shown_accounts(&read)
            .into_iter()
            .map(|(id, _)| id)
            .collect();
        let toned = |label: &str, value: usize, tone: &str| {
            let mut stat = json!({"label": label, "value": value, "kind": "number"});
            if value > 0 {
                stat["tone"] = json!(tone);
            }
            stat
        };
        let of: Vec<(&String, &AccountRead)> = shown
            .iter()
            .filter_map(|account| Some((account, read.of_account.get(account)?)))
            .collect();
        match rpc::text(params, "view")? {
            ZONES => {
                let zones: Vec<&Zone> = shown_zones(&read, &shown).collect();
                let mut stats = vec![
                    json!({"label": words.zones, "value": zones.len(), "kind": "number"}),
                    toned(
                        words.zone_filters[1],
                        zones.iter().filter(|zone| !zone.active()).count(),
                        "yellow",
                    ),
                ];
                let traffic: Vec<&Traffic> = zones
                    .iter()
                    .filter_map(|zone| read.traffic_of(&zone.id))
                    .collect();
                if traffic.is_empty() {
                    let why = match (&read.token_error, self.token()) {
                        (Some(why), _) => fill(words.no_numbers, &[("why", why)]),
                        (None, None) => words.add_token.to_owned(),
                        (None, Some(_)) => words.not_read.to_owned(),
                    };
                    stats.push(json!({"label": words.requests_day, "value": why, "kind": "text"}));
                } else {
                    let requests: f64 = traffic.iter().map(|one| one.requests).sum();
                    let cached: f64 = traffic.iter().map(|one| one.cached).sum();
                    let errors: f64 = traffic.iter().map(|one| one.server_errors).sum();
                    stats.push(
                        json!({"label": words.requests_day, "value": requests, "kind": "number"}),
                    );
                    if requests > 0.0 {
                        stats.push(json!({"label": words.cached, "value": cached / requests, "kind": "share"}));
                        let mut share = json!({"label": words.server_errors, "value": errors / requests, "kind": "share"});
                        if errors / requests > ERRORS_TOO_MANY {
                            share["tone"] = json!("red");
                        }
                        stats.push(share);
                    }
                }
                Ok(json!({"stats": stats}))
            }
            DNS => {
                let records: Vec<&Record> = shown_zones(&read, &shown)
                    .filter_map(|zone| read.records.get(&zone.id))
                    .flat_map(|part| &part.items)
                    .collect();
                Ok(json!({"stats": [
                    {"label": words.records, "value": records.len(), "kind": "number"},
                    {"label": words.record_filters[1], "value": records.iter().filter(|r| r.proxied).count(), "kind": "number"},
                    {"label": words.record_filters[3], "value": records.iter().filter(|r| r.mail()).count(), "kind": "number"}
                ]}))
            }
            WORKERS => {
                let workers = of
                    .iter()
                    .map(|(_, one)| one.workers.items.len())
                    .sum::<usize>();
                let projects = of
                    .iter()
                    .map(|(_, one)| one.projects.items.len())
                    .sum::<usize>();
                let failing = of
                    .iter()
                    .map(|(account, one)| {
                        one.workers
                            .items
                            .iter()
                            .filter(|w| read.worker_failing(account, w))
                            .count()
                            + one
                                .projects
                                .items
                                .iter()
                                .filter(|p| {
                                    p.latest.as_ref().is_some_and(model::Deployment::failed)
                                })
                                .count()
                    })
                    .sum::<usize>();
                let mut stats = vec![
                    json!({"label": words.workers, "value": workers, "kind": "number"}),
                    json!({"label": words.pages, "value": projects, "kind": "number"}),
                    toned(words.worker_filters[1], failing, "red"),
                ];
                let usages: Vec<&BTreeMap<String, Usage>> = of
                    .iter()
                    .filter_map(|(_, one)| one.usage.as_ref()?.as_ref().ok())
                    .collect();
                if !usages.is_empty() {
                    let requests: f64 = usages
                        .iter()
                        .flat_map(|one| one.values())
                        .map(|u| u.requests)
                        .sum();
                    let errors: f64 = usages
                        .iter()
                        .flat_map(|one| one.values())
                        .map(|u| u.errors)
                        .sum();
                    stats.push(
                        json!({"label": words.requests_day, "value": requests, "kind": "number"}),
                    );
                    let mut errors_stat =
                        json!({"label": words.errors_day, "value": errors, "kind": "number"});
                    if errors > 0.0 {
                        errors_stat["tone"] = json!("red");
                    }
                    stats.push(errors_stat);
                }
                Ok(json!({"stats": stats}))
            }
            STORAGE => {
                let mut stats = Vec::new();
                for (n, kind) in StoreKind::ALL.iter().enumerate() {
                    let count = of
                        .iter()
                        .map(|(_, one)| one.stores[n].items.len())
                        .sum::<usize>();
                    stats.push(json!({"label": kind.word(), "value": count, "kind": "number"}));
                }
                let bytes: u64 = of
                    .iter()
                    .flat_map(|(_, one)| &one.stores[0].items)
                    .filter_map(|store| store.size)
                    .sum();
                stats.push(json!({"label": words.d1_size, "value": bytes, "kind": "bytes"}));
                Ok(json!({"stats": stats}))
            }
            TUNNELS => {
                let tunnels: Vec<&Tunnel> =
                    of.iter().flat_map(|(_, one)| &one.tunnels.items).collect();
                Ok(json!({"stats": [
                    toned(words.tunnel_filters[1], tunnels.iter().filter(|t| t.trouble()).count(), "red"),
                    {"label": words.tunnel_filters[2], "value": tunnels.iter().filter(|t| t.status == "healthy").count(), "kind": "number"},
                    {"label": words.inactive, "value": tunnels.iter().filter(|t| t.status == "inactive").count(), "kind": "number"}
                ]}))
            }
            other => bail!("no numbers for {other:?}"),
        }
    }

    // ---- Details ----

    /// Whether an account's rows are shown (see `shown_accounts`).
    fn is_shown(&self, read: &Read, account: &str) -> bool {
        self.shown_accounts(read)
            .iter()
            .any(|(id, _)| id == account)
    }

    fn row(&self, params: &Value) -> Result<Value> {
        let words = self.words;
        let id = rpc::text(params, "id")?;
        let read = self.read_now();
        if rpc::text(params, "view").ok() == Some(ACCOUNTS) {
            return self.account_details(&read, id);
        }
        if id == TROUBLE_ROW
            && let Some(trouble) = &read.trouble
        {
            let text = match trouble {
                Trouble::SignedOut => words.sign_in_hint.to_owned(),
                trouble => self.trouble_text(trouble),
            };
            return Ok(json!({"title": self.trouble_text(trouble), "fields": [], "text": text}));
        }
        let parts: Vec<&str> = id.split(SEP).collect();
        // A hidden account's rows are in no view: nor are their details.
        if let [_, account, ..] = parts.as_slice()
            && !self.is_shown(&read, account)
        {
            bail!("{}", words.gone);
        }
        match parts.as_slice() {
            ["a", account] => self.account_details(&read, account),
            ["z", _, zone] => self.zone_details(&read, zone),
            ["r", _, zone, record] => self.record_details(&read, zone, record),
            ["g", account, kind] => self.group_details(&read, account, kind),
            ["w", account, name] => self.worker_details(&read, account, name),
            ["p", account, name] => self.project_details(&read, account, name),
            ["t", account, tunnel] => self.tunnel_details(&read, account, tunnel),
            [letter, account, store] => self.store_details(&read, letter, account, store),
            _ => bail!("{}", words.gone),
        }
    }

    fn account_details(&self, read: &Read, id: &str) -> Result<Value> {
        let words = self.words;
        if id == "-" {
            let text = match &read.trouble {
                Some(Trouble::SignedOut) => words.sign_in_hint.to_owned(),
                Some(trouble) => self.trouble_text(trouble),
                None => read.accounts.error.clone().unwrap_or_default(),
            };
            return Ok(json!({"title": words.accounts, "fields": [], "text": text}));
        }
        let account = read.accounts.items.iter().find(|one| one.id == id);
        let zones = read
            .zones
            .items
            .iter()
            .filter(|zone| zone.account == id)
            .count();
        if account.is_none() && zones == 0 {
            bail!("{}", words.gone);
        }
        let name = all_accounts(read)
            .into_iter()
            .find(|(one, _)| one == id)
            .map_or_else(|| id.to_owned(), |(_, name)| name);
        let mut fields = vec![field(words.id, id), field(words.zones, &zones.to_string())];
        if let Some(at) = account.and_then(|one| one.created) {
            fields.push(field(words.created, &when_text(at)));
        }
        fields.push(field(words.signed_in_as, &read.who));
        if let Some(at) = read.at {
            fields.push(field(words.read_at, &when_text(at)));
        }
        let mut text = String::new();
        if let Some(of) = read.of_account.get(id) {
            fields.push(field(words.workers, &of.workers.items.len().to_string()));
            fields.push(field(words.pages, &of.projects.items.len().to_string()));
            for (n, kind) in StoreKind::ALL.iter().enumerate() {
                fields.push(field(kind.word(), &of.stores[n].items.len().to_string()));
            }
            fields.push(field(words.tunnels, &of.tunnels.items.len().to_string()));
            for (label, error) in [
                (words.workers, &of.workers.error),
                (words.pages, &of.projects.error),
                ("D1", &of.stores[0].error),
                ("KV", &of.stores[1].error),
                ("R2", &of.stores[2].error),
                (words.tunnels, &of.tunnels.error),
            ] {
                if let Some(why) = error {
                    let _ = writeln!(text, "{label}: {why}");
                }
            }
        } else if self.hidden().iter().any(|one| one == id) {
            text.push_str(words.show_hint);
        }
        Ok(json!({"title": one_line(&name), "fields": fields, "text": text}))
    }

    fn zone_details(&self, read: &Read, id: &str) -> Result<Value> {
        let words = self.words;
        let zone = read.zone(id).with_context(|| words.gone)?;
        let mut fields = vec![field(
            words.status_word,
            &if zone.paused {
                words.paused.to_owned()
            } else {
                words.zone_status(&zone.status).to_owned()
            },
        )];
        if let Some(at) = zone.activated {
            fields.push(field(words.active_since, &when_text(at)));
        }
        for (label, value) in [
            (words.plan, zone.plan.clone()),
            (words.setup, zone.kind.clone()),
            (words.name_servers, zone.name_servers.join(", ")),
            (
                words.original_name_servers,
                zone.original_name_servers.join(", "),
            ),
            (
                words.development_mode,
                if zone.development_mode {
                    words.on.to_owned()
                } else {
                    String::new()
                },
            ),
            (words.id, zone.id.clone()),
        ] {
            if !value.is_empty() {
                fields.push(field(label, &one_line(&value)));
            }
        }
        for (label, at) in [(words.created, zone.created), (words.changed, zone.changed)] {
            if let Some(at) = at {
                fields.push(field(label, &when_text(at)));
            }
        }
        let mut text = String::new();
        match read.traffic.get(&zone.id) {
            Some(Ok(traffic)) => {
                let _ = writeln!(text, "{}", words.last_day);
                for (label, value) in [
                    (words.requests, traffic.requests),
                    (words.cached, traffic.cached),
                    (words.uncached, traffic.requests - traffic.cached),
                    ("4xx", traffic.client_errors),
                    ("5xx", traffic.server_errors),
                ] {
                    let _ = writeln!(text, "  {label}: {}", number_text(value));
                }
                if traffic.short {
                    let most = graphql::GROUPS_MOST.to_string();
                    let _ = writeln!(text, "{}", fill(words.counted_short, &[("n", &most)]));
                }
            }
            Some(Err(why)) => {
                let _ = writeln!(text, "{}", fill(words.no_numbers, &[("why", why)]));
            }
            None => match (&read.token_error, self.token()) {
                (Some(why), _) => {
                    let _ = writeln!(text, "{}", fill(words.no_numbers, &[("why", why)]));
                }
                (None, None) => {
                    let _ = writeln!(text, "{}", words.token_needed_hint);
                }
                (None, Some(_)) => {}
            },
        }
        if let Some(part) = read.records.get(&zone.id)
            && let Some(why) = &part.error
        {
            let _ = writeln!(text, "\n{}: {}", words.dns, why);
        }
        Ok(json!({"title": one_line(&zone.name), "fields": fields, "text": text}))
    }

    fn record_details(&self, read: &Read, zone: &str, id: &str) -> Result<Value> {
        let words = self.words;
        let record = read
            .records
            .get(zone)
            .and_then(|part| part.items.iter().find(|one| one.id == id))
            .with_context(|| words.gone)?;
        let mut fields = vec![
            field(words.kind, &record.kind),
            field(words.content, &one_line(&record.content)),
            field(
                words.proxy,
                match (record.proxied, record.proxiable) {
                    (true, _) => words.proxied,
                    (false, true) => words.dns_only,
                    (false, false) => words.not_proxiable,
                },
            ),
            field(words.ttl, &ttl_text(words, record.ttl)),
        ];
        if let Some(priority) = record.priority {
            fields.push(field(words.priority, &priority.to_string()));
        }
        if !record.comment.is_empty() {
            fields.push(field(words.comment, &one_line(&record.comment)));
        }
        if !record.tags.is_empty() {
            fields.push(field(words.tags, &one_line(&record.tags.join(", "))));
        }
        if let Some(zone) = read.zone(zone) {
            fields.push(field(words.zone, &zone.name));
        }
        for (label, at) in [
            (words.created, record.created),
            (words.changed, record.changed),
        ] {
            if let Some(at) = at {
                fields.push(field(label, &when_text(at)));
            }
        }
        fields.push(field(words.id, &record.id));
        Ok(json!({"title": one_line(&record.name), "fields": fields, "text": ""}))
    }

    fn group_details(&self, read: &Read, account: &str, kind: &str) -> Result<Value> {
        let words = self.words;
        let of = read.of_account.get(account).with_context(|| words.gone)?;
        let (title, count, error, cut) = match kind {
            "workers" => (
                words.workers.to_owned(),
                of.workers.items.len(),
                &of.workers.error,
                of.workers.cut,
            ),
            "pages" => (
                words.pages.to_owned(),
                of.projects.items.len(),
                &of.projects.error,
                of.projects.cut,
            ),
            letter => {
                let n = StoreKind::ALL
                    .iter()
                    .position(|one| one.letter() == letter)
                    .with_context(|| words.gone)?;
                let part = &of.stores[n];
                (
                    StoreKind::ALL[n].word().to_owned(),
                    part.items.len(),
                    &part.error,
                    part.cut,
                )
            }
        };
        let mut text = String::new();
        if let Some(why) = error {
            let _ = writeln!(text, "{}", fill(words.unread, &[("why", why)]));
        }
        if cut {
            let _ = writeln!(text, "{}", words.cut_hint);
        }
        if kind == "workers"
            && let Some(Err(why)) = &of.usage
        {
            let _ = writeln!(text, "{}", fill(words.no_numbers, &[("why", why)]));
        }
        Ok(
            json!({"title": title, "fields": [field(words.count, &count.to_string())], "text": text}),
        )
    }

    fn worker_details(&self, read: &Read, account: &str, name: &str) -> Result<Value> {
        let words = self.words;
        let worker = read
            .of_account
            .get(account)
            .and_then(|of| of.workers.items.iter().find(|one| one.name == name))
            .with_context(|| words.gone)?;
        let mut fields = Vec::new();
        for (label, at) in [
            (words.deployed, worker.deployed),
            (words.changed, worker.changed),
            (words.created, worker.created),
        ] {
            if let Some(at) = at {
                fields.push(field(label, &when_text(at)));
            }
        }
        fields.push(field(
            words.served_at,
            &one_line(&worker_places(worker).join(", ")),
        ));
        fields.push(field(
            words.workers_logs,
            if worker.logs { words.on } else { words.off },
        ));
        if !worker.tags.is_empty() {
            fields.push(field(words.tags, &one_line(&worker.tags.join(", "))));
        }
        if !worker.id.is_empty() {
            fields.push(field(words.id, &worker.id));
        }
        let mut text = String::new();
        match read.usage_of(account, name) {
            Some(usage) => {
                let _ = writeln!(text, "{}", words.last_day);
                let _ = writeln!(
                    text,
                    "  {}: {}",
                    words.requests,
                    number_text(usage.requests)
                );
                let _ = writeln!(text, "  {}: {}", words.errors, number_text(usage.errors));
                if let Some(cpu) = usage.cpu_median {
                    let _ = writeln!(text, "  {}: {}", words.cpu, cpu_text(cpu));
                }
            }
            None => match read
                .of_account
                .get(account)
                .and_then(|of| of.usage.as_ref())
            {
                Some(Err(why)) => {
                    let _ = writeln!(text, "{}", fill(words.no_numbers, &[("why", why)]));
                }
                Some(Ok(_)) => {
                    let _ = writeln!(text, "{}", words.no_invocations);
                }
                None => {
                    let _ = writeln!(text, "{}", words.token_needed_hint);
                }
            },
        }
        let _ = writeln!(
            text,
            "\n{}",
            if worker.logs {
                words.logs_hint
            } else {
                words.logs_off_hint
            }
        );
        Ok(json!({"title": one_line(&worker.name), "fields": fields, "text": text}))
    }

    fn project_details(&self, read: &Read, account: &str, name: &str) -> Result<Value> {
        let words = self.words;
        let project = read
            .of_account
            .get(account)
            .and_then(|of| of.projects.items.iter().find(|one| one.name == name))
            .with_context(|| words.gone)?;
        let mut fields = vec![field(
            words.served_at,
            &one_line(&project_places(project).join(", ")),
        )];
        for (label, value) in [
            (words.production_branch, project.production_branch.clone()),
            (words.repository, project.repository.clone()),
            (words.id, project.id.clone()),
        ] {
            if !value.is_empty() {
                fields.push(field(label, &one_line(&value)));
            }
        }
        if let Some(at) = project.created {
            fields.push(field(words.created, &when_text(at)));
        }
        let mut text = String::new();
        for (title, deployment) in [
            (words.latest_deployment, &project.latest),
            (words.production_deployment, &project.production),
        ] {
            let Some(deployment) = deployment else {
                continue;
            };
            let _ = writeln!(text, "{title}");
            let state = words.deployment_status(&deployment.status);
            let mut line = format!("  {state}");
            if !deployment.stage.is_empty() {
                let _ = write!(line, " ({})", deployment.stage);
            }
            if let Some(at) = deployment.created {
                let _ = write!(line, " · {}", when_text(at));
            }
            let _ = writeln!(text, "{line}");
            for value in [
                &deployment.environment,
                &deployment.branch,
                &deployment.commit,
                &deployment.url,
            ] {
                if !value.is_empty() {
                    let _ = writeln!(text, "  {}", one_line(value));
                }
            }
            text.push('\n');
        }
        Ok(json!({"title": one_line(&project.name), "fields": fields, "text": text.trim_end()}))
    }

    fn store_details(&self, read: &Read, letter: &str, account: &str, id: &str) -> Result<Value> {
        let words = self.words;
        let n = StoreKind::ALL
            .iter()
            .position(|one| one.letter() == letter)
            .with_context(|| words.gone)?;
        let store = read
            .of_account
            .get(account)
            .and_then(|of| of.stores[n].items.iter().find(|one| one.id == id))
            .with_context(|| words.gone)?;
        let mut fields = vec![field(words.kind, store.kind.word())];
        if let Some(size) = store.size {
            fields.push(field(words.size, &size_text(size)));
        }
        if let Some(tables) = store.tables {
            fields.push(field(words.tables, &tables.to_string()));
        }
        for (label, value) in [
            (words.location, store.location.clone()),
            (words.jurisdiction, store.jurisdiction.clone()),
            (words.storage_class, store.class.clone()),
            (words.version, store.version.clone()),
            (words.id, store.id.clone()),
        ] {
            if !value.is_empty() {
                fields.push(field(label, &one_line(&value)));
            }
        }
        if let Some(at) = store.created {
            fields.push(field(words.created, &when_text(at)));
        }
        Ok(json!({"title": one_line(&store.name), "fields": fields, "text": ""}))
    }

    fn tunnel_details(&self, read: &Read, account: &str, id: &str) -> Result<Value> {
        let words = self.words;
        let tunnel = read
            .of_account
            .get(account)
            .and_then(|of| of.tunnels.items.iter().find(|one| one.id == id))
            .with_context(|| words.gone)?;
        let mut fields = vec![field(
            words.status_word,
            words.tunnel_status(&tunnel.status),
        )];
        for (label, at) in [
            (
                words.up_since,
                tunnel.up_since.filter(|_| tunnel.status == "healthy"),
            ),
            (
                words.down_since,
                tunnel.down_since.filter(|_| tunnel.status != "healthy"),
            ),
            (words.created, tunnel.created),
        ] {
            if let Some(at) = at {
                fields.push(field(label, &when_text(at)));
            }
        }
        if !tunnel.config.is_empty() {
            fields.push(field(words.configured, &tunnel.config));
        }
        fields.push(field(words.id, &tunnel.id));
        let mut text = String::new();
        let _ = writeln!(text, "{}", words.connections);
        if tunnel.connections.is_empty() {
            let _ = writeln!(text, "  {}", words.none);
        }
        for connection in &tunnel.connections {
            let mut line = format!("  {}", one_line(&connection.place));
            if !connection.version.is_empty() {
                let _ = write!(line, " · cloudflared {}", one_line(&connection.version));
            }
            if let Some(at) = connection.opened {
                let _ = write!(line, " · {}", when_text(at));
            }
            let _ = writeln!(text, "{line}");
        }
        let _ = writeln!(text, "\n{}", words.healthy_means);
        Ok(json!({"title": one_line(&tunnel.name), "fields": fields, "text": text}))
    }

    // ---- The chart below the zones ----

    fn series(&self, params: &Value) -> Result<Value> {
        let words = self.words;
        let view = rpc::text(params, "view")?;
        if view != ZONES {
            bail!("no chart {view:?}");
        }
        let item = params
            .get("item")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let parts: Vec<&str> = item.split(SEP).collect();
        let ["z", _, zone] = parts.as_slice() else {
            return Ok(json!({"series": []}));
        };
        let read = self.read_now();
        let Some(traffic) = read.traffic_of(zone) else {
            return Ok(json!({"series": []}));
        };
        let from = params.get("from").and_then(Value::as_i64);
        let to = params.get("to").and_then(Value::as_i64);
        let within = |at: i64| from.is_none_or(|from| at >= from) && to.is_none_or(|to| at <= to);
        #[allow(clippy::cast_precision_loss)]
        let points = |value: fn(&graphql::Hour) -> f64| -> Vec<[f64; 2]> {
            traffic
                .hours
                .iter()
                .filter(|hour| within(hour.at))
                .map(|hour| [hour.at as f64, value(hour)])
                .collect()
        };
        Ok(json!({"series": [
            {"id": "requests", "title": words.requests, "points": points(|hour| hour.requests)},
            {"id": "cached", "title": words.cached, "points": points(|hour| hour.cached)}
        ]}))
    }

    // ---- Actions ----

    fn act(&self, params: &Value) -> Result<Value> {
        let words = self.words;
        let item = params
            .get("item")
            .and_then(Value::as_str)
            .unwrap_or_default();
        match rpc::text(params, "action")? {
            "refresh" => {
                self.read_soon();
                Ok(json!({"note": words.reading_again}))
            }
            "dns" => {
                let parts: Vec<&str> = item.split(SEP).collect();
                if !matches!(parts.as_slice(), ["z", _, _]) {
                    bail!("{}", words.on_a_zone);
                }
                Ok(json!({"open": {"view": DNS, "item": item}}))
            }
            "logs" => {
                let parts: Vec<&str> = item.split(SEP).collect();
                if !matches!(parts.as_slice(), ["w", _, _]) {
                    bail!("{}", words.on_a_worker);
                }
                *guard(&self.shown_worker) = Some(item.to_owned());
                Ok(json!({"open": {"view": LOGS, "item": item}}))
            }
            "show" => self.show_or_hide(item),
            "login" => {
                let command = self.cf()?.command(&["auth", "login"]);
                self.wake();
                Ok(json!({"tab": {"title": words.sign_in_tab, "command": command}}))
            }
            "dashboard" => {
                let read = self.read_now();
                let url = dashboard_url(&read, item).with_context(|| words.no_page)?;
                self.peer.open(&url, OPEN_WITHIN)?;
                Ok(json!({"note": fill(words.opened, &[("url", &url)])}))
            }
            other => bail!("no action {other:?}"),
        }
    }

    fn show_or_hide(&self, id: &str) -> Result<Value> {
        let words = self.words;
        let read = self.read_now();
        let Some((_, name)) = all_accounts(&read).into_iter().find(|(one, _)| one == id) else {
            bail!("{}", words.on_an_account);
        };
        let name = &one_line(&name);
        self.folder.as_ref().with_context(|| words.no_folder)?;
        // On the newest file: what another run (the window, the web page) hid meanwhile stays.
        let note = self.hidden.change(|hidden| -> Result<String> {
            if let Some(at) = hidden.iter().position(|one| one == id) {
                hidden.remove(at);
                return Ok(fill(words.shown_note, &[("account", name)]));
            }
            if shown_with(&read, hidden).len() <= 1 {
                bail!("{}", fill(words.last_shown, &[("account", name)]));
            }
            hidden.push(id.to_owned());
            Ok(fill(words.hidden_note, &[("account", name)]))
        })??;
        self.wake();
        self.told();
        Ok(json!({"note": note}))
    }

    // ---- The analytics token (sources) ----

    fn sources_asked(&self, method: &str, params: &Value) -> Result<Value> {
        let words = self.words;
        let asked = Asked::read(params)?;
        if asked.view != TOKEN {
            bail!("no sources view {:?}", asked.view);
        }
        match method {
            "sources/list" => Ok(sources::listed(&self.entries(), &[])),
            "sources/add" => {
                if self.token().is_some() {
                    bail!("{}", words.one_token);
                }
                let name = one_line(asked.text("name"));
                if name.is_empty() {
                    bail!("{}", words.name_needed);
                }
                let Some(FieldValue::Secret(secret)) = asked.fields.get("token") else {
                    bail!("{}", words.token_needed);
                };
                let kept = Kept {
                    name: name.clone(),
                    secret: secret.clone(),
                };
                self.tried(&kept)?;
                self.token_now(Some(&kept))?;
                Ok(json!({"id": name, "note": words.token_added}))
            }
            "sources/update" => {
                let id = asked.id()?.to_owned();
                let was = self
                    .token()
                    .filter(|one| one.name == id)
                    .with_context(|| words.gone)?;
                let Some(FieldValue::Secret(secret)) = asked.fields.get("token") else {
                    return Ok(json!({"note": words.unchanged}));
                };
                let kept = Kept {
                    name: was.name,
                    secret: secret.clone(),
                };
                self.tried(&kept)?;
                self.token_now(Some(&kept))?;
                Ok(json!({"note": words.token_added}))
            }
            "sources/remove" => {
                let id = asked.id()?.to_owned();
                if self.token().is_none_or(|one| one.name != id) {
                    bail!("{}", words.gone);
                }
                self.token_now(None)?;
                Ok(json!({"note": words.removed}))
            }
            other => bail!("no method {other:?}"),
        }
    }

    /// A token tried before it is kept: GraphQL asked of a zone read (or of none).
    fn tried(&self, kept: &Kept) -> Result<()> {
        let token = self.token_value(kept)?;
        let analytics = self.analytics.as_ref().map_err(|why| anyhow!("{why}"))?;
        let zone = self
            .read_now()
            .zones
            .items
            .first()
            .map(|zone| zone.id.clone());
        analytics
            .try_token(&token, zone.as_deref())
            .map_err(|error| {
                anyhow!(
                    "{}",
                    fill(
                        self.words.token_refused,
                        &[("why", &said(self.words, &error))]
                    )
                )
            })
    }

    /// The token added, replaced (`kept`, tried) or removed (`None`): kept, and what the token
    /// before said is gone (its error; removed, its numbers); then read again, since a read
    /// under way took the token before.
    fn token_now(&self, kept: Option<&Kept>) -> Result<()> {
        self.folder.as_ref().with_context(|| self.words.no_folder)?;
        self.token.change(|token| *token = kept.cloned())?;
        {
            let mut read = guard(&self.read);
            read.token_error = None;
            if kept.is_none() {
                read.traffic.clear();
                for of in read.of_account.values_mut() {
                    of.usage = None;
                }
            }
        }
        self.told();
        self.read_soon();
        Ok(())
    }

    fn entries(&self) -> Vec<Entry> {
        let words = self.words;
        let read = self.read_now();
        self.token()
            .into_iter()
            .map(|kept| {
                let zones = read.traffic.values().filter(|one| one.is_ok()).count();
                let state = match (&read.token_error, read.at) {
                    (Some(why), _) => (why.clone(), "wrong"),
                    (None, None) => (words.not_read.to_owned(), "waiting"),
                    (None, Some(_)) => (
                        fill(words.token_read, &[("zones", &zones.to_string())]),
                        "fine",
                    ),
                };
                Entry {
                    id: kept.name.clone(),
                    fields: vec![
                        ("name".to_owned(), FieldValue::Text(kept.name.clone())),
                        ("token".to_owned(), FieldValue::Secret(kept.secret.clone())),
                    ],
                    from: sources::From::Here,
                    state: Some(state),
                    read: read.at,
                    count: Some(zones as u64),
                }
            })
            .collect()
    }

    // ---- A Worker's logs, followed ----

    fn open_log(self: &Arc<Self>, params: &Value) -> Result<Value> {
        let words = self.words;
        let item = params
            .get("item")
            .and_then(Value::as_str)
            .filter(|item| !item.is_empty())
            .map(str::to_owned)
            .or_else(|| guard(&self.shown_worker).clone())
            .with_context(|| words.on_a_worker)?;
        let parts: Vec<&str> = item.split(SEP).collect();
        let ["w", account, worker] = parts.as_slice() else {
            bail!("{}", words.on_a_worker);
        };
        // Only a Worker read, of an account shown: what any view could have shown.
        let read = self.read_now();
        let known = read
            .of_account
            .get(*account)
            .is_some_and(|of| of.workers.items.iter().any(|one| one.name == *worker));
        if !known || !self.is_shown(&read, account) {
            bail!("{}", words.gone);
        }
        let following = self.cf()?.follow(
            account,
            &["observability", "tail", &format!("--worker={worker}")],
        )?;
        let stream = format!("log-{}", self.streams_made.fetch_add(1, Ordering::Relaxed));
        guard(&self.streams).insert(
            stream.clone(),
            Stream {
                stopper: following.stopper(),
            },
        );
        // Opened again (`since`: its last line's time): the tail is live only, so what came while
        // it was closed is not had; a line at or before `since` (shown already) is dropped.
        let since = params.get("since").and_then(Value::as_i64);
        let plugin = Arc::clone(self);
        let told = stream.clone();
        std::thread::spawn(move || plugin.tell_lines(&told, &following, since));
        Ok(json!({"stream": stream, "title": one_line(worker), "sources": []}))
    }

    /// Tells a followed log's lines as they come, gathered a moment at a time, then its end; none
    /// at or before `since`.
    fn tell_lines(&self, stream: &str, following: &Following, since: Option<i64>) {
        let mut gathered: Vec<Value> = Vec::new();
        let mut last = now_millis();
        let mut said_err = String::new();
        loop {
            let got = following.lines.recv_timeout(GATHER);
            let quiet = matches!(got, Err(RecvTimeoutError::Timeout));
            let ended = match got {
                Ok(Printed::Out(line)) => {
                    if !line.trim().is_empty() {
                        let told = event_line(&line, &mut last);
                        if since.is_none_or(|since| told["time"].as_i64() > Some(since)) {
                            gathered.push(told);
                        }
                    }
                    None
                }
                Ok(Printed::Err(line)) => {
                    if said_err.len() < SAID_KEPT {
                        said_err.push_str(&line);
                        said_err.push('\n');
                    }
                    // cf's notices (connected, reconnecting, no events lately) as lines of
                    // their own; its error's box is told at the end.
                    let notice = line.trim();
                    let boxed = notice.starts_with(['┌', '│', '└', '→']);
                    if !notice.is_empty() && !boxed {
                        gathered.push(
                            json!({"time": now_millis(), "text": log_text(notice), "source": "cf"}),
                        );
                    }
                    None
                }
                Ok(Printed::Ended(code)) => Some(code),
                Err(RecvTimeoutError::Timeout) => None,
                Err(RecvTimeoutError::Disconnected) => Some(None),
            };
            if !gathered.is_empty() && (ended.is_some() || gathered.len() >= LINES_MOST || quiet) {
                // Closed by UnifyTerm: nothing more is said of it, these lines neither.
                if guard(&self.streams).contains_key(stream) {
                    for chunk in gathered.chunks(LINES_MOST) {
                        self.peer
                            .notify("log/lines", &json!({"stream": stream, "lines": chunk}));
                    }
                }
                gathered.clear();
            }
            if let Some(code) = ended {
                let open = guard(&self.streams).remove(stream).is_some();
                if open {
                    let why = match code {
                        Some(0) => self.words.log_ended.to_owned(),
                        _ => format!(
                            "{}: {}",
                            self.words.log_ended,
                            self.trouble_text(&cli::trouble_of(self.words, &said_err))
                        ),
                    };
                    self.peer
                        .notify("log/ended", &json!({"stream": stream, "why": why}));
                }
                return;
            }
        }
    }

    fn close_log(&self, params: &Value) -> Result<Value> {
        let stream = rpc::text(params, "stream")?;
        if let Some(closed) = guard(&self.streams).remove(stream) {
            closed.stopper.stop();
        }
        Ok(json!({}))
    }
}

/// The zones of the accounts shown.
fn shown_zones<'a>(read: &'a Read, shown: &'a [String]) -> impl Iterator<Item = &'a Zone> + 'a {
    read.zones
        .items
        .iter()
        .filter(move |zone| shown.contains(&zone.account))
}

/// Every account read, with the name it is shown by (its id, when it has none), in the one order
/// of every view: by that name, then id. Those cf lists, and those only zones are of.
/// The accounts shown when `hidden` are hidden: all, less the hidden. One always stays shown:
/// every account read hidden (those left shown are gone from the login since) shows them all,
/// rather than empty views.
fn shown_with(read: &Read, hidden: &[String]) -> Vec<(String, String)> {
    let mut all = all_accounts(read);
    if !all.iter().all(|(id, _)| hidden.contains(id)) {
        all.retain(|(id, _)| !hidden.contains(id));
    }
    all
}

fn all_accounts(read: &Read) -> Vec<(String, String)> {
    let mut all: Vec<(String, String)> = read
        .accounts
        .items
        .iter()
        .map(|account| {
            let name = if account.name.is_empty() {
                &account.id
            } else {
                &account.name
            };
            (account.id.clone(), name.clone())
        })
        .collect();
    for zone in &read.zones.items {
        if !zone.account.is_empty() && !all.iter().any(|(id, _)| *id == zone.account) {
            all.push((zone.account.clone(), zone.account.clone()));
        }
    }
    all.sort_by(|a, b| {
        a.1.to_lowercase()
            .cmp(&b.1.to_lowercase())
            .then(a.0.cmp(&b.0))
    });
    all
}

/// A list's items read, and whether it was cut.
fn items_of<T>(listed: &Listed, read: impl Fn(&Value) -> Option<T>) -> (Vec<T>, bool) {
    (listed.items.iter().filter_map(read).collect(), listed.cut)
}

/// A thread's answer; a thread that stopped on an error is a failed read.
fn joined<T>(handle: std::thread::ScopedJoinHandle<'_, Result<T>>, words: &Words) -> Result<T> {
    handle
        .join()
        .unwrap_or_else(|_| Err(anyhow!("{}", words.stopped_on_error)))
}

/// What changed of the tunnels shown before and now: one gone down or degraded, one healthy
/// again. Nothing on the first read, nor of a tunnel not read before.
fn tunnel_notices(words: &Words, before: &Read, now: &Read) -> Vec<(String, String)> {
    let mut notices = Vec::new();
    for (account, of) in &now.of_account {
        let Some(was) = before.of_account.get(account) else {
            continue;
        };
        if of.tunnels.error.is_some() {
            continue;
        }
        for tunnel in &of.tunnels.items {
            let Some(old) = was.tunnels.items.iter().find(|one| one.id == tunnel.id) else {
                continue;
            };
            if old.status == tunnel.status {
                continue;
            }
            let status = words.tunnel_status(&tunnel.status);
            if tunnel.trouble() {
                notices.push((
                    fill(
                        words.tunnel_trouble,
                        &[("tunnel", &one_line(&tunnel.name)), ("status", status)],
                    ),
                    String::new(),
                ));
            } else if tunnel.status == "healthy" && old.trouble() {
                notices.push((
                    fill(words.tunnel_back, &[("tunnel", &one_line(&tunnel.name))]),
                    String::new(),
                ));
            }
        }
    }
    notices
}

/// Which of `filters` is named `name` (none, or one unknown: the first, All).
fn filter_at(filters: &[&str], name: Option<&str>) -> usize {
    name.and_then(|name| filters.iter().position(|one| *one == name))
        .unwrap_or(0)
}

/// An error's words, as the person reads them.
fn said(words: &Words, error: &anyhow::Error) -> String {
    let text = match error.downcast_ref::<Trouble>() {
        Some(Trouble::SignedOut) => words.signed_out.to_owned(),
        Some(Trouble::Refused(said) | Trouble::Failed(said)) => said.clone(),
        None => cli::hide_tokens(&format!("{error:#}")),
    };
    shortened(&one_line(&text), REASON_MOST)
}

/// What an error was: cf's trouble, or a failure.
fn trouble(error: &anyhow::Error) -> Trouble {
    error
        .downcast_ref::<Trouble>()
        .cloned()
        .unwrap_or_else(|| Trouble::Failed(cli::hide_tokens(&format!("{error:#}"))))
}

fn ttl_text(words: &Words, ttl: u64) -> String {
    if ttl <= 1 {
        words.auto.to_owned()
    } else {
        format!("{ttl} s")
    }
}

/// A number as people write it: `80`, `0.5`.
fn number_text(number: f64) -> String {
    if number.fract() == 0.0 && number.abs() < 1e15 {
        format!("{number:.0}")
    } else {
        format!("{number:.2}")
    }
}

/// A CPU time given in microseconds: `850 µs`, `1.2 ms`.
fn cpu_text(micros: f64) -> String {
    if micros < 1000.0 {
        format!("{micros:.0} µs")
    } else {
        format!("{:.1} ms", micros / 1000.0)
    }
}

fn size_text(bytes: u64) -> String {
    #[allow(clippy::cast_precision_loss)]
    let bytes_f = bytes as f64;
    if bytes < 1024 {
        format!("{bytes} B")
    } else if bytes < 1024 * 1024 {
        format!("{:.1} KiB", bytes_f / 1024.0)
    } else if bytes < 1024 * 1024 * 1024 {
        format!("{:.1} MiB", bytes_f / 1024.0 / 1024.0)
    } else {
        format!("{:.1} GiB", bytes_f / 1024.0 / 1024.0 / 1024.0)
    }
}

/// Where a Worker answers: its domains, and workers.dev when on.
fn worker_places(worker: &Worker) -> Vec<String> {
    let mut places = worker.domains.clone();
    if worker.workers_dev {
        places.push("workers.dev".to_owned());
    }
    places
}

/// Where a Pages project answers: its domains (its pages.dev one among them).
fn project_places(project: &Project) -> Vec<String> {
    let mut places = project.domains.clone();
    if places.is_empty() && !project.subdomain.is_empty() {
        places.push(project.subdomain.clone());
    }
    places
}

/// Where a store is kept: its location, and its jurisdiction when it is not the default one (the
/// details still say it).
fn store_place(store: &Store) -> String {
    let jurisdiction = match store.jurisdiction.as_str() {
        "default" => "",
        other => other,
    };
    match (store.location.is_empty(), jurisdiction.is_empty()) {
        (false, false) => format!("{} ({jurisdiction})", store.location),
        (false, true) => store.location.clone(),
        (true, _) => jurisdiction.to_owned(),
    }
}

/// A tunnel's data centres, each once, as its connections are.
fn places_of(tunnel: &Tunnel) -> Vec<String> {
    let mut places: Vec<String> = Vec::new();
    for connection in &tunnel.connections {
        if !connection.place.is_empty() && !places.contains(&connection.place) {
            places.push(connection.place.clone());
        }
    }
    places
}

fn deployment_state(words: &Words, deployment: &model::Deployment) -> Value {
    let word = words.deployment_status(&deployment.status);
    match deployment.status.as_str() {
        "success" => json!({"text": word, "color": "green"}),
        "failure" => json!({"text": word, "color": "red"}),
        "active" | "idle" => json!({"text": word, "color": "yellow"}),
        _ => json!(word),
    }
}

/// Text of a log as it is told: on one line (it is written by others), any token cut, at most
/// [`LINE_MOST`] characters. Its ANSI colours stay: UnifyTerm shows their 8 colours and bold in
/// its theme and drops every other sequence. All else as [`one_line`].
fn log_text(text: &str) -> String {
    let lined: Vec<String> = text.split('\u{1b}').map(one_line).collect();
    shortened(&cli::hide_tokens(&lined.join("\u{1b}")), LINE_MOST)
}

/// A line of `cf observability tail`: one event as JSON (its time, level, message, and the
/// request it is of); a line that is not JSON is shown as it is, at the last line's time.
fn event_line(line: &str, last: &mut i64) -> Value {
    let Ok(event) = serde_json::from_str::<Value>(line) else {
        return json!({"time": *last, "text": log_text(line)});
    };
    let meta = event.get("$metadata").unwrap_or(&Value::Null);
    let text_at = |value: &Value, key: &str| {
        value
            .get(key)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|one| !one.is_empty())
            .map(str::to_owned)
    };
    let time = event
        .get("timestamp")
        .and_then(Value::as_i64)
        .or_else(|| meta.get("startTime").and_then(Value::as_i64))
        .unwrap_or(*last);
    *last = time;
    let request = {
        let method = text_at(meta, "method").or_else(|| {
            event
                .pointer("/$workers/event/request/method")
                .and_then(Value::as_str)
                .map(str::to_owned)
        });
        let url = text_at(meta, "url").or_else(|| {
            event
                .pointer("/$workers/event/request/url")
                .and_then(Value::as_str)
                .map(str::to_owned)
        });
        let status = meta.get("statusCode").and_then(Value::as_u64).or_else(|| {
            event
                .pointer("/$workers/event/response/status")
                .and_then(Value::as_u64)
        });
        let mut words: Vec<String> = Vec::new();
        words.extend(method);
        words.extend(url);
        words.extend(status.map(|status| status.to_string()));
        words.join(" ")
    };
    let message = text_at(meta, "message")
        .or_else(|| text_at(meta, "error"))
        .or_else(|| {
            event.get("source").and_then(|source| match source {
                Value::String(text) => Some(text.clone()),
                Value::Null => None,
                other => Some(other.to_string()),
            })
        });
    let text = match (message, request.is_empty()) {
        (Some(message), true) => message,
        (Some(message), false) => format!("{message} · {request}"),
        (None, false) => request,
        (None, true) => line.to_owned(),
    };
    let mut told = json!({"time": time, "text": log_text(&text)});
    if let Some(source) = text_at(meta, "service").or_else(|| {
        event
            .pointer("/$workers/scriptName")
            .and_then(Value::as_str)
            .map(str::to_owned)
    }) {
        told["source"] = json!(shortened(&one_line(&source), LINE_MOST));
    }
    let level = text_at(meta, "level").map(|level| level.to_lowercase());
    let level = match level.as_deref() {
        Some("error" | "fatal") => Some("error"),
        Some("warn" | "warning") => Some("warn"),
        Some("debug") => Some("debug"),
        _ if meta.get("error").is_some_and(|error| !error.is_null()) => Some("error"),
        _ => None,
    };
    if let Some(level) = level {
        told["level"] = json!(level);
    }
    told
}

/// Whether `text` is safe in a URL's path as it is: an id Cloudflare gives.
fn plain_id(text: &str) -> bool {
    !text.is_empty()
        && text
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.')
}

/// The dashboard's page of a row.
fn dashboard_url(read: &Read, item: &str) -> Option<String> {
    let parts: Vec<&str> = item.split(SEP).collect();
    let account = match parts.as_slice() {
        [account] | [_, account, ..] => *account,
        [] => return None,
    };
    if !plain_id(account) {
        return None;
    }
    let encoded = |text: &str| urlencoding::encode(text).into_owned();
    match parts.as_slice() {
        [_] | ["a", _] => Some(format!("{DASH}/{account}")),
        ["z", _, zone] => Some(format!(
            "{DASH}/{account}/{}",
            encoded(&read.zone(zone)?.name)
        )),
        ["r", _, zone, _] => Some(format!(
            "{DASH}/{account}/{}/dns/records",
            encoded(&read.zone(zone)?.name)
        )),
        ["g", _, "workers" | "pages"] => Some(format!("{DASH}/{account}/workers-and-pages")),
        ["g", _, "d"] => Some(format!("{DASH}/{account}/workers/d1")),
        ["d", _, uuid] if plain_id(uuid) => {
            Some(format!("{DASH}/{account}/workers/d1/databases/{uuid}"))
        }
        ["g", _, "k"] => Some(format!("{DASH}/{account}/workers/kv/namespaces")),
        ["k", _, id] if plain_id(id) => {
            Some(format!("{DASH}/{account}/workers/kv/namespaces/{id}"))
        }
        ["g", _, "b"] => Some(format!("{DASH}/{account}/r2/overview")),
        ["b", _, name] => Some(format!(
            "{DASH}/{account}/r2/default/buckets/{}",
            encoded(name)
        )),
        ["w", _, name] => Some(format!(
            "{DASH}/{account}/workers/services/view/{}/production",
            encoded(name)
        )),
        ["p", _, name] => Some(format!("{DASH}/{account}/pages/view/{}", encoded(name))),
        ["t", _, id] if plain_id(id) => Some(format!(
            "{ZERO_TRUST}/{account}/networks/tunnels/cfd_tunnel/{id}/edit"
        )),
        _ => None,
    }
}

/// The plugin as the protocol's loop holds it: shared with the threads it starts.
struct Shared(Arc<Plugin>);

impl rpc::Plugin for Shared {
    fn manifest(&self) -> Value {
        self.0.manifest_of()
    }

    fn answer(&self, method: &str, params: &Value) -> std::result::Result<Value, Refusal> {
        let plugin = &self.0;
        // A run for agents changes nothing: held here, whatever is asked.
        let changes = method == "action/run"
            || method.starts_with("log/")
            || matches!(method, "sources/add" | "sources/update" | "sources/remove");
        if !plugin.hello.person_acts() && changes {
            return Err(anyhow!("{}", plugin.words.agents_only_read).into());
        }
        // A run that reads when asked (agents, the web page), whatever it is asked first.
        if !plugin.watches()
            && matches!(
                method,
                "rows/list" | "row/get" | "stats/get" | "series/list"
            )
        {
            plugin.read_if_old();
        }
        match method {
            "rows/list" => Ok(plugin.rows(params)?),
            "row/get" => Ok(plugin.row(params)?),
            "stats/get" => Ok(plugin.stats(params)?),
            "series/list" => Ok(plugin.series(params)?),
            "action/run" => Ok(plugin.act(params)?),
            "log/open" => Ok(plugin.open_log(params)?),
            "log/close" => Ok(plugin.close_log(params)?),
            "sources/list" | "sources/add" | "sources/update" | "sources/remove" => {
                Ok(plugin.sources_asked(method, params)?)
            }
            other => Err(Refusal::no_method(other)),
        }
    }

    /// For the web page: read when asked, nothing told, the hidden accounts and the token changed
    /// on the newest file, actions and logs as in the window.
    fn knows_web(&self) -> bool {
        true
    }

    fn start(self: Arc<Self>) {
        let plugin = Arc::clone(&self.0);
        if plugin.hello.started_for != StartedFor::Window {
            return;
        }
        let (wake, woken) = std::sync::mpsc::channel();
        *guard(&plugin.wake) = Some(wake);
        std::thread::spawn(move || plugin.watch(&woken));
    }

    fn stop(&self) {
        guard(&self.0.wake).take();
        for (_, stream) in guard(&self.0.streams).drain() {
            stream.stopper.stop();
        }
    }
}

fn main() {
    rpc::serve("unifyterm-cloudflare", |hello, peer| {
        Shared(Arc::new(Plugin::greeted(hello, peer)))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_event_says_its_time_level_message_and_request() {
        let mut last = 5;
        let line = json!({"timestamp": 1_765_000_000_000_i64, "$metadata": {"level": "error",
            "message": "boom", "service": "made-up-worker", "url": "https://made-up.example/x",
            "statusCode": 500}})
        .to_string();
        let told = event_line(&line, &mut last);
        assert_eq!(told["time"], 1_765_000_000_000_i64);
        assert_eq!(told["level"], "error");
        assert_eq!(told["source"], "made-up-worker");
        assert_eq!(told["text"], "boom · https://made-up.example/x 500");
        assert_eq!(last, 1_765_000_000_000);
        let plain = event_line("not json", &mut last);
        assert_eq!(plain["time"], 1_765_000_000_000_i64);
        assert_eq!(plain["text"], "not json");
        let request = event_line(
            &json!({"timestamp": 7, "$metadata": {"method": "GET", "url": "https://made-up.example/",
                "statusCode": 200}}).to_string(),
            &mut last,
        );
        assert_eq!(request["text"], "GET https://made-up.example/ 200");
        assert!(request.get("level").is_none());
        // Written by others, JSON or not: no line of its own, no text turned around.
        let raw = event_line("\u{1b}[2Jcleared\u{2028}and \u{202e}turned", &mut last);
        // Its colours are UnifyTerm's to show (and to drop what is not one).
        assert_eq!(raw["text"], "\u{1b}[2Jcleared and \u{fffd}turned");
        let coloured = event_line(
            &json!({"timestamp": 9, "$metadata": {"message": "\u{1b}[31mred\u{1b}[0m\nnext"}})
                .to_string(),
            &mut last,
        );
        assert_eq!(coloured["text"], "\u{1b}[31mred\u{1b}[0m next");
        let named = event_line(
            &json!({"timestamp": 8, "$metadata": {"message": "m", "service": "w\n\u{1b}x"}})
                .to_string(),
            &mut last,
        );
        assert_eq!(named["source"], "w \u{fffd}x");
    }

    #[test]
    fn dashboard_pages_by_row_and_only_for_plain_ids() {
        let mut read = Read::default();
        read.zones.items.push(
            model::zone(&json!({"id": "z1", "name": "made-up.example", "account": {"id": "a1"}}))
                .expect("a zone"),
        );
        let url = |parts: &[&str]| dashboard_url(&read, &id_of(parts));
        assert_eq!(
            url(&["a1"]).as_deref(),
            Some("https://dash.cloudflare.com/a1")
        );
        assert_eq!(
            url(&["z", "a1", "z1"]).as_deref(),
            Some("https://dash.cloudflare.com/a1/made-up.example")
        );
        assert_eq!(
            url(&["r", "a1", "z1", "r1"]).as_deref(),
            Some("https://dash.cloudflare.com/a1/made-up.example/dns/records")
        );
        assert_eq!(
            url(&["w", "a1", "my worker"]).as_deref(),
            Some("https://dash.cloudflare.com/a1/workers/services/view/my%20worker/production")
        );
        assert_eq!(url(&["z", "a1", "gone"]), None);
        assert_eq!(url(&["w", "a1/../x", "w"]), None);
        assert_eq!(url(&["t", "a1", "a/b"]), None);
    }

    #[test]
    fn numbers_cpu_times_and_sizes_as_people_write_them() {
        assert_eq!(number_text(80.0), "80");
        assert_eq!(number_text(0.5), "0.50");
        assert_eq!(cpu_text(850.0), "850 µs");
        assert_eq!(cpu_text(1250.0), "1.2 ms");
        assert_eq!(size_text(512), "512 B");
        assert_eq!(size_text(3 * 1024 * 1024), "3.0 MiB");
    }

    #[test]
    fn a_store_s_place_leaves_out_the_default_jurisdiction_with_or_without_a_location() {
        let place = |location: &str, jurisdiction: &str| {
            store_place(&Store {
                location: location.to_owned(),
                jurisdiction: jurisdiction.to_owned(),
                ..model::namespace(&json!({"id": "n", "title": "n"})).expect("a namespace")
            })
        };
        assert_eq!(place("weur", "eu"), "weur (eu)");
        assert_eq!(place("weur", "default"), "weur");
        assert_eq!(place("weur", ""), "weur");
        assert_eq!(place("", "eu"), "eu");
        assert_eq!(place("", "default"), "");
        assert_eq!(place("", ""), "");
    }

    #[test]
    fn tunnels_tell_when_they_go_down_and_come_back() {
        let words = Words::of(false);
        let tunnel = |status: &str| {
            model::tunnel(&json!({"id": "t1", "name": "home", "status": status})).expect("a tunnel")
        };
        let read = |status: &str| {
            let mut read = Read::default();
            let mut of = AccountRead::default();
            of.tunnels.items.push(tunnel(status));
            read.of_account.insert("a1".into(), of);
            read
        };
        assert_eq!(
            tunnel_notices(words, &Read::default(), &read("down")),
            Vec::new()
        );
        let down = tunnel_notices(words, &read("healthy"), &read("down"));
        assert_eq!(down.len(), 1);
        assert!(down[0].0.contains("home"), "{down:?}");
        assert_eq!(
            tunnel_notices(words, &read("down"), &read("down")),
            Vec::new()
        );
        assert_eq!(
            tunnel_notices(words, &read("down"), &read("healthy")).len(),
            1
        );
        assert_eq!(
            tunnel_notices(words, &read("inactive"), &read("healthy")),
            Vec::new()
        );
    }
}
