//! UnifyTerm's AWS plugin: the person's machines (EC2), alarms (CloudWatch) and functions
//! (Lambda), over their own AWS CLI profiles, with each row's details beside it, a machine's CPU
//! below, a function's logs as they come, and a machine started, stopped or rebooted when the
//! person says so (`docs/design-aws.md`).
//!
//! Everything goes through the person's `aws` (CLI v2): signing in is the CLI's, and the plugin
//! keeps no key and no token, only which profiles are shown. In a window's run the shown profiles
//! are read in the background every `refresh_seconds`; a run for agents (`ut mcp`) reads when a
//! tool is called, changes nothing and writes nothing.

mod cli;
mod model;
mod profiles;
mod tools;
mod words;

use std::collections::{BTreeMap, HashMap};
use std::fmt::Write as _;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use anyhow::{Context as _, Result, bail};
use serde_json::{Value, json};
use ut_plugin_kit::command::{Following, Printed, Program, Stopper};
use ut_plugin_kit::kept::Kept;
use ut_plugin_kit::rpc::{self, ASKED_WITHIN, Hello, Peer, Refusal, StartedFor};
use ut_plugin_kit::text::{fill, one_line, shortened};

use crate::cli::{Aws, CALL_WITHIN, Place, Trouble};
use crate::model::{Alarm, Function, Machine};
use crate::profiles::{Profile, SignIn};
use crate::words::Words;

pub const PROFILES: &str = "profiles";
pub const MACHINES: &str = "machines";
pub const ALARMS: &str = "alarms";
pub const FUNCTIONS: &str = "functions";
pub const LOGS: &str = "logs";
/// Separates the parts of a row's id (no profile, region or name holds it).
const SEP: char = '\u{1f}';
const REFRESH_DEFAULT: u64 = 60;
const REFRESH_LEAST: u64 = 30;
const REFRESH_MOST: u64 = 3600;
/// The most of each list read in a profile and region.
pub const LIST_MOST: usize = 1000;
/// The most regions read in a profile (the setting `regions = "all"`).
const REGIONS_MOST: usize = 20;
/// `aws` processes reading in the background at once (each a Python of about 50 MB).
const READS_AT_ONCE: usize = 8;
/// Profiles whose config is asked side by side (each five calls at once).
const PROFILES_AT_ONCE: usize = 4;
/// Regions of a profile read side by side.
const REGIONS_AT_ONCE: usize = 4;
/// Functions whose metrics one `get-metric-data` asks (two queries each, of 500 at most).
const FUNCTIONS_A_CALL: usize = 250;
/// A machine's CPU: the hours shown and the points' period (seconds), kept this long.
const CPU_HOURS: i64 = 3;
const CPU_PERIOD: u64 = 300;
const CPU_KEPT: Duration = Duration::from_secs(60);
/// A function's log events read: the last hour's, at most this many shown.
pub const LOG_EVENTS_MOST: usize = 200;
const LOG_EVENTS_READ: &str = "500";
/// An alarm's last state changes shown.
const HISTORY_MOST: &str = "10";
/// Characters of an error shown in a row.
const REASON_MOST: usize = 300;
/// The most lines in one `log/lines` (UnifyTerm drops more), and how long lines are gathered.
const LINES_MOST: usize = 1000;
const GATHER: Duration = Duration::from_millis(100);
const HOUR_MILLIS: i64 = 60 * 60 * 1000;
/// A function's invocations and errors: one sum over the day past.
const DAY_SECONDS: u64 = 86_400;
/// A read a row's details (or the chart below) waits for: less than UnifyTerm waits for them.
const DETAILS_WITHIN: Duration = Duration::from_secs(7);
/// Asking UnifyTerm to open a page.
const OPEN_WITHIN: Duration = Duration::from_secs(5);
/// The details' share of a view's width (UnifyTerm 0.40).
const DETAILS_SHARE: f64 = 0.5;
/// The file of the profiles shown, in the plugin's folder.
const SHOWN_FILE: &str = "shown.json";

fn guard<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

pub fn now_millis() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

/// A time in this machine's zone, to the second.
pub fn when_text(millis: i64) -> String {
    chrono::DateTime::from_timestamp_millis(millis)
        .map(|time| {
            time.with_timezone(&chrono::Local)
                .format("%Y-%m-%d %H:%M:%S")
                .to_string()
        })
        .unwrap_or_default()
}

fn field(label: &str, value: &str) -> Value {
    json!({"label": label, "value": value})
}

/// One list of a profile and region as read: what was read, why not, whether it was cut.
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

/// What a profile and region's last read came to.
#[derive(Debug, Clone, Default)]
pub struct Snapshot {
    pub at: Option<i64>,
    pub machines: Part<Machine>,
    pub alarms: Part<Alarm>,
    pub functions: Part<Function>,
}

/// Who a profile is (`sts get-caller-identity`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Identity {
    pub account: String,
    pub arn: String,
}

impl Identity {
    /// The ARN's last part: `user/ana`, `assumed-role/Admin/ana`.
    pub fn who(&self) -> &str {
        self.arn.rsplit(':').next().unwrap_or(&self.arn)
    }
}

/// A profile's last read: who it is, or why it could not be read, and its regions.
#[derive(Debug, Clone, Default)]
pub struct Signed {
    pub at: Option<i64>,
    pub identity: Option<Identity>,
    pub trouble: Option<Trouble>,
    pub regions: Vec<String>,
}

/// The regions the settings add to each profile's own.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Regions {
    Named(Vec<String>),
    All,
}

fn regions_setting(setting: Option<&Value>) -> Regions {
    match setting {
        Some(Value::String(all)) if all.trim().eq_ignore_ascii_case("all") => Regions::All,
        Some(Value::String(one)) if !one.trim().is_empty() => {
            Regions::Named(vec![one.trim().to_owned()])
        }
        Some(Value::Array(names)) => {
            let mut kept: Vec<String> = Vec::new();
            for name in names.iter().filter_map(Value::as_str).map(str::trim) {
                if !name.is_empty() && !kept.iter().any(|one| one == name) {
                    kept.push(name.to_owned());
                }
            }
            Regions::Named(kept)
        }
        _ => Regions::Named(Vec::new()),
    }
}

/// The views' filters, each a position in its list of words.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MachineFilter {
    All,
    Trouble,
    Running,
    Stopped,
}

impl MachineFilter {
    const ALL: [Self; 4] = [Self::All, Self::Trouble, Self::Running, Self::Stopped];

    fn holds(self, machine: &Machine, troubled: bool) -> bool {
        match self {
            Self::All => true,
            Self::Trouble => troubled,
            Self::Running => machine.running(),
            Self::Stopped => machine.stopped(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AlarmFilter {
    All,
    Ringing,
    NoData,
    Fine,
}

impl AlarmFilter {
    const ALL: [Self; 4] = [Self::All, Self::Ringing, Self::NoData, Self::Fine];

    fn holds(self, alarm: &Alarm) -> bool {
        match self {
            Self::All => true,
            Self::Ringing => alarm.ringing(),
            Self::NoData => alarm.no_data(),
            Self::Fine => alarm.state == "OK",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FunctionFilter {
    All,
    Failing,
    Old,
}

impl FunctionFilter {
    const ALL: [Self; 3] = [Self::All, Self::Failing, Self::Old];

    fn holds(self, function: &Function, today: &str) -> bool {
        match self {
            Self::All => true,
            Self::Failing => function.failing(),
            Self::Old => model::deprecated(&function.runtime, today).is_some(),
        }
    }
}

/// Which of `filters` is named `name` (none, or one unknown: the first, All).
fn filter_at(filters: &[&str], name: Option<&str>) -> usize {
    name.and_then(|name| filters.iter().position(|one| *one == name))
        .unwrap_or(0)
}

fn today() -> String {
    chrono::Local::now().format("%Y-%m-%d").to_string()
}

/// Machines' CPU points by their row's id, and when they were read.
type CpuKept = HashMap<String, (Instant, Vec<[f64; 2]>)>;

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
                .unwrap_or_else(std::sync::PoisonError::into_inner);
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

/// The CLI with a place among the background reads.
struct Reading<'a> {
    aws: &'a Aws,
    _pass: Pass<'a>,
}

impl std::ops::Deref for Reading<'_> {
    type Target = Aws;

    fn deref(&self) -> &Aws {
        self.aws
    }
}

/// A log being followed: what ends it.
struct Stream {
    stopper: Stopper,
}

pub struct Plugin {
    peer: Peer,
    pub words: &'static Words,
    hello: Hello,
    folder: Option<PathBuf>,
    aws: std::result::Result<Aws, String>,
    regions: Regions,
    refresh: Duration,
    /// The CLI's profiles, as last listed (and why they could not be).
    profiles: Mutex<std::result::Result<Vec<Profile>, String>>,
    /// The profiles the resource views show (kept in the folder, shared with the other runs).
    shown: Kept<Vec<String>>,
    signed: Mutex<BTreeMap<String, Signed>>,
    known: Mutex<BTreeMap<(String, String), Snapshot>>,
    /// A machine's CPU points, by its row's id, and when they were read.
    cpu: Mutex<CpuKept>,
    wake: Mutex<Option<Sender<()>>>,
    /// The function whose logs the view `logs` follows: the one `l` was last on.
    shown_function: Mutex<Option<String>>,
    streams: Mutex<HashMap<String, Stream>>,
    /// The background reads' places (see [`Plugin::reading`]).
    reads: Gate,
    streams_made: AtomicU64,
    /// The profiles' regions and sign-ins are to be asked again (at first, and after `R`).
    profiles_stale: std::sync::atomic::AtomicBool,
    /// Counts the person's `R` and changes of the shown profiles: a read begun before one is of
    /// what was, and does not write over what comes after it.
    asked_again: AtomicU64,
}

impl Plugin {
    fn greeted(hello: &Hello, peer: Peer) -> Self {
        let words = Words::of(hello.chinese());
        let aws = Program::from_setting(hello.settings.get("aws"), "aws", "aws")
            .map(|program| Aws {
                program,
                proxy: hello.proxy.clone(),
            })
            .map_err(|_| words.no_cli.to_owned());
        let folder = hello.data_dir.clone();
        let shown = Kept::new(folder.as_ref().map(|dir| dir.join(SHOWN_FILE)));
        Self {
            peer,
            words,
            hello: hello.clone(),
            folder,
            aws,
            regions: regions_setting(hello.settings.get("regions")),
            refresh: Duration::from_secs(hello.number(
                "refresh_seconds",
                REFRESH_DEFAULT,
                REFRESH_LEAST,
                REFRESH_MOST,
            )),
            profiles: Mutex::new(Ok(Vec::new())),
            shown,
            signed: Mutex::new(BTreeMap::new()),
            known: Mutex::new(BTreeMap::new()),
            cpu: Mutex::new(HashMap::new()),
            reads: Gate::new(READS_AT_ONCE),
            wake: Mutex::new(None),
            shown_function: Mutex::new(None),
            streams: Mutex::new(HashMap::new()),
            streams_made: AtomicU64::new(0),
            profiles_stale: std::sync::atomic::AtomicBool::new(true),
            asked_again: AtomicU64::new(0),
        }
    }

    /// The window's run: it reads in rounds and tells the window. Every other run (agents, the
    /// web page) reads when asked and tells nothing.
    pub fn watches(&self) -> bool {
        !self.hello.reads_when_asked()
    }

    pub fn aws(&self) -> Result<&Aws> {
        self.aws.as_ref().map_err(|why| anyhow::anyhow!("{why}"))
    }

    /// The CLI for a read in the background, once one of [`READS_AT_ONCE`] is free: however many
    /// profiles and regions are shown, so many `aws` processes at most run for the reads. What
    /// the person asks (details, actions, the tool) goes through [`Plugin::aws`], not waiting.
    fn reading(&self) -> Result<Reading<'_>> {
        let aws = self.aws()?;
        Ok(Reading {
            aws,
            _pass: self.reads.enter(),
        })
    }

    // ---- Profiles and reading ----

    /// The profiles as last listed (none when they could not be).
    pub fn profiles(&self) -> Vec<Profile> {
        guard(&self.profiles).clone().unwrap_or_default()
    }

    /// The names of the profiles shown, of those listed: those kept, else (none kept, or none of
    /// them listed any more) `AWS_PROFILE`'s, else `default`, else the first. One is always
    /// shown while any is listed (`w` keeps the last). The file is read again when another run
    /// (the window, the web page) changed it.
    pub fn shown(&self) -> Vec<String> {
        self.shown_of(&self.shown.get())
    }

    /// The names shown when `kept` are those kept.
    fn shown_of(&self, kept: &[String]) -> Vec<String> {
        let listed = self.profiles();
        let mut shown: Vec<String> = listed
            .iter()
            .filter(|profile| kept.contains(&profile.name))
            .map(|profile| profile.name.clone())
            .collect();
        if shown.is_empty() {
            let wanted = std::env::var("AWS_PROFILE").ok();
            let first = listed
                .iter()
                .find(|profile| Some(&profile.name) == wanted.as_ref())
                .or_else(|| listed.iter().find(|profile| profile.name == "default"))
                .or_else(|| listed.first());
            shown.extend(first.map(|profile| profile.name.clone()));
        }
        shown
    }

    fn shown_profiles(&self) -> Vec<Profile> {
        let shown = self.shown();
        self.profiles()
            .into_iter()
            .filter(|profile| shown.contains(&profile.name))
            .collect()
    }

    /// Lists the CLI's profiles again.
    fn list_profiles(&self) {
        let listed = self
            .reading()
            .and_then(|aws| aws.text(None, &["configure", "list-profiles"], CALL_WITHIN));
        let names = match listed {
            Ok(listed) => profiles::names(&listed),
            Err(error) => {
                *guard(&self.profiles) = Err(said(self.words, &error));
                return;
            }
        };
        let known = self.profiles();
        let same =
            known.len() == names.len() && known.iter().all(|profile| names.contains(&profile.name));
        if same && !self.profiles_stale.swap(false, Ordering::SeqCst) {
            return;
        }
        let env_region = profiles::env_region();
        let mut found = Vec::new();
        for chunk in names.chunks(PROFILES_AT_ONCE) {
            std::thread::scope(|scope| {
                let handles: Vec<_> = chunk
                    .iter()
                    .map(|name| {
                        let env_region = env_region.as_deref();
                        scope.spawn(move || self.profile_named(name, env_region))
                    })
                    .collect();
                found.extend(handles.into_iter().filter_map(|handle| handle.join().ok()));
            });
        }
        *guard(&self.profiles) = Ok(profiles::ordered(found));
    }

    /// Profile `name`, its config's keys asked of the CLI side by side (an unset key is none).
    fn profile_named(&self, name: &str, env_region: Option<&str>) -> Profile {
        let values: Vec<(&str, Option<String>)> = std::thread::scope(|scope| {
            let handles: Vec<_> = profiles::KEYS
                .iter()
                .map(|&key| {
                    scope.spawn(move || {
                        let value = self.reading().ok().and_then(|aws| {
                            aws.text(
                                Some(Place {
                                    profile: name,
                                    region: None,
                                }),
                                &["configure", "get", key],
                                CALL_WITHIN,
                            )
                            .ok()
                        });
                        (key, value)
                    })
                })
                .collect();
            handles
                .into_iter()
                .filter_map(|handle| handle.join().ok())
                .collect()
        });
        profiles::profile_of(
            name,
            |key| {
                values
                    .iter()
                    .find(|(one, _)| *one == key)
                    .and_then(|(_, value)| value.clone())
            },
            env_region,
        )
    }

    /// The regions read of `profile`: its own, and the settings' (or every one the account has,
    /// at most [`REGIONS_MOST`]).
    fn regions_of(&self, profile: &Profile) -> Result<Vec<String>> {
        let mut regions: Vec<String> = profile.region.iter().cloned().collect();
        match &self.regions {
            Regions::Named(named) => {
                for name in named {
                    if !regions.contains(name) {
                        regions.push(name.clone());
                    }
                }
            }
            Regions::All => {
                let answer = self.reading()?.json(
                    Place {
                        profile: &profile.name,
                        region: profile.region.as_deref().or(Some("us-east-1")),
                    },
                    &["ec2", "describe-regions", "--query", "Regions[].RegionName"],
                    CALL_WITHIN,
                )?;
                let mut all: Vec<String> = answer
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .map(str::to_owned)
                    .collect();
                all.sort();
                for name in all {
                    if !regions.contains(&name) {
                        regions.push(name);
                    }
                }
                regions.truncate(REGIONS_MOST);
            }
        }
        if regions.is_empty() {
            bail!(Trouble::NoRegion);
        }
        Ok(regions)
    }

    /// Reads one profile: who it is, then each of its regions' lists.
    fn read_profile(&self, profile: &Profile) {
        let asked_again = self.asked_again.load(Ordering::SeqCst);
        let regions = self.regions_of(profile);
        let first_region = regions
            .as_ref()
            .ok()
            .and_then(|regions| regions.first().cloned());
        let identity = self.reading().and_then(|aws| {
            aws.json(
                Place {
                    profile: &profile.name,
                    region: first_region.as_deref(),
                },
                &["sts", "get-caller-identity"],
                CALL_WITHIN,
            )
        });
        let mut signed = Signed {
            at: Some(now_millis()),
            ..Signed::default()
        };
        match (identity, regions) {
            (Err(error), _) | (Ok(_), Err(error)) => {
                signed.trouble = Some(trouble(&error));
            }
            (Ok(answer), Ok(regions)) => {
                signed.identity = Some(Identity {
                    account: answer["Account"].as_str().unwrap_or_default().to_owned(),
                    arn: answer["Arn"].as_str().unwrap_or_default().to_owned(),
                });
                signed.regions = regions;
            }
        }
        let read: Vec<(String, Snapshot)> = if signed.trouble.is_none() {
            let mut read = Vec::new();
            for chunk in signed.regions.chunks(REGIONS_AT_ONCE) {
                std::thread::scope(|scope| {
                    let handles: Vec<_> = chunk
                        .iter()
                        .map(|region| {
                            scope.spawn(move || (region.clone(), self.read_region(profile, region)))
                        })
                        .collect();
                    read.extend(handles.into_iter().filter_map(|handle| handle.join().ok()));
                });
            }
            read
        } else {
            Vec::new()
        };
        let mut known = guard(&self.known);
        if self.asked_again.load(Ordering::SeqCst) != asked_again {
            return;
        }
        known.retain(|(name, region), _| *name != profile.name || signed.regions.contains(region));
        for (region, snapshot) in read {
            known.insert((profile.name.clone(), region), snapshot);
        }
        guard(&self.signed).insert(profile.name.clone(), signed);
    }

    /// Reads a profile and region's machines, alarms and functions, side by side.
    fn read_region(&self, profile: &Profile, region: &str) -> Snapshot {
        let place = Place {
            profile: &profile.name,
            region: Some(region),
        };
        let most = LIST_MOST.to_string();
        let words = self.words;
        let (machines, checks, alarms, functions) = std::thread::scope(|scope| {
            let call = |args: Vec<&'static str>| {
                let most = most.clone();
                scope.spawn(move || {
                    let mut args: Vec<&str> = args;
                    args.extend(["--max-items", most.as_str()]);
                    self.reading()
                        .and_then(|aws| aws.json(place, &args, CALL_WITHIN))
                })
            };
            let machines = call(vec!["ec2", "describe-instances"]);
            let checks = call(vec![
                "ec2",
                "describe-instance-status",
                "--include-all-instances",
            ]);
            let alarms = call(vec!["cloudwatch", "describe-alarms"]);
            let functions = call(vec!["lambda", "list-functions"]);
            let joined = |handle: std::thread::ScopedJoinHandle<'_, Result<Value>>| {
                handle
                    .join()
                    .unwrap_or_else(|_| Err(anyhow::anyhow!("{}", words.stopped_on_error)))
            };
            (
                joined(machines),
                joined(checks),
                joined(alarms),
                joined(functions),
            )
        });
        let mut snapshot = Snapshot {
            at: Some(now_millis()),
            ..Snapshot::default()
        };
        match machines {
            Ok(answer) => {
                let mut found = model::machines(&answer);
                if let Ok(checks) = checks {
                    for (id, checks) in model::checks(&checks) {
                        if let Some(machine) = found.iter_mut().find(|machine| machine.id == id) {
                            machine.checks = Some(checks);
                        }
                    }
                }
                snapshot.machines = part(found, &answer);
            }
            Err(error) => snapshot.machines.error = Some(said(words, &error)),
        }
        match alarms {
            Ok(answer) => snapshot.alarms = part(model::alarms(&answer), &answer),
            Err(error) => snapshot.alarms.error = Some(said(words, &error)),
        }
        match functions {
            Ok(answer) => {
                let mut found = model::functions(&answer);
                if let Err(error) = self.function_metrics(place, &mut found) {
                    eprintln!("aws: functions' metrics: {}", said(words, &error));
                }
                snapshot.functions = part(found, &answer);
            }
            Err(error) => snapshot.functions.error = Some(said(words, &error)),
        }
        snapshot
    }

    /// Each function's invocations and errors of the last day, in as few calls as fit.
    fn function_metrics(&self, place: Place<'_>, functions: &mut [Function]) -> Result<()> {
        let end = now_millis();
        let start = end - 24 * HOUR_MILLIS;
        for (chunk_at, chunk) in functions.chunks_mut(FUNCTIONS_A_CALL).enumerate() {
            let queries: Vec<Value> = chunk
                .iter()
                .enumerate()
                .flat_map(|(at, function)| {
                    let n = chunk_at * FUNCTIONS_A_CALL + at;
                    [("e", "Errors"), ("n", "Invocations")].map(|(prefix, metric)| {
                        json!({"Id": format!("{prefix}{n}"), "MetricStat": {
                            "Metric": {"Namespace": "AWS/Lambda", "MetricName": metric,
                                       "Dimensions": [{"Name": "FunctionName", "Value": function.name}]},
                            "Period": DAY_SECONDS, "Stat": "Sum"}})
                    })
                })
                .collect();
            let queries = serde_json::to_string(&queries)?;
            let answer = self.reading()?.json(
                place,
                &[
                    "cloudwatch",
                    "get-metric-data",
                    "--metric-data-queries",
                    &queries,
                    "--start-time",
                    &cli::iso_of(start),
                    "--end-time",
                    &cli::iso_of(end),
                ],
                CALL_WITHIN,
            )?;
            let sums = model::sums(&answer);
            for (at, function) in chunk.iter_mut().enumerate() {
                let n = chunk_at * FUNCTIONS_A_CALL + at;
                let sum_of = |id: String| {
                    Some(
                        sums.iter()
                            .find(|(one, _)| *one == id)
                            .map_or(0.0, |(_, sum)| *sum),
                    )
                };
                function.errors = sum_of(format!("e{n}"));
                function.invocations = sum_of(format!("n{n}"));
            }
        }
        Ok(())
    }

    /// Reads every shown profile, side by side; profiles no longer shown are let go.
    pub fn read_all(&self) {
        self.list_profiles();
        let shown = self.shown_profiles();
        std::thread::scope(|scope| {
            for profile in &shown {
                scope.spawn(move || self.read_profile(profile));
            }
        });
        // Those shown now, not when the read began: a profile shown meanwhile was read by its
        // own read (`w` wakes one), and its rows stay.
        let names = self.shown();
        guard(&self.known).retain(|(name, _), _| names.contains(name));
        guard(&self.signed).retain(|name, _| names.contains(name));
    }

    /// A run that reads when asked (agents, the web page): reads when nothing was read within
    /// `refresh_seconds`, or a profile shown (by another run, meanwhile) was never read.
    pub fn read_if_old(&self) {
        let fresh = i64::try_from(self.refresh.as_millis()).unwrap_or(i64::MAX);
        let now = now_millis();
        let shown = self.shown();
        let old = {
            let signed = guard(&self.signed);
            signed.is_empty()
                || signed
                    .values()
                    .any(|one| one.at.is_none_or(|at| now - at >= fresh))
                || shown.iter().any(|name| !signed.contains_key(name))
        };
        if old {
            self.read_all();
        }
    }

    fn wake(&self) {
        if let Some(wake) = guard(&self.wake).as_ref() {
            let _ = wake.send(());
        }
    }

    fn watch(&self, woken: &Receiver<()>) {
        if let Err(why) = &self.aws {
            self.peer.status(why, "wrong");
            for view in [PROFILES, MACHINES, ALARMS, FUNCTIONS] {
                self.peer.changed(view, None);
            }
            return;
        }
        self.peer.status(self.words.reading, "waiting");
        loop {
            self.read_all();
            let (text, tone) = self.status_line();
            self.peer.status(&text, tone);
            self.badge();
            for view in [PROFILES, MACHINES, ALARMS, FUNCTIONS] {
                self.peer.changed(view, None);
            }
            match woken.recv_timeout(self.refresh) {
                Ok(()) | Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return,
            }
            while woken.try_recv().is_ok() {}
        }
    }

    /// The number by the alarms' tab: the alarms ringing in the profiles shown.
    fn badge(&self) {
        let ringing = guard(&self.known)
            .values()
            .map(|one| one.alarms.items.iter().filter(|a| a.ringing()).count())
            .sum::<usize>();
        self.peer.notify(
            "badge",
            &json!({"view": ALARMS, "count": u32::try_from(ringing).unwrap_or(u32::MAX)}),
        );
    }

    /// The status line: what is shown, what rings, what could not be read.
    fn status_line(&self) -> (String, &'static str) {
        let words = self.words;
        if let Err(why) = &*guard(&self.profiles) {
            return (why.clone(), "wrong");
        }
        let shown = self.shown();
        if shown.is_empty() {
            return (words.no_profiles.to_owned(), "wrong");
        }
        let troubled = guard(&self.signed)
            .values()
            .filter(|one| one.trouble.is_some())
            .count();
        let known = guard(&self.known);
        let running: usize = known
            .values()
            .map(|one| one.machines.items.iter().filter(|m| m.running()).count())
            .sum();
        let ringing: usize = known
            .values()
            .map(|one| one.alarms.items.iter().filter(|a| a.ringing()).count())
            .sum();
        let text = fill(
            words.status,
            &[
                ("profiles", &shown.len().to_string()),
                ("running", &running.to_string()),
                ("ringing", &ringing.to_string()),
            ],
        );
        if troubled > 0 {
            let text = format!(
                "{text} · {}",
                fill(words.status_troubled, &[("n", &troubled.to_string())])
            );
            return (text, "wrong");
        }
        (text, if ringing > 0 { "wrong" } else { "fine" })
    }

    // ---- The manifest ----

    fn manifest_of(&self) -> Value {
        let words = self.words;
        let tree = |id: &str, title: &str, filters: &[&str], columns: Value| {
            json!({"id": id, "kind": "table", "title": title, "filters": filters,
                   "details": true, "detailsShare": DETAILS_SHARE, "columns": columns,
                   "agents": "read",
                   "components": [{"type": "stats"}, {"type": "table", "tree": true},
                                  {"type": "detail"}]})
        };
        let mut machines = tree(
            MACHINES,
            words.machines,
            &words.machine_filters,
            json!([
                {"id": "name", "title": words.name, "kind": "text", "grow": true},
                {"id": "state", "title": words.state, "kind": "tag"},
                {"id": "type", "title": words.kind, "kind": "text"},
                {"id": "private_ip", "title": words.private_ip, "kind": "text"},
                {"id": "public_ip", "title": words.public_ip, "kind": "text"},
                {"id": "zone", "title": words.zone, "kind": "text"},
                {"id": "launched", "title": words.launched, "kind": "time"},
                {"id": "checks", "title": words.checks, "kind": "tag"}
            ]),
        );
        // The CPU of the machine at the cursor, below the details.
        if let Some(components) = machines["components"].as_array_mut() {
            components.push(json!({"type": "chart", "follows": "row"}));
        }
        machines["chart"] = json!({"type": "line", "x": {"kind": "time"},
            "y": {"kind": "share", "title": words.cpu, "min": 0, "max": 1},
            "ranges": ["3h", "1h"]});
        let alarms = tree(
            ALARMS,
            words.alarms,
            &words.alarm_filters,
            json!([
                {"id": "name", "title": words.name, "kind": "text", "grow": true},
                {"id": "state", "title": words.state, "kind": "tag"},
                {"id": "since", "title": words.since, "kind": "time"},
                {"id": "metric", "title": words.metric, "kind": "text"},
                {"id": "resource", "title": words.resource, "kind": "text"},
                {"id": "actions", "title": words.actions, "kind": "text"}
            ]),
        );
        let functions = tree(
            FUNCTIONS,
            words.functions,
            &words.function_filters,
            json!([
                {"id": "name", "title": words.name, "kind": "text", "grow": true},
                {"id": "runtime", "title": words.runtime, "kind": "tag"},
                {"id": "invocations", "title": words.invocations, "kind": "number"},
                {"id": "errors", "title": words.errors, "kind": "number"},
                {"id": "error_rate", "title": words.error_rate, "kind": "share"},
                {"id": "memory", "title": words.memory, "kind": "text"},
                {"id": "timeout", "title": words.timeout, "kind": "text"},
                {"id": "changed", "title": words.changed, "kind": "time"}
            ]),
        );
        let profiles = json!({"id": PROFILES, "kind": "table", "title": words.profiles,
        "filters": words.profile_filters, "details": true,
        "components": [{"type": "table"}, {"type": "detail"}],
        "columns": [
            {"id": "profile", "title": words.profile, "kind": "text", "grow": true},
            {"id": "shown", "title": words.shown, "kind": "tag"},
            {"id": "account", "title": words.account, "kind": "text"},
            {"id": "identity", "title": words.identity, "kind": "text"},
            {"id": "regions", "title": words.regions, "kind": "text"},
            {"id": "sign_in", "title": words.sign_in, "kind": "text"},
            {"id": "state", "title": words.state, "kind": "tag"}
        ]});
        let logs = json!({"id": LOGS, "kind": "log", "title": words.logs, "opened": "from-item",
                          "components": [{"type": "log", "volume": true}]});
        json!({
            "protocol": rpc::PROTOCOL,
            "name": "aws",
            "title": words.title,
            "version": env!("CARGO_PKG_VERSION"),
            "icon": "A",
            "accent": "yellow",
            "views": [machines, alarms, functions, profiles, logs],
            "actions": [
                {"id": "start", "title": words.start, "key": "u", "on": "item", "views": [MACHINES],
                 "many": true, "sends": true, "confirm": words.start_confirm},
                {"id": "stop", "title": words.stop, "key": "x", "on": "item", "views": [MACHINES],
                 "many": true, "sends": true, "confirm": words.stop_confirm},
                {"id": "reboot", "title": words.reboot, "key": "r", "on": "item", "views": [MACHINES],
                 "many": true, "sends": true, "confirm": words.reboot_confirm},
                {"id": "shell", "title": words.shell, "key": "e", "on": "item", "views": [MACHINES]},
                {"id": "logs", "title": words.follow_logs, "key": "l", "on": "item", "views": [FUNCTIONS]},
                {"id": "show", "title": words.show_hide, "key": "w", "on": "item", "views": [PROFILES]},
                {"id": "login", "title": words.sso_login, "key": "l", "on": "item", "views": [PROFILES]},
                {"id": "console", "title": words.console, "key": "T", "on": "item",
                 "views": [MACHINES, ALARMS, FUNCTIONS]},
                {"id": "refresh", "title": words.refresh, "key": "R", "on": "view",
                 "views": [MACHINES, ALARMS, FUNCTIONS, PROFILES]}
            ],
            "tools": tools::offered(),
        })
    }

    // ---- Rows ----

    fn rows(&self, params: &Value) -> Result<Value> {
        if !self.watches() {
            self.read_if_old();
        }
        if let Err(why) = &self.aws {
            bail!("{why}");
        }
        let filter = params.get("filter").and_then(Value::as_str);
        match rpc::text(params, "view")? {
            PROFILES => self.profile_rows(filter),
            MACHINES => Ok(self.machine_rows(filter)),
            ALARMS => Ok(self.alarm_rows(filter)),
            FUNCTIONS => Ok(self.function_rows(filter)),
            other => bail!("no view {other:?}"),
        }
    }

    fn profile_rows(&self, filter: Option<&str>) -> Result<Value> {
        let words = self.words;
        if let Err(why) = &*guard(&self.profiles) {
            bail!("{why}");
        }
        let at = filter_at(&words.profile_filters, filter);
        let shown = self.shown();
        let signed = guard(&self.signed).clone();
        let mut counts: BTreeMap<&str, u64> = words
            .profile_filters
            .iter()
            .map(|name| (*name, 0))
            .collect();
        let mut rows = Vec::new();
        for profile in self.profiles() {
            let is_shown = shown.contains(&profile.name);
            let of = signed.get(&profile.name);
            let signed_out = of.is_some_and(|one| one.trouble == Some(Trouble::SignedOut));
            let holds = [true, is_shown, signed_out];
            for (n, holds) in holds.iter().enumerate() {
                if *holds {
                    *counts.entry(words.profile_filters[n]).or_default() += 1;
                }
            }
            if !holds[at] {
                continue;
            }
            let (state, tone) = self.profile_state(is_shown, of);
            let regions = of.filter(|one| !one.regions.is_empty()).map_or_else(
                || profile.region.clone().unwrap_or_default(),
                |one| one.regions.join(", "),
            );
            let identity = of.and_then(|one| one.identity.as_ref());
            let mut row = json!({"id": profile.name, "cells": {
                "profile": profile.name,
                "shown": if is_shown { json!({"text": words.yes, "color": "green"}) } else { json!("") },
                "account": identity.map(|one| one.account.clone()).unwrap_or_default(),
                "identity": identity.map(|one| one_line(one.who())).unwrap_or_default(),
                "regions": regions,
                "sign_in": self.sign_in_word(profile.sign_in),
                "state": match tone {
                    Some(color) => json!({"text": state, "color": color}),
                    None => json!(state),
                },
            }});
            if !is_shown {
                row["tone"] = json!("faint");
            }
            rows.push(row);
        }
        Ok(json!({"rows": rows, "counts": counts}))
    }

    fn profile_state(&self, shown: bool, of: Option<&Signed>) -> (String, Option<&'static str>) {
        let words = self.words;
        match of {
            _ if !shown => (words.not_shown.to_owned(), None),
            None => (words.not_read.to_owned(), None),
            Some(Signed {
                trouble: Some(trouble),
                ..
            }) => (self.trouble_text(trouble), Some("red")),
            Some(_) => (words.signed_in.to_owned(), Some("green")),
        }
    }

    pub fn trouble_text(&self, trouble: &Trouble) -> String {
        let words = self.words;
        match trouble {
            Trouble::SignedOut => words.signed_out.to_owned(),
            Trouble::NoCredentials => words.no_credentials.to_owned(),
            Trouble::NoRegion => words.no_region.to_owned(),
            Trouble::Refused(said) | Trouble::Failed(said) => said.clone(),
        }
    }

    fn sign_in_word(&self, sign_in: SignIn) -> &'static str {
        let words = self.words;
        match sign_in {
            SignIn::Sso => words.by_sso,
            SignIn::Role => words.by_role,
            SignIn::Process => words.by_process,
            SignIn::Keys => words.by_keys,
        }
    }

    /// The tree above a view's rows: a profile's row when more than one is shown (or it could
    /// not be read), a region's when there are several (or its list failed or was cut). Each
    /// region's rows come from `rows_of`; a region with none is left out unless it says why.
    fn tree<T>(
        &self,
        part_of: impl Fn(&Snapshot) -> &Part<T>,
        mut rows_of: impl FnMut(&str, &str, &Part<T>, &str) -> Vec<Value>,
        filtered: bool,
    ) -> Vec<Value> {
        let words = self.words;
        let shown = self.shown_profiles();
        let signed = guard(&self.signed).clone();
        let known = guard(&self.known).clone();
        let many = shown.len() > 1;
        let mut rows = Vec::new();
        for profile in &shown {
            let of = signed.get(&profile.name);
            let profile_row = id_of(&["p", &profile.name]);
            let trouble = of.and_then(|one| one.trouble.as_ref());
            let has_profile_row = many || trouble.is_some() || of.is_none();
            if has_profile_row {
                let title = match of.and_then(|one| one.identity.as_ref()) {
                    Some(identity) => format!("{} ({})", profile.name, identity.account),
                    None => profile.name.clone(),
                };
                let state = match (trouble, of) {
                    (Some(trouble), _) => {
                        json!({"text": self.trouble_text(trouble), "color": "red"})
                    }
                    (None, None) => json!(words.not_read),
                    (None, Some(_)) => json!(""),
                };
                let mut row = json!({"id": profile_row, "cells": {"name": title, "state": state}});
                if trouble.is_some() {
                    row["tone"] = json!("red");
                }
                rows.push(row);
            }
            let regions = of.map(|one| one.regions.clone()).unwrap_or_default();
            for region in &regions {
                let Some(snapshot) = known.get(&(profile.name.clone(), region.clone())) else {
                    continue;
                };
                let part = part_of(snapshot);
                let region_row = id_of(&["g", &profile.name, region]);
                let below = rows_of(&profile.name, region, part, &region_row);
                let says = part.error.is_some() || part.cut;
                if below.is_empty() && !says && (filtered || regions.len() > 1 || many) {
                    continue;
                }
                let has_region_row = many || regions.len() > 1 || says;
                let parent = if has_region_row {
                    let state = match (&part.error, part.cut) {
                        (Some(why), _) => json!({"text": why, "color": "red"}),
                        (None, true) => json!(fill(words.cut, &[("n", &LIST_MOST.to_string())])),
                        (None, false) => json!(""),
                    };
                    let mut row =
                        json!({"id": region_row, "cells": {"name": region, "state": state}});
                    if has_profile_row {
                        row["parent"] = json!(profile_row);
                    }
                    if part.error.is_some() {
                        row["tone"] = json!("red");
                    }
                    rows.push(row);
                    Some(region_row.clone())
                } else if has_profile_row {
                    Some(profile_row.clone())
                } else {
                    None
                };
                for mut row in below {
                    if let Some(parent) = &parent {
                        row["parent"] = json!(parent);
                    }
                    rows.push(row);
                }
            }
        }
        rows
    }

    fn machine_rows(&self, filter: Option<&str>) -> Value {
        let words = self.words;
        let filter = MachineFilter::ALL[filter_at(&words.machine_filters, filter)];
        let mut counts: BTreeMap<&str, u64> = words
            .machine_filters
            .iter()
            .map(|name| (*name, 0))
            .collect();
        let known = guard(&self.known).clone();
        let rows = self.tree(
            |snapshot| &snapshot.machines,
            |profile, region, part, _| {
                let alarms = known
                    .get(&(profile.to_owned(), region.to_owned()))
                    .map(|snapshot| snapshot.alarms.items.clone())
                    .unwrap_or_default();
                let mut rows = Vec::new();
                for machine in &part.items {
                    let troubled = machine_troubled(machine, &alarms);
                    for (at, one) in MachineFilter::ALL.iter().enumerate() {
                        if one.holds(machine, troubled) {
                            *counts.entry(words.machine_filters[at]).or_default() += 1;
                        }
                    }
                    if filter.holds(machine, troubled) {
                        rows.push(self.machine_row(profile, region, machine, troubled));
                    }
                }
                rows
            },
            filter != MachineFilter::All,
        );
        json!({"rows": rows, "counts": counts})
    }

    fn machine_row(&self, profile: &str, region: &str, machine: &Machine, troubled: bool) -> Value {
        let mut cells = json!({
            "name": one_line(machine.title()),
            "state": self.machine_state(machine),
            "type": machine.kind,
            "private_ip": machine.private_ip,
            "public_ip": machine.public_ip,
            "zone": machine.zone,
        });
        if let Some(at) = machine.launched {
            cells["launched"] = json!(at);
        }
        if let Some(checks) = &machine.checks
            && machine.running()
        {
            cells["checks"] = if checks.failed() {
                json!({"text": self.words.failed, "color": "red"})
            } else if checks.system == "ok" && checks.instance == "ok" {
                json!({"text": self.words.passed, "color": "green"})
            } else {
                json!(checks_word(checks))
            };
        }
        let mut row = json!({"id": id_of(&["m", profile, region, &machine.id]), "cells": cells});
        if troubled {
            row["tone"] = json!("red");
        } else if !machine.running() {
            row["tone"] = json!("faint");
        }
        row
    }

    fn machine_state(&self, machine: &Machine) -> Value {
        let color = match machine.state.as_str() {
            "running" => Some("green"),
            "pending" | "stopping" | "shutting-down" => Some("yellow"),
            _ => None,
        };
        let word = self.words.machine_state(&machine.state);
        match color {
            Some(color) => json!({"text": word, "color": color}),
            None => json!(word),
        }
    }

    fn alarm_rows(&self, filter: Option<&str>) -> Value {
        let words = self.words;
        let filter = AlarmFilter::ALL[filter_at(&words.alarm_filters, filter)];
        let mut counts: BTreeMap<&str, u64> =
            words.alarm_filters.iter().map(|name| (*name, 0)).collect();
        let rows = self.tree(
            |snapshot| &snapshot.alarms,
            |profile, region, part, _| {
                let mut rows = Vec::new();
                for alarm in &part.items {
                    for (at, one) in AlarmFilter::ALL.iter().enumerate() {
                        if one.holds(alarm) {
                            *counts.entry(words.alarm_filters[at]).or_default() += 1;
                        }
                    }
                    if filter.holds(alarm) {
                        rows.push(self.alarm_row(profile, region, alarm));
                    }
                }
                rows
            },
            filter != AlarmFilter::All,
        );
        json!({"rows": rows, "counts": counts})
    }

    fn alarm_row(&self, profile: &str, region: &str, alarm: &Alarm) -> Value {
        let words = self.words;
        let state = self.alarm_state(alarm);
        let mut cells = json!({
            "name": one_line(&alarm.name),
            "state": state,
            "metric": one_line(&alarm.watches()),
            "resource": one_line(&alarm.resource()),
            "actions": if alarm.actions_enabled && !alarm.actions.is_empty() { words.yes } else { words.no },
        });
        if let Some(at) = alarm.since {
            cells["since"] = json!(at);
        }
        let mut row = json!({"id": id_of(&["a", profile, region, &alarm.name]), "cells": cells});
        if alarm.ringing() {
            row["tone"] = json!("red");
        }
        row
    }

    fn alarm_state(&self, alarm: &Alarm) -> Value {
        let words = self.words;
        match alarm.state.as_str() {
            "ALARM" => json!({"text": words.ringing, "color": "red"}),
            "INSUFFICIENT_DATA" => json!({"text": words.no_data, "color": "yellow"}),
            "OK" => json!({"text": words.ok, "color": "green"}),
            other => json!(other),
        }
    }

    fn function_rows(&self, filter: Option<&str>) -> Value {
        let words = self.words;
        let filter = FunctionFilter::ALL[filter_at(&words.function_filters, filter)];
        let today = today();
        let mut counts: BTreeMap<&str, u64> = words
            .function_filters
            .iter()
            .map(|name| (*name, 0))
            .collect();
        let rows = self.tree(
            |snapshot| &snapshot.functions,
            |profile, region, part, _| {
                let mut rows = Vec::new();
                for function in &part.items {
                    for (at, one) in FunctionFilter::ALL.iter().enumerate() {
                        if one.holds(function, &today) {
                            *counts.entry(words.function_filters[at]).or_default() += 1;
                        }
                    }
                    if filter.holds(function, &today) {
                        rows.push(self.function_row(profile, region, function, &today));
                    }
                }
                rows
            },
            filter != FunctionFilter::All,
        );
        json!({"rows": rows, "counts": counts})
    }

    fn function_row(&self, profile: &str, region: &str, function: &Function, today: &str) -> Value {
        let words = self.words;
        let runtime = if function.runtime.is_empty() {
            json!(function.package)
        } else if model::deprecated(&function.runtime, today).is_some() {
            json!({"text": function.runtime, "color": "yellow"})
        } else {
            json!(function.runtime)
        };
        let mut cells = json!({
            "name": one_line(&function.name),
            "runtime": runtime,
        });
        if let Some(invocations) = function.invocations {
            cells["invocations"] = json!(invocations);
        }
        if let Some(errors) = function.errors {
            cells["errors"] = json!(errors);
        }
        if let Some(rate) = function.error_rate() {
            cells["error_rate"] = json!(rate);
        }
        if let Some(memory) = function.memory {
            cells["memory"] = json!(format!("{memory} MB"));
        }
        if let Some(timeout) = function.timeout {
            cells["timeout"] = json!(format!("{timeout} s"));
        }
        if let Some(at) = function.changed {
            cells["changed"] = json!(at);
        }
        let mut row = json!({"id": id_of(&["f", profile, region, &function.name]), "cells": cells});
        if function.failing() {
            row["tone"] = json!("red");
        }
        let _ = words;
        row
    }

    // ---- Numbers ----

    fn stats(&self, params: &Value) -> Result<Value> {
        let words = self.words;
        let known = guard(&self.known).clone();
        let toned = |label: &str, value: usize, tone: &str| {
            let mut stat = json!({"label": label, "value": value, "kind": "number"});
            if value > 0 {
                stat["tone"] = json!(tone);
            }
            stat
        };
        match rpc::text(params, "view")? {
            MACHINES => {
                let (mut running, mut stopped, mut troubled) = (0, 0, 0);
                for snapshot in known.values() {
                    for machine in &snapshot.machines.items {
                        running += usize::from(machine.running());
                        stopped += usize::from(machine.stopped());
                        troubled += usize::from(machine_troubled(machine, &snapshot.alarms.items));
                    }
                }
                Ok(json!({"stats": [
                    toned(words.machine_filters[1], troubled, "red"),
                    {"label": words.machine_filters[2], "value": running, "kind": "number"},
                    {"label": words.machine_filters[3], "value": stopped, "kind": "number"}
                ]}))
            }
            ALARMS => {
                let alarms: Vec<&Alarm> =
                    known.values().flat_map(|one| &one.alarms.items).collect();
                let of =
                    |filter: AlarmFilter| alarms.iter().filter(|one| filter.holds(one)).count();
                Ok(json!({"stats": [
                    toned(words.alarm_filters[1], of(AlarmFilter::Ringing), "red"),
                    toned(words.alarm_filters[2], of(AlarmFilter::NoData), "yellow"),
                    {"label": words.alarm_filters[3], "value": of(AlarmFilter::Fine), "kind": "number"}
                ]}))
            }
            FUNCTIONS => {
                let functions: Vec<&Function> = known
                    .values()
                    .flat_map(|one| &one.functions.items)
                    .collect();
                let invocations: f64 = functions.iter().filter_map(|one| one.invocations).sum();
                let errors: f64 = functions.iter().filter_map(|one| one.errors).sum();
                let mut errors_stat =
                    json!({"label": words.errors_day, "value": errors, "kind": "number"});
                if errors > 0.0 {
                    errors_stat["tone"] = json!("red");
                }
                Ok(json!({"stats": [
                    {"label": words.functions, "value": functions.len(), "kind": "number"},
                    toned(words.function_filters[1], functions.iter().filter(|one| one.failing()).count(), "red"),
                    {"label": words.invocations_day, "value": invocations, "kind": "number"},
                    errors_stat
                ]}))
            }
            other => bail!("no numbers for {other:?}"),
        }
    }

    // ---- Details ----

    /// The snapshot and profile a row's id names.
    fn snapshot_of(&self, profile: &str, region: &str) -> Result<Snapshot> {
        guard(&self.known)
            .get(&(profile.to_owned(), region.to_owned()))
            .cloned()
            .with_context(|| self.words.gone)
    }

    fn row(&self, params: &Value) -> Result<Value> {
        let words = self.words;
        let id = rpc::text(params, "id")?;
        if rpc::text(params, "view").ok() == Some(PROFILES) {
            return self.profile_details(id);
        }
        let parts: Vec<&str> = id.split(SEP).collect();
        match parts.as_slice() {
            ["p", profile] => self.profile_details(profile),
            ["g", profile, region] => {
                let snapshot = self.snapshot_of(profile, region)?;
                let mut fields = vec![
                    field(words.profile, profile),
                    field(words.machines, &snapshot.machines.items.len().to_string()),
                    field(words.alarms, &snapshot.alarms.items.len().to_string()),
                    field(words.functions, &snapshot.functions.items.len().to_string()),
                ];
                if let Some(at) = snapshot.at {
                    fields.push(field(words.read_at, &when_text(at)));
                }
                let mut text = String::new();
                for (label, part_error) in [
                    (words.machines, &snapshot.machines.error),
                    (words.alarms, &snapshot.alarms.error),
                    (words.functions, &snapshot.functions.error),
                ] {
                    if let Some(why) = part_error {
                        let _ = writeln!(text, "{label}: {why}");
                    }
                }
                Ok(json!({"title": region, "fields": fields, "text": text}))
            }
            ["m", profile, region, machine] => self.machine_details(profile, region, machine),
            ["a", profile, region, alarm] => self.alarm_details(profile, region, alarm),
            ["f", profile, region, function] => self.function_details(profile, region, function),
            _ => bail!("{}", words.gone),
        }
    }

    fn profile_details(&self, name: &str) -> Result<Value> {
        let words = self.words;
        let profile = self
            .profiles()
            .into_iter()
            .find(|one| one.name == name)
            .with_context(|| words.gone)?;
        let shown = self.shown().contains(&profile.name);
        let signed = guard(&self.signed).get(name).cloned();
        let (state, _) = self.profile_state(shown, signed.as_ref());
        let mut fields = vec![
            field(words.profile, &profile.name),
            field(words.sign_in, self.sign_in_word(profile.sign_in)),
            field(
                words.region,
                profile.region.as_deref().unwrap_or(words.none),
            ),
            field(words.state, &state),
        ];
        if let Some(signed) = &signed {
            if let Some(identity) = &signed.identity {
                fields.push(field(words.account, &identity.account));
                fields.push(field(words.identity, &one_line(&identity.arn)));
            }
            if !signed.regions.is_empty() {
                fields.push(field(words.regions, &signed.regions.join(", ")));
            }
            if let Some(at) = signed.at {
                fields.push(field(words.read_at, &when_text(at)));
            }
        }
        let text = match (&signed, profile.sign_in) {
            (
                Some(Signed {
                    trouble: Some(Trouble::SignedOut),
                    ..
                }),
                _,
            ) => words.sso_hint.to_owned(),
            (_, _) if !shown => words.show_hint.to_owned(),
            _ => String::new(),
        };
        Ok(json!({"title": profile.name, "fields": fields, "text": text}))
    }

    fn machine_details(&self, profile: &str, region: &str, id: &str) -> Result<Value> {
        let words = self.words;
        let snapshot = self.snapshot_of(profile, region)?;
        let machine = snapshot
            .machines
            .items
            .iter()
            .find(|one| one.id == id)
            .with_context(|| words.gone)?;
        let mut state = words.machine_state(&machine.state).to_owned();
        if let (true, Some(at)) = (machine.running(), machine.launched) {
            state = format!("{state}, {} {}", words.since_word, when_text(at));
        }
        let mut fields = vec![
            field(words.id, &machine.id),
            field(words.kind, &machine.kind),
            field(words.state, &state),
        ];
        for (label, value) in [
            (words.reason, &machine.reason),
            (words.zone, &machine.zone),
            (words.private_ip, &machine.private_ip),
            (words.public_ip, &machine.public_ip),
            (words.vpc, &machine.vpc),
            (words.subnet, &machine.subnet),
            (words.image, &machine.image),
            (words.platform, &machine.platform),
            (words.key_pair, &machine.key),
            (words.role, &machine.role),
        ] {
            if !value.is_empty() {
                fields.push(field(label, &one_line(value)));
            }
        }
        if !machine.groups.is_empty() {
            fields.push(field(words.groups, &one_line(&machine.groups.join(", "))));
        }
        if let Some(checks) = &machine.checks {
            fields.push(field(
                words.checks,
                &format!(
                    "{} {} · {} {}",
                    words.system_check, checks.system, words.instance_check, checks.instance
                ),
            ));
        }
        fields.push(field(words.profile, profile));
        fields.push(field(words.region, region));
        let mut text = String::new();
        if !machine.tags.is_empty() {
            let _ = writeln!(text, "{}", words.tags);
            for (key, value) in &machine.tags {
                let _ = writeln!(text, "  {}={}", one_line(key), one_line(value));
            }
        }
        let its_alarms: Vec<&Alarm> = snapshot
            .alarms
            .items
            .iter()
            .filter(|alarm| alarm.of_machine(&machine.id))
            .collect();
        if !its_alarms.is_empty() {
            let _ = writeln!(text, "\n{}", words.alarms);
            for alarm in its_alarms {
                let _ = writeln!(
                    text,
                    "  {}  {}",
                    one_line(&alarm.name),
                    self.alarm_state(alarm)
                        .get("text")
                        .and_then(Value::as_str)
                        .unwrap_or(&alarm.state)
                );
            }
        }
        Ok(json!({"title": machine.title(), "fields": fields, "text": text}))
    }

    fn alarm_details(&self, profile: &str, region: &str, name: &str) -> Result<Value> {
        let words = self.words;
        let snapshot = self.snapshot_of(profile, region)?;
        let alarm = snapshot
            .alarms
            .items
            .iter()
            .find(|one| one.name == name)
            .with_context(|| words.gone)?;
        let state = self
            .alarm_state(alarm)
            .get("text")
            .and_then(Value::as_str)
            .map_or_else(|| alarm.state.clone(), str::to_owned);
        let mut fields = vec![field(words.state, &state)];
        if let Some(at) = alarm.since {
            fields.push(field(words.since, &when_text(at)));
        }
        if alarm.rule.is_empty() {
            fields.push(field(words.metric, &alarm.watches()));
            let condition = format!(
                "{} {} {}",
                alarm.statistic,
                comparison_sign(&alarm.comparison),
                alarm.threshold.map(number_text).unwrap_or_default()
            );
            fields.push(field(words.condition, condition.trim()));
            if let (Some(period), Some(evaluations)) = (alarm.period, alarm.evaluations) {
                fields.push(field(
                    words.evaluation,
                    &fill(
                        words.evaluation_text,
                        &[
                            ("n", &evaluations.to_string()),
                            ("period", &period.to_string()),
                        ],
                    ),
                ));
            }
            if !alarm.dimensions.is_empty() {
                fields.push(field(words.resource, &one_line(&alarm.resource())));
            }
        } else {
            fields.push(field(words.rule, &one_line(&alarm.rule)));
        }
        fields.push(field(
            words.actions,
            if alarm.actions_enabled {
                words.yes
            } else {
                words.no
            },
        ));
        fields.push(field(words.profile, profile));
        fields.push(field(words.region, region));
        let mut text = format!("{}\n{}\n", words.reason, alarm.reason);
        if !alarm.description.is_empty() {
            let _ = write!(text, "\n{}\n{}\n", words.description, alarm.description);
        }
        if !alarm.actions.is_empty() {
            let _ = writeln!(text, "\n{}", words.notifies);
            for action in &alarm.actions {
                let _ = writeln!(text, "  {}", one_line(action));
            }
        }
        let _ = writeln!(text, "\n{}", words.history);
        text.push_str(&self.alarm_history(profile, region, name));
        Ok(json!({"title": alarm.name, "fields": fields, "text": text}))
    }

    /// An alarm's last state changes, a line each (or why they were not read).
    fn alarm_history(&self, profile: &str, region: &str, name: &str) -> String {
        let words = self.words;
        let mut text = String::new();
        let history = self.aws().and_then(|aws| {
            aws.json(
                Place {
                    profile,
                    region: Some(region),
                },
                &[
                    "cloudwatch",
                    "describe-alarm-history",
                    "--alarm-name",
                    name,
                    "--history-item-type",
                    "StateUpdate",
                    "--max-items",
                    HISTORY_MOST,
                ],
                DETAILS_WITHIN,
            )
        });
        match history {
            Ok(answer) => {
                let changes = model::history(&answer);
                if changes.is_empty() {
                    let _ = writeln!(text, "  {}", words.none);
                }
                for change in changes {
                    let _ = writeln!(
                        text,
                        "  {}  {}",
                        change.at.map(when_text).unwrap_or_default(),
                        one_line(&change.summary)
                    );
                }
            }
            Err(error) => {
                let _ = writeln!(
                    text,
                    "  {}",
                    fill(words.unread, &[("why", &said(words, &error))])
                );
            }
        }
        text
    }

    fn function_details(&self, profile: &str, region: &str, name: &str) -> Result<Value> {
        let words = self.words;
        let snapshot = self.snapshot_of(profile, region)?;
        let function = snapshot
            .functions
            .items
            .iter()
            .find(|one| one.name == name)
            .with_context(|| words.gone)?;
        let mut fields = Vec::new();
        let runtime = match model::deprecated(&function.runtime, &today()) {
            Some(model::Deprecated::On(date)) => fill(
                words.deprecated_on,
                &[("runtime", &function.runtime), ("date", date)],
            ),
            Some(model::Deprecated::LongAgo) => {
                fill(words.deprecated, &[("runtime", &function.runtime)])
            }
            None => function.runtime.clone(),
        };
        for (label, value) in [
            (words.runtime, runtime),
            (words.handler, function.handler.clone()),
            (words.role, function.role.clone()),
            (
                words.memory,
                function
                    .memory
                    .map(|n| format!("{n} MB"))
                    .unwrap_or_default(),
            ),
            (
                words.timeout,
                function
                    .timeout
                    .map(|n| format!("{n} s"))
                    .unwrap_or_default(),
            ),
            (
                words.code_size,
                function.code_size.map(size_text).unwrap_or_default(),
            ),
            (words.package, function.package.clone()),
            (words.architectures, function.architectures.join(", ")),
            (
                words.changed,
                function.changed.map(when_text).unwrap_or_default(),
            ),
            (words.description, function.description.clone()),
        ] {
            if !value.is_empty() {
                fields.push(field(label, &one_line(&value)));
            }
        }
        if let (Some(invocations), Some(errors)) = (function.invocations, function.errors) {
            fields.push(field(
                words.last_day,
                &fill(
                    words.last_day_text,
                    &[
                        ("invocations", &number_text(invocations)),
                        ("errors", &number_text(errors)),
                    ],
                ),
            ));
        }
        fields.push(field(words.profile, profile));
        fields.push(field(words.region, region));
        let mut text = String::new();
        // Only the names: the values are often keys and passwords, and the details show in
        // screenshots and are read by agents.
        let names = if function.env_names.is_empty() {
            words.none.to_owned()
        } else {
            function.env_names.join(", ")
        };
        let _ = writeln!(text, "{}\n  {}", words.env_names, one_line(&names));
        if !function.layers.is_empty() {
            let _ = writeln!(text, "\n{}", words.layers);
            for layer in &function.layers {
                let _ = writeln!(text, "  {}", one_line(layer));
            }
        }
        let _ = writeln!(text, "\n{}", words.last_hour_logs);
        match self.log_events(profile, region, name, 60, DETAILS_WITHIN) {
            Ok(events) if events.is_empty() => {
                let _ = writeln!(text, "  {}", words.none);
            }
            Ok(events) => text.push_str(&events.join("\n")),
            Err(error) => {
                let _ = writeln!(
                    text,
                    "  {}",
                    fill(words.unread, &[("why", &said(words, &error))])
                );
            }
        }
        Ok(json!({"title": function.name, "fields": fields, "text": text}))
    }

    /// The profiles and regions read that have a function named `function`, of `profile` and
    /// `region` when named.
    pub fn places_of_function(
        &self,
        function: &str,
        profile: Option<&str>,
        region: Option<&str>,
    ) -> Vec<(String, String)> {
        guard(&self.known)
            .iter()
            .filter(|((one, at), snapshot)| {
                profile.is_none_or(|profile| profile == one)
                    && region.is_none_or(|region| region == at)
                    && snapshot
                        .functions
                        .items
                        .iter()
                        .any(|item| item.name == function)
            })
            .map(|(place, _)| place.clone())
            .collect()
    }

    /// A function's log events of the last `minutes`, the newest [`LOG_EVENTS_MOST`] (oldest
    /// first), each `time  message` on a line of its own.
    pub fn log_events(
        &self,
        profile: &str,
        region: &str,
        function: &str,
        minutes: i64,
        within: Duration,
    ) -> Result<Vec<String>> {
        let group = format!("/aws/lambda/{function}");
        let start = (now_millis() - minutes * 60 * 1000).to_string();
        let answer = self.aws()?.json(
            Place {
                profile,
                region: Some(region),
            },
            &[
                "logs",
                "filter-log-events",
                "--log-group-name",
                &group,
                "--start-time",
                &start,
                "--max-items",
                LOG_EVENTS_READ,
            ],
            within,
        );
        let answer = match answer {
            Err(error)
                if error
                    .downcast_ref::<Trouble>()
                    .is_some_and(|trouble| matches!(trouble, Trouble::Refused(said) if said.starts_with("ResourceNotFoundException"))) =>
            {
                // No log group: the function has not run (or logs elsewhere).
                return Ok(Vec::new());
            }
            other => other?,
        };
        let events: Vec<String> = answer["events"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|event| {
                let at = event["timestamp"]
                    .as_i64()
                    .map(when_text)
                    .unwrap_or_default();
                let message = event["message"].as_str().unwrap_or_default();
                format!("{at}  {}", one_line(message.trim_end()))
            })
            .collect();
        let skip = events.len().saturating_sub(LOG_EVENTS_MOST);
        Ok(events.into_iter().skip(skip).collect())
    }

    // ---- The CPU chart below the machines ----

    fn series(&self, params: &Value) -> Result<Value> {
        let view = rpc::text(params, "view")?;
        if view != MACHINES {
            bail!("no chart {view:?}");
        }
        let item = params
            .get("item")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let parts: Vec<&str> = item.split(SEP).collect();
        let ["m", profile, region, id] = parts.as_slice() else {
            return Ok(json!({"series": []}));
        };
        let from = params.get("from").and_then(Value::as_i64);
        let to = params.get("to").and_then(Value::as_i64);
        let cached = guard(&self.cpu)
            .get(item)
            .filter(|(at, _)| at.elapsed() < CPU_KEPT)
            .map(|(_, points)| points.clone());
        let points = if let Some(points) = cached {
            points
        } else {
            let points = self.cpu_points(profile, region, id)?;
            let mut cpu = guard(&self.cpu);
            cpu.retain(|_, (at, _)| at.elapsed() < CPU_KEPT);
            cpu.insert(item.to_owned(), (Instant::now(), points.clone()));
            points
        };
        #[allow(clippy::cast_precision_loss)]
        let within = |point: &&[f64; 2]| {
            from.is_none_or(|from| point[0] >= from as f64)
                && to.is_none_or(|to| point[0] <= to as f64)
        };
        let points: Vec<[f64; 2]> = points.iter().filter(within).copied().collect();
        Ok(json!({"series": [{"id": id, "title": self.words.cpu, "points": points}]}))
    }

    /// A machine's CPU of the last [`CPU_HOURS`], as shares (0 to 1).
    fn cpu_points(&self, profile: &str, region: &str, id: &str) -> Result<Vec<[f64; 2]>> {
        let end = now_millis();
        let start = end - CPU_HOURS * HOUR_MILLIS;
        let queries = json!([{"Id": "c", "MetricStat": {
            "Metric": {"Namespace": "AWS/EC2", "MetricName": "CPUUtilization",
                       "Dimensions": [{"Name": "InstanceId", "Value": id}]},
            "Period": CPU_PERIOD, "Stat": "Average"}}])
        .to_string();
        let answer = self.aws()?.json(
            Place {
                profile,
                region: Some(region),
            },
            &[
                "cloudwatch",
                "get-metric-data",
                "--metric-data-queries",
                &queries,
                "--start-time",
                &cli::iso_of(start),
                "--end-time",
                &cli::iso_of(end),
            ],
            DETAILS_WITHIN,
        )?;
        Ok(model::points(&answer, "c")
            .into_iter()
            .map(|[time, percent]| [time, (percent / 100.0).clamp(0.0, 1.0)])
            .collect())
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
                self.read_again();
                self.read_soon();
                Ok(json!({"note": words.reading_again}))
            }
            verb @ ("start" | "stop" | "reboot") => self.change_machines(verb, params),
            "shell" => self.shell(item),
            "logs" => {
                let parts: Vec<&str> = item.split(SEP).collect();
                if !matches!(parts.as_slice(), ["f", _, _, _]) {
                    bail!("{}", words.on_a_function);
                }
                *guard(&self.shown_function) = Some(item.to_owned());
                Ok(json!({"open": {"view": LOGS, "item": item}}))
            }
            "show" => self.show_or_hide(item),
            "login" => {
                let profile = self
                    .profiles()
                    .into_iter()
                    .find(|one| one.name == item)
                    .with_context(|| words.gone)?;
                if profile.sign_in != SignIn::Sso {
                    bail!("{}", fill(words.not_sso, &[("profile", &profile.name)]));
                }
                let command = self.aws()?.command(
                    Place {
                        profile: &profile.name,
                        region: None,
                    },
                    &["sso", "login"],
                );
                self.wake();
                Ok(
                    json!({"tab": {"title": fill(words.sso_tab, &[("profile", &profile.name)]),
                                  "command": command}}),
                )
            }
            "console" => {
                let url = console_url(item).with_context(|| words.no_page)?;
                self.peer.open(&url, OPEN_WITHIN)?;
                Ok(json!({"note": fill(words.opened, &[("url", &url)])}))
            }
            other => bail!("no action {other:?}"),
        }
    }

    /// Starts, stops or reboots the machines marked (or the one at the cursor): one call each
    /// profile and region.
    fn change_machines(&self, verb: &str, params: &Value) -> Result<Value> {
        let words = self.words;
        let mut items: Vec<String> = params
            .get("items")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect();
        if items.is_empty() {
            items.push(rpc::text(params, "item")?.to_owned());
        }
        let mut by_place: BTreeMap<(String, String), Vec<(String, String)>> = BTreeMap::new();
        for item in &items {
            let parts: Vec<&str> = item.split(SEP).collect();
            let ["m", profile, region, id] = parts.as_slice() else {
                continue;
            };
            let title = self
                .snapshot_of(profile, region)
                .ok()
                .and_then(|snapshot| {
                    snapshot
                        .machines
                        .items
                        .iter()
                        .find(|one| one.id == *id)
                        .map(|one| one.title().to_owned())
                })
                .unwrap_or_else(|| (*id).to_owned());
            by_place
                .entry(((*profile).to_owned(), (*region).to_owned()))
                .or_default()
                .push(((*id).to_owned(), title));
        }
        if by_place.is_empty() {
            bail!("{}", words.on_a_machine);
        }
        let command = match verb {
            "start" => "start-instances",
            "stop" => "stop-instances",
            _ => "reboot-instances",
        };
        let mut done = Vec::new();
        let mut failed = Vec::new();
        for ((profile, region), machines) in &by_place {
            let mut args = vec!["ec2", command, "--instance-ids"];
            args.extend(machines.iter().map(|(id, _)| id.as_str()));
            let names = machines
                .iter()
                .map(|(id, title)| {
                    if title == id {
                        id.clone()
                    } else {
                        format!("{title} ({id})")
                    }
                })
                .collect::<Vec<_>>()
                .join(", ");
            let ran = self.aws().and_then(|aws| {
                aws.json(
                    Place {
                        profile,
                        region: Some(region),
                    },
                    &args,
                    CALL_WITHIN,
                )
            });
            let place = format!("{profile}, {region}");
            match ran {
                Ok(_) => done.push(format!("{names} ({place})")),
                Err(error) => failed.push(format!("{names} ({place}): {}", said(words, &error))),
            }
        }
        self.wake();
        let verb_word = match verb {
            "start" => words.starting,
            "stop" => words.stopping,
            _ => words.rebooting,
        };
        if done.is_empty() {
            bail!("{}", failed.join("; "));
        }
        let mut note = format!("{verb_word}: {}", done.join("; "));
        if !failed.is_empty() {
            let _ = write!(note, " · {}: {}", words.not_done, failed.join("; "));
        }
        Ok(json!({"note": note}))
    }

    /// A shell on a machine through Systems Manager, in a tab of its own.
    fn shell(&self, item: &str) -> Result<Value> {
        let words = self.words;
        let parts: Vec<&str> = item.split(SEP).collect();
        let ["m", profile, region, id] = parts.as_slice() else {
            bail!("{}", words.on_a_machine);
        };
        let snapshot = self.snapshot_of(profile, region)?;
        let machine = snapshot
            .machines
            .items
            .iter()
            .find(|one| one.id == *id)
            .with_context(|| words.gone)?;
        if !machine.running() {
            bail!(
                "{}",
                fill(words.not_running, &[("machine", machine.title())])
            );
        }
        if Program::from_setting(None, "session-manager-plugin", "session-manager-plugin").is_err()
        {
            bail!("{}", words.no_ssm_plugin);
        }
        let place = Place {
            profile,
            region: Some(region),
        };
        let managed = self.aws()?.json(
            place,
            &[
                "ssm",
                "describe-instance-information",
                "--filters",
                &format!("Key=InstanceIds,Values={id}"),
            ],
            ASKED_WITHIN,
        )?;
        let listed = managed["InstanceInformationList"]
            .as_array()
            .is_some_and(|list| !list.is_empty());
        if !listed {
            bail!(
                "{}",
                fill(words.not_managed, &[("machine", machine.title())])
            );
        }
        let command = self
            .aws()?
            .command(place, &["ssm", "start-session", "--target", id]);
        Ok(json!({"tab": {"title": machine.title(), "command": command}}))
    }

    fn show_or_hide(&self, name: &str) -> Result<Value> {
        let words = self.words;
        if !self.profiles().iter().any(|one| one.name == name) {
            bail!("{}", words.gone);
        }
        self.folder.as_ref().with_context(|| words.no_folder)?;
        // On the newest file: what another run (the window, the web page) showed meanwhile stays.
        let note = self.shown.change(|kept| -> Result<String> {
            let mut shown = self.shown_of(kept);
            let note = if let Some(at) = shown.iter().position(|one| one == name) {
                if shown.len() == 1 {
                    bail!("{}", fill(words.last_shown, &[("profile", name)]));
                }
                shown.remove(at);
                fill(words.hidden_note, &[("profile", name)])
            } else {
                shown.push(name.to_owned());
                fill(words.shown_note, &[("profile", name)])
            };
            *kept = shown;
            Ok(note)
        })??;
        self.read_again();
        if self.watches() {
            for view in [PROFILES, MACHINES, ALARMS, FUNCTIONS] {
                self.peer.changed(view, None);
            }
        }
        self.read_soon();
        Ok(json!({"note": note}))
    }

    /// Reads again soon: the window's rounds woken, else (no rounds) now.
    fn read_soon(&self) {
        if self.watches() {
            self.wake();
        } else {
            self.read_all();
        }
    }

    /// Before reading again: a read under way is let go.
    fn read_again(&self) {
        let _known = guard(&self.known);
        self.asked_again.fetch_add(1, Ordering::SeqCst);
        self.profiles_stale.store(true, Ordering::SeqCst);
        guard(&self.cpu).clear();
    }

    // ---- A function's logs, followed ----

    fn open_log(self: &Arc<Self>, params: &Value) -> Result<Value> {
        let words = self.words;
        let item = params
            .get("item")
            .and_then(Value::as_str)
            .filter(|item| !item.is_empty())
            .map(str::to_owned)
            .or_else(|| guard(&self.shown_function).clone())
            .with_context(|| words.on_a_function)?;
        let parts: Vec<&str> = item.split(SEP).collect();
        let ["f", profile, region, function] = parts.as_slice() else {
            bail!("{}", words.on_a_function);
        };
        let group = format!("/aws/lambda/{function}");
        // Opened again (`since`: its last line's time): from just after it, else the last 10
        // minutes.
        let since = params.get("since").and_then(Value::as_i64);
        let from = since
            .and_then(|since| chrono::DateTime::from_timestamp_millis(since + 1))
            .map_or_else(
                || "10m".to_owned(),
                |at| at.to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
            );
        let following = self.aws()?.follow(
            Place {
                profile,
                region: Some(region),
            },
            &[
                "logs", "tail", &group, "--follow", "--since", &from, "--format", "detailed",
            ],
        )?;
        let stream = format!("log-{}", self.streams_made.fetch_add(1, Ordering::Relaxed));
        guard(&self.streams).insert(
            stream.clone(),
            Stream {
                stopper: following.stopper(),
            },
        );
        let plugin = Arc::clone(self);
        let told = stream.clone();
        std::thread::spawn(move || plugin.tell_lines(&told, &following, since));
        Ok(json!({"stream": stream, "title": function, "sources": []}))
    }

    /// Tells a followed log's lines as they come, gathered a moment at a time, then its end; none
    /// at or before `since` (already shown, should the CLI's time be coarser).
    fn tell_lines(&self, stream: &str, following: &Following, since: Option<i64>) {
        let mut gathered: Vec<Value> = Vec::new();
        let mut last = now_millis();
        let mut said_last = String::new();
        loop {
            let got = following.lines.recv_timeout(GATHER);
            let quiet = matches!(got, Err(RecvTimeoutError::Timeout));
            let ended = match got {
                Ok(Printed::Out(line)) => {
                    let told = log_line(&line, &mut last);
                    if since.is_none_or(|since| told["time"].as_i64() > Some(since)) {
                        gathered.push(told);
                    }
                    None
                }
                Ok(Printed::Err(line)) => {
                    if !line.trim().is_empty() {
                        said_last = line;
                    }
                    None
                }
                Ok(Printed::Ended(code)) => Some(code),
                Err(RecvTimeoutError::Timeout) => None,
                Err(RecvTimeoutError::Disconnected) => Some(None),
            };
            if !gathered.is_empty() && (ended.is_some() || gathered.len() >= LINES_MOST || quiet) {
                for chunk in gathered.chunks(LINES_MOST) {
                    self.peer
                        .notify("log/lines", &json!({"stream": stream, "lines": chunk}));
                }
                gathered.clear();
            }
            if let Some(code) = ended {
                let open = guard(&self.streams).remove(stream).is_some();
                if open {
                    let why = match (code, said_last.is_empty()) {
                        (Some(0) | None, true) => self.words.log_ended.to_owned(),
                        _ => format!(
                            "{}: {}",
                            self.words.log_ended,
                            self.trouble_text(&cli::trouble_of(&said_last))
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

/// A line of `aws logs tail --format detailed`: `TIME STREAM MESSAGE`; a line that does not
/// start with a time (a message's own later line) takes the last one's.
fn log_line(line: &str, last: &mut i64) -> Value {
    let mut parts = line.splitn(3, ' ');
    let first = parts.next().unwrap_or_default();
    let (time, source, text) = match cli::millis_of(first) {
        Some(time) => {
            let source = parts.next().unwrap_or_default();
            (time, source, parts.next().unwrap_or_default())
        }
        None => (*last, "", line),
    };
    *last = time;
    let mut told = json!({"time": time, "text": text, "source": source});
    if let Some(level) = level_of(text) {
        told["level"] = json!(level);
    }
    told
}

/// A log line's level, when it says one (`[ERROR]`, `ERROR`, `WARN`, Lambda's `REPORT`).
fn level_of(text: &str) -> Option<&'static str> {
    let head: String = text.chars().take(40).collect::<String>().to_uppercase();
    if head.contains("ERROR") || head.contains("FATAL") || head.contains("TRACEBACK") {
        Some("error")
    } else if head.contains("WARN") {
        Some("warn")
    } else if head.contains("DEBUG") {
        Some("debug")
    } else {
        None
    }
}

/// Whether a machine needs the person: a failed status check, or an alarm of it ringing.
fn machine_troubled(machine: &Machine, alarms: &[Alarm]) -> bool {
    machine.checks.as_ref().is_some_and(model::Checks::failed)
        || alarms
            .iter()
            .any(|alarm| alarm.ringing() && alarm.of_machine(&machine.id))
}

fn checks_word(checks: &model::Checks) -> String {
    if checks.system == checks.instance {
        checks.system.clone()
    } else {
        format!("{}/{}", checks.system, checks.instance)
    }
}

/// A list as read, cut when the CLI says more were there (`NextToken` beside it).
fn part<T>(items: Vec<T>, answer: &Value) -> Part<T> {
    Part {
        cut: answer
            .get("NextToken")
            .is_some_and(|token| !token.is_null()),
        items,
        error: None,
    }
}

/// An error's words, as the person reads them.
fn said(words: &Words, error: &anyhow::Error) -> String {
    let text = match error.downcast_ref::<Trouble>() {
        Some(Trouble::SignedOut) => words.signed_out.to_owned(),
        Some(Trouble::NoCredentials) => words.no_credentials.to_owned(),
        Some(Trouble::NoRegion) => words.no_region.to_owned(),
        Some(Trouble::Refused(said) | Trouble::Failed(said)) => said.clone(),
        None => cli::hide_keys(&format!("{error:#}")),
    };
    shortened(&one_line(&text), REASON_MOST)
}

/// What an error was: the CLI's trouble, or a failure.
fn trouble(error: &anyhow::Error) -> Trouble {
    error
        .downcast_ref::<Trouble>()
        .cloned()
        .unwrap_or_else(|| Trouble::Failed(cli::hide_keys(&format!("{error:#}"))))
}

fn comparison_sign(comparison: &str) -> &str {
    match comparison {
        "GreaterThanThreshold" => ">",
        "GreaterThanOrEqualToThreshold" => ">=",
        "LessThanThreshold" => "<",
        "LessThanOrEqualToThreshold" => "<=",
        other => other,
    }
}

/// A number as people write it: `80`, `0.5`.
fn number_text(number: f64) -> String {
    if number.fract() == 0.0 && number.abs() < 1e15 {
        format!("{number:.0}")
    } else {
        format!("{number}")
    }
}

fn size_text(bytes: u64) -> String {
    #[allow(clippy::cast_precision_loss)]
    let bytes_f = bytes as f64;
    if bytes < 1024 {
        format!("{bytes} B")
    } else if bytes < 1024 * 1024 {
        format!("{:.1} KiB", bytes_f / 1024.0)
    } else {
        format!("{:.1} MiB", bytes_f / 1024.0 / 1024.0)
    }
}

pub fn id_of(parts: &[&str]) -> String {
    parts.join(&SEP.to_string())
}

/// The AWS console's page of a row: a machine, an alarm or a function (China's and GovCloud's
/// regions have consoles of their own).
fn console_url(item: &str) -> Option<String> {
    let parts: Vec<&str> = item.split(SEP).collect();
    let (kind, region, name) = match parts.as_slice() {
        [kind, _, region, name] => (*kind, *region, *name),
        _ => return None,
    };
    // A region is part of the console's host: AWS's form only (`eu-west-1`), never another host.
    let is_region = !region.is_empty()
        && region
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
    if !is_region {
        return None;
    }
    let host = if region.starts_with("cn-") {
        "console.amazonaws.cn".to_owned()
    } else if region.starts_with("us-gov-") {
        "console.amazonaws-us-gov.com".to_owned()
    } else {
        format!("{region}.console.aws.amazon.com")
    };
    let encoded = urlencoding::encode(name);
    match kind {
        "m" => Some(format!(
            "https://{host}/ec2/home?region={region}#InstanceDetails:instanceId={encoded}"
        )),
        "a" => Some(format!(
            "https://{host}/cloudwatch/home?region={region}#alarmsV2:alarm/{encoded}"
        )),
        "f" => Some(format!(
            "https://{host}/lambda/home?region={region}#/functions/{encoded}"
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
        if !plugin.hello.person_acts() && (method == "action/run" || method.starts_with("log/")) {
            return Err(anyhow::anyhow!("{}", plugin.words.agents_only_read).into());
        }
        match method {
            "rows/list" => Ok(plugin.rows(params)?),
            "row/get" => Ok(plugin.row(params)?),
            "stats/get" => Ok(plugin.stats(params)?),
            "series/list" => Ok(plugin.series(params)?),
            "action/run" => Ok(plugin.act(params)?),
            "log/open" => Ok(plugin.open_log(params)?),
            "log/close" => Ok(plugin.close_log(params)?),
            "tool/call" => Ok(tools::call(plugin, params)),
            other => Err(Refusal::no_method(other)),
        }
    }

    /// For the web page: read when asked, nothing told, the shown profiles changed on the newest
    /// file, actions and logs as in the window.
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
    rpc::serve("unifyterm-aws", |hello, peer| {
        Shared(Arc::new(Plugin::greeted(hello, peer)))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_regions_setting() {
        assert_eq!(regions_setting(Some(&json!("all"))), Regions::All);
        assert_eq!(regions_setting(Some(&json!(" ALL "))), Regions::All);
        assert_eq!(
            regions_setting(Some(&json!([
                "eu-west-1",
                " us-east-1 ",
                "",
                "eu-west-1",
                5
            ]))),
            Regions::Named(vec!["eu-west-1".into(), "us-east-1".into()])
        );
        assert_eq!(
            regions_setting(Some(&json!("ap-south-1"))),
            Regions::Named(vec!["ap-south-1".into()])
        );
        assert_eq!(regions_setting(None), Regions::Named(Vec::new()));
        assert_eq!(regions_setting(Some(&json!(7))), Regions::Named(Vec::new()));
    }

    #[test]
    fn console_pages_by_row_and_region() {
        assert_eq!(
            console_url(&id_of(&["m", "work", "eu-west-1", "i-1"])).as_deref(),
            Some(
                "https://eu-west-1.console.aws.amazon.com/ec2/home?region=eu-west-1#InstanceDetails:instanceId=i-1"
            )
        );
        assert_eq!(
            console_url(&id_of(&["a", "work", "cn-north-1", "cpu high/1"])).as_deref(),
            Some(
                "https://console.amazonaws.cn/cloudwatch/home?region=cn-north-1#alarmsV2:alarm/cpu%20high%2F1"
            )
        );
        assert!(
            console_url(&id_of(&["f", "gov", "us-gov-west-1", "orders"]))
                .is_some_and(|url| url.starts_with("https://console.amazonaws-us-gov.com/lambda/"))
        );
        assert_eq!(console_url(&id_of(&["g", "work", "eu-west-1"])), None);
        // A region not in AWS's form opens nothing (it would be another host).
        assert_eq!(
            console_url(&id_of(&["m", "work", "evil.example/x", "i-1"])),
            None
        );
        assert_eq!(console_url(&id_of(&["m", "work", "", "i-1"])), None);
        assert_eq!(console_url("nothing"), None);
    }

    #[test]
    fn log_lines_with_their_time_stream_and_level() {
        let mut last = 0;
        let line = log_line(
            "2026-12-10T18:55:19.367000+00:00 2026/12/10/[$LATEST]abc [ERROR] KeyError: 'id'",
            &mut last,
        );
        assert_eq!(line["source"], "2026/12/10/[$LATEST]abc");
        assert_eq!(line["text"], "[ERROR] KeyError: 'id'");
        assert_eq!(line["level"], "error");
        let at = line["time"].as_i64().expect("time");
        let next = log_line("  File \"index.py\", line 1", &mut last);
        assert_eq!(
            next["time"], at,
            "a later line of the message takes its time"
        );
        assert_eq!(next["text"], "  File \"index.py\", line 1");
        assert!(next.get("level").is_none());
    }

    #[test]
    fn filters_by_name_and_the_first_for_none() {
        let words = Words::of(false);
        assert_eq!(filter_at(&words.machine_filters, Some("Stopped")), 3);
        assert_eq!(filter_at(&words.machine_filters, Some("nope")), 0);
        assert_eq!(filter_at(&words.function_filters, None), 0);
    }

    #[test]
    fn numbers_and_sizes_as_people_write_them() {
        assert_eq!(number_text(80.0), "80");
        assert_eq!(number_text(0.5), "0.5");
        assert_eq!(size_text(155), "155 B");
        assert_eq!(size_text(2048), "2.0 KiB");
        assert_eq!(size_text(5 * 1024 * 1024), "5.0 MiB");
    }
}
