//! UnifyTerm's plugin protocol 1, the plugin's side.
//!
//! A thread reads standard input. UnifyTerm's requests go, in order, to the thread that answers
//! them; UnifyTerm's answers to the plugin's own asks (`secret/get`, `host/open`) go to the ask
//! that waits for them. So a request may ask UnifyTerm something before it answers: UnifyTerm
//! answers asks while it waits (its `host.rs`).

use std::collections::HashMap;
use std::io::{BufRead as _, Write as _};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use anyhow::{Context as _, Result, bail};
use serde_json::{Value, json};

/// The plugin protocol these plugins speak.
pub const PROTOCOL: u64 = 1;
/// Whether UnifyTerm (0.35 and later) takes `path` to open: a whole path, at most 8 KiB, with no
/// control character (a file name may hold one on Linux and macOS: such a path the plugin opens
/// itself). Whether it is there is asked apart.
#[must_use]
pub fn host_opens(path: &std::path::Path) -> bool {
    const LONGEST: usize = 8 * 1024;
    let text = path.to_string_lossy();
    path.is_absolute() && text.len() <= LONGEST && !text.chars().any(char::is_control)
}

/// UnifyTerm waits 10 seconds for an answer and ends a plugin that takes longer: what is done
/// while it waits ends before.
pub const ASKED_WITHIN: Duration = Duration::from_secs(8);
/// UnifyTerm 0.11 and later wait a minute for an action.
pub const ACTION_WITHIN: Duration = Duration::from_secs(50);
/// JSON-RPC's codes, and this plugin's own for "it failed".
pub const PARSE_ERROR: i64 = -32700;
pub const INVALID_REQUEST: i64 = -32600;
pub const METHOD_NOT_FOUND: i64 = -32601;
pub const INVALID_PARAMS: i64 = -32602;
pub const FAILED: i64 = 1;

/// What a plugin is started for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StartedFor {
    /// The window: views, counts, notes. Absent (UnifyTerm 0.10): this.
    Window,
    /// `ut plugin check` or `add`: a hello, and it is ended. Also a purpose this version does not
    /// know.
    Check,
    /// `ut mcp`: its tools, for an agent.
    Tools,
    /// `ut plugin serve` (UnifyTerm 0.41): the web page. The person reads and acts, as in
    /// the window, beside the window's run: nothing read in the background, no long connection,
    /// none of the window's files written. See `docs/design-web-mode.md`.
    Web,
}

/// What UnifyTerm's hello (`initialize`) tells.
#[derive(Debug, Clone, PartialEq)]
pub struct Hello {
    /// `[plugins.NAME.settings]`; an empty object when none, or not an object.
    pub settings: Value,
    /// The person's language (`zh-CN`); the settings' `locale` over UnifyTerm's.
    pub locale: String,
    /// The plugin's own folder.
    pub data_dir: Option<PathBuf>,
    pub started_for: StartedFor,
    /// UnifyTerm's version (`0.14.0`), empty when not told.
    pub host_version: String,
    /// The proxy the settings name (`socks5://…`, `http://…`).
    pub proxy: Option<String>,
    /// UnifyTerm's window says its font draws Nerd Font icons (`host.nerdFont`, 0.36); false when
    /// not told (an older host, `ut mcp`, `ut plugin check`) or not `true`.
    pub nerd_font: bool,
}

impl Hello {
    #[must_use]
    pub fn read(params: &Value) -> Self {
        let settings = params
            .get("settings")
            .filter(|value| value.is_object())
            .cloned()
            .unwrap_or_else(|| json!({}));
        let locale = settings
            .get("locale")
            .or_else(|| params.get("locale"))
            .and_then(Value::as_str)
            .unwrap_or("en")
            .to_owned();
        // Absent (UnifyTerm 0.10): the window. A purpose this version does not know is given the
        // least: the hello, and nothing started (no news looked for, nothing sent).
        let started_for = match params.get("startedFor") {
            None | Some(Value::Null) => StartedFor::Window,
            Some(value) => match value.as_str() {
                Some("window") => StartedFor::Window,
                Some("tools") => StartedFor::Tools,
                Some("web") => StartedFor::Web,
                _ => StartedFor::Check,
            },
        };
        let proxy = params
            .get("proxy")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|proxy| !proxy.is_empty())
            .map(str::to_owned);
        Self {
            settings,
            locale,
            data_dir: params
                .get("dataDir")
                .and_then(Value::as_str)
                .filter(|dir| !dir.is_empty())
                .map(PathBuf::from),
            started_for,
            host_version: params
                .pointer("/host/version")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned(),
            proxy,
            nerd_font: params.pointer("/host/nerdFont") == Some(&Value::Bool(true)),
        }
    }

    /// The person acts here (the window, the web page): actions run and lists change. A run for
    /// agents only reads; a check does nothing.
    #[must_use]
    pub fn person_acts(&self) -> bool {
        matches!(self.started_for, StartedFor::Window | StartedFor::Web)
    }

    /// What is shown is read when asked (and again when older than the refresh time), never by a
    /// loop in the background: every run but the window's.
    #[must_use]
    pub fn reads_when_asked(&self) -> bool {
        self.started_for != StartedFor::Window
    }

    /// This run owns the window's files (what agents read as "now") and what stays open (a
    /// tunnel): the window's run only.
    #[must_use]
    pub fn owns_window(&self) -> bool {
        self.started_for == StartedFor::Window
    }

    /// The person reads Chinese.
    #[must_use]
    pub fn chinese(&self) -> bool {
        self.locale.to_ascii_lowercase().starts_with("zh")
    }

    /// How long an action the person ran may take: UnifyTerm 0.11 and later wait a minute, 0.10
    /// waits 10 seconds for everything (and an unreadable version is taken as the older).
    #[must_use]
    pub fn action_within(&self) -> Duration {
        if self.host_at_least(0, 11) {
            ACTION_WITHIN
        } else {
            ASKED_WITHIN
        }
    }

    /// UnifyTerm is `major.minor` or later (an unreadable version is taken as older): what a
    /// later version draws (UnifyTerm 0.16's charts) is offered only to it.
    #[must_use]
    pub fn host_at_least(&self, major: u64, minor: u64) -> bool {
        let mut parts = self
            .host_version
            .trim()
            .split(['.', '-', '+'])
            .map(|part| part.parse::<u64>().ok());
        matches!(
            (parts.next().flatten(), parts.next().flatten()),
            (Some(has_major), Some(has_minor)) if (has_major, has_minor) >= (major, minor)
        )
    }

    /// A whole number from the settings, between `least` and `most`; `default` when absent or not
    /// a number.
    #[must_use]
    pub fn number(&self, key: &str, default: u64, least: u64, most: u64) -> u64 {
        self.settings
            .get(key)
            .and_then(Value::as_u64)
            .unwrap_or(default)
            .clamp(least, most)
    }

    /// A yes or no from the settings; `default` when absent or neither.
    #[must_use]
    pub fn flag(&self, key: &str, default: bool) -> bool {
        self.settings
            .get(key)
            .and_then(Value::as_bool)
            .unwrap_or(default)
    }
}

/// Why a request is not answered: JSON-RPC's code and a message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refusal {
    pub code: i64,
    pub message: String,
}

impl Refusal {
    #[must_use]
    pub fn new(code: i64, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }

    #[must_use]
    pub fn no_method(method: &str) -> Self {
        Self::new(METHOD_NOT_FOUND, format!("no method {method}"))
    }
}

impl From<anyhow::Error> for Refusal {
    fn from(error: anyhow::Error) -> Self {
        Self::new(FAILED, format!("{error:#}"))
    }
}

/// UnifyTerm, as the plugin speaks to it: answers, notices, and asks.
#[derive(Debug, Clone, Default)]
pub struct Peer {
    inner: Arc<PeerInner>,
}

#[derive(Debug, Default)]
struct PeerInner {
    /// Standard output, one whole line at a time.
    out: Mutex<()>,
    asks: AtomicU64,
    /// The asks waiting for UnifyTerm's answer, by id.
    waiting: Mutex<HashMap<String, Sender<Result<Value, String>>>>,
}

impl Peer {
    pub fn line(&self, message: &Value) {
        let _held = self
            .inner
            .out
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let mut out = std::io::stdout().lock();
        let _ = writeln!(out, "{message}");
        let _ = out.flush();
    }

    pub fn notify(&self, method: &str, params: &Value) {
        self.line(&json!({"jsonrpc": "2.0", "method": method, "params": params}));
    }

    /// The line at the view's top; `tone` is `fine`, `waiting` or `wrong`.
    pub fn status(&self, text: &str, tone: &str) {
        self.notify("status", &json!({"text": text, "tone": tone}));
    }

    /// `manifest/changed`: the plugin offers `manifest` now (the whole of it, as `initialize`
    /// answered): its views' filters, its actions, its tools. UnifyTerm 0.20 and later take it at
    /// once; older ones pass over a notice they do not know, so it is sent to any.
    pub fn manifest_changed(&self, manifest: &Value) {
        self.notify("manifest/changed", manifest);
    }

    /// `view/changed`: the view (only `items`, when given) is to be read again.
    pub fn changed(&self, view: &str, items: Option<&[String]>) {
        match items {
            Some(items) => self.notify("view/changed", &json!({"view": view, "items": items})),
            None => self.notify("view/changed", &json!({"view": view})),
        }
    }

    /// Asks UnifyTerm `method` and waits at most `within` for its answer.
    pub fn ask(&self, method: &str, params: &Value, within: Duration) -> Result<Value> {
        let id = format!("ask-{}", self.inner.asks.fetch_add(1, Ordering::Relaxed));
        let (answered, answer) = channel();
        self.waiting().insert(id.clone(), answered);
        self.line(&json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}));
        let got = answer.recv_timeout(within);
        self.waiting().remove(&id);
        match got {
            Ok(Ok(value)) => Ok(value),
            Ok(Err(why)) => bail!("UnifyTerm refused {method}: {why}"),
            Err(_) => bail!(
                "UnifyTerm did not answer {method} within {}s",
                within.as_secs()
            ),
        }
    }

    /// One of the plugin's secrets (`secret/get`), none when none is kept.
    pub fn secret(&self, name: &str, within: Duration) -> Result<Option<String>> {
        let got = self.ask("secret/get", &json!({"name": name}), within)?;
        Ok(got.get("value").and_then(Value::as_str).map(str::to_owned))
    }

    pub fn set_secret(&self, name: &str, value: &str, within: Duration) -> Result<()> {
        self.ask("secret/set", &json!({"name": name, "value": value}), within)
            .map(drop)
    }

    pub fn delete_secret(&self, name: &str, within: Duration) -> Result<()> {
        self.ask("secret/delete", &json!({"name": name}), within)
            .map(drop)
    }

    /// Asks UnifyTerm to open `url` in the system's browser: only an http or https address, and
    /// only just after the person ran one of the plugin's actions.
    pub fn open(&self, url: &str, within: Duration) -> Result<()> {
        let lower = url.to_ascii_lowercase();
        if !(lower.starts_with("https://") || lower.starts_with("http://")) {
            bail!("not a web address: {url}");
        }
        self.ask("host/open", &json!({"url": url}), within)
            .map(drop)
    }

    /// Asks UnifyTerm (0.35 and later) to open `path` with the program the system gives its kind
    /// (or show a folder): a whole path that is there, with no control character, at most 8 KiB;
    /// only just after the person ran one of the plugin's actions. The program started is
    /// UnifyTerm's, so it stays when the plugin stops.
    pub fn open_path(&self, path: &std::path::Path, within: Duration) -> Result<()> {
        let text = path.to_string_lossy();
        if !host_opens(path) {
            bail!("not a path UnifyTerm opens: {}", text.escape_debug());
        }
        if !path.exists() {
            bail!("not there: {}", text.escape_debug());
        }
        self.ask("host/open", &json!({"path": text}), within)
            .map(drop)
    }

    fn waiting(&self) -> std::sync::MutexGuard<'_, HashMap<String, Sender<Result<Value, String>>>> {
        self.inner
            .waiting
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// UnifyTerm's answer to the ask `id`; one nobody waits for (late) is dropped.
    fn answered(&self, id: &str, message: &Value) {
        let Some(waiter) = self.waiting().remove(id) else {
            return;
        };
        let got = match message.get("error") {
            Some(error) => Err(error
                .get("message")
                .and_then(Value::as_str)
                .unwrap_or("no reason given")
                .to_owned()),
            None => Ok(message.get("result").cloned().unwrap_or(Value::Null)),
        };
        let _ = waiter.send(got);
    }

    fn refuse(&self, id: &Value, code: i64, message: &str) {
        self.line(
            &json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message}}),
        );
    }
}

/// A plugin, once greeted.
pub trait Plugin: Send + Sync + 'static {
    /// The answer to the hello.
    fn manifest(&self) -> Value;
    /// The answer to one of UnifyTerm's requests (not `initialize`, not `shutdown`).
    fn answer(&self, method: &str, params: &Value) -> Result<Value, Refusal>;
    /// After the hello, in a window's run only: start looking for news.
    fn start(self: Arc<Self>) {}
    /// Before the process ends (`shutdown`, or UnifyTerm closed standard input): end every
    /// program it started that would run on (a process ending does not end its children).
    fn stop(&self) {}
    /// It keeps the web run's promises (`docs/design-web-mode.md`): its hello then says
    /// `"startedFor": "web"`, and only then does UnifyTerm show it on the web page.
    fn knows_web(&self) -> bool {
        false
    }
}

/// The hello's answer: the plugin's manifest, saying `"startedFor": "web"` when started for the
/// web page by a plugin that knows it.
fn hello_answer<P: Plugin>(plugin: &P, hello: &Hello) -> Value {
    let mut manifest = plugin.manifest();
    if hello.started_for == StartedFor::Web
        && plugin.knows_web()
        && let Some(fields) = manifest.as_object_mut()
    {
        fields.insert("startedFor".into(), json!("web"));
    }
    manifest
}

/// How long UnifyTerm (and serve) wait for an answer that is not an action's.
const HOST_WAITS: Duration = Duration::from_secs(10);

/// How long a web run's request (not an action) may take before the kit answers for it (see
/// [`WebAnswers`]): serve waits [`HOST_WAITS`] for it, then takes the plugin for stuck and starts
/// it again. Later than [`ASKED_WITHIN`], which plugins bound their own reads by: a read so
/// bounded answers in its own words (what it read, or why not).
pub const WEB_ANSWER_WITHIN: Duration = Duration::from_secs(9);

const _: () = assert!(
    ASKED_WITHIN.as_millis() < WEB_ANSWER_WITHIN.as_millis()
        && WEB_ANSWER_WITHIN.as_millis() < HOST_WAITS.as_millis()
);

/// The exit code of a process whose main thread panicked (Rust's own).
const PANICKED: i32 = 101;

/// A request that only reads (`rows/list`, `stats/get`, …), by the protocol's names: its last
/// answer may be given again. Not one that opens, adds or runs something (`log/open`,
/// `sources/add`, `tool/call`, `action/run`).
fn only_reads(method: &str) -> bool {
    method.ends_with("/list") || method.ends_with("/get")
}

/// How many reads' last answers a web run keeps: its views', and the queries typed last.
const LAST_ANSWERS_KEPT: usize = 32;

/// The last answers to the reads the web page asked for, by method and parameters, the one
/// answered last at the end. Only the plugin's thread keeps answers, in the order it gave them, so
/// an older answer never takes a newer one's place.
#[derive(Default)]
struct LastAnswers(Vec<(String, Result<Value, Refusal>)>);

impl LastAnswers {
    /// The key a request's answer is kept by: a read's only.
    fn key(method: &str, params: &Value) -> Option<String> {
        only_reads(method).then(|| format!("{method} {params}"))
    }

    fn get(&self, key: &str) -> Option<Result<Value, Refusal>> {
        self.0
            .iter()
            .find(|(kept, _)| kept == key)
            .map(|(_, answer)| answer.clone())
    }

    fn keep(&mut self, key: String, answer: Result<Value, Refusal>) {
        self.0.retain(|(kept, _)| *kept != key);
        if self.0.len() >= LAST_ANSWERS_KEPT {
            drop(self.0.remove(0));
        }
        self.0.push((key, answer));
    }
}

type SharedAnswers = Arc<Mutex<LastAnswers>>;

fn lock(last: &SharedAnswers) -> std::sync::MutexGuard<'_, LastAnswers> {
    last.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A web run's requests, done one at a time on a thread of their own (the plugin answers one
/// request at a time, as in every run); each is answered from a thread of its own, its time
/// counted from when it came, so one under way (a slow read, an action's minute) never makes the
/// next late. One that takes longer than [`WEB_ANSWER_WITHIN`] goes on,
/// and is answered by the kit: a read the page asked before, by its last answer (the rows shown
/// stay while they are read again); anything else, "still working". When it ends, its view is told
/// changed, so the page asks again and is given what was read. Reads that take long (a cloud's
/// every region, a slow server) are read in full without serve giving up on the plugin.
struct WebAnswers {
    jobs: Sender<Job>,
    peer: Peer,
    last: SharedAnswers,
    still_working: &'static str,
}

struct Job {
    method: String,
    params: Value,
    done: Sender<Result<Value, Refusal>>,
}

impl WebAnswers {
    fn start<P: Plugin>(plugin: Arc<P>, peer: Peer, hello: &Hello) -> Self {
        let (jobs, taken) = channel::<Job>();
        let last = SharedAnswers::default();
        let kept = Arc::clone(&last);
        std::thread::spawn(move || {
            while let Ok(job) = taken.recv() {
                // A panic ends the process, as it does when the plugin answers on the main
                // thread: UnifyTerm then sees the plugin end (the panic's words went to standard
                // error) and can start it again.
                let answer = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    plugin.answer(&job.method, &job.params)
                }));
                match answer {
                    Ok(answer) => {
                        if let Some(key) = LastAnswers::key(&job.method, &job.params) {
                            lock(&kept).keep(key, answer.clone());
                        }
                        let _ = job.done.send(answer);
                    }
                    Err(_) => std::process::exit(PANICKED),
                }
            }
        });
        Self {
            jobs,
            peer,
            last,
            still_working: if hello.chinese() {
                "还在处理（比网页等的时间长）：做完后这个视图会自己再读一次"
            } else {
                "Still working on it (longer than the page waits): the view reads again once it is done"
            },
        }
    }

    /// Takes a request and answers it from a thread of its own, so the next request is read at
    /// once: each request's time is counted from when it came, whatever is under way before it.
    fn take(&self, request: Request) {
        let Request {
            id,
            method,
            params,
            came,
        } = request;
        let (done, answered) = channel();
        let job = Job {
            method: method.clone(),
            params: params.clone(),
            done,
        };
        let sent = self.jobs.send(job).is_ok();
        let peer = self.peer.clone();
        let last = Arc::clone(&self.last);
        let still_working = self.still_working;
        std::thread::spawn(move || {
            let (answer, late) = if sent {
                web_answer(&last, still_working, &method, &params, came, &answered)
            } else {
                (Err(stopped_answering()), false)
            };
            match answer {
                Ok(result) => peer.line(&json!({"jsonrpc": "2.0", "id": id, "result": result})),
                Err(refusal) => peer.refuse(&id, refusal.code, &refusal.message),
            }
            // Answered for by the kit: once the plugin's own answer comes, the view is read again.
            if late
                && answered.recv().is_ok()
                && let Some(view) = params.get("view").and_then(Value::as_str)
            {
                peer.changed(view, None);
            }
        });
    }
}

fn stopped_answering() -> Refusal {
    Refusal::new(FAILED, "the plugin stopped answering")
}

/// The answer to a web run's request that `came` when it did: the plugin's, or, when it is not
/// given in time, the kit's (see [`WebAnswers`]), with `true`.
fn web_answer(
    last: &SharedAnswers,
    still_working: &'static str,
    method: &str,
    params: &Value,
    came: Instant,
    answered: &Receiver<Result<Value, Refusal>>,
) -> (Result<Value, Refusal>, bool) {
    // An action has the minute UnifyTerm gives it, as in the window.
    if method == "action/run" {
        return (
            answered.recv().unwrap_or_else(|_| Err(stopped_answering())),
            false,
        );
    }
    match answered.recv_timeout(WEB_ANSWER_WITHIN.saturating_sub(came.elapsed())) {
        Ok(answer) => (answer, false),
        Err(RecvTimeoutError::Disconnected) => (Err(stopped_answering()), false),
        Err(RecvTimeoutError::Timeout) => {
            let before = LastAnswers::key(method, params).and_then(|key| lock(last).get(&key));
            (
                before.unwrap_or_else(|| Err(Refusal::new(FAILED, still_working))),
                true,
            )
        }
    }
}

/// A request read from standard input.
struct Request {
    id: Value,
    method: String,
    params: Value,
    /// When it was read: UnifyTerm's wait for its answer began about then.
    came: Instant,
}

/// Speaks the protocol on standard input and output until UnifyTerm says `shutdown` or closes
/// standard input; `greet` makes the plugin from the hello. `name` is for what goes to standard
/// error.
pub fn serve<P: Plugin>(name: &str, greet: impl FnOnce(&Hello, Peer) -> P) -> ! {
    let peer = Peer::default();
    let (requests, requested) = channel::<Request>();
    let reader = peer.clone();
    let reader_name = name.to_owned();
    std::thread::spawn(move || read_input(&reader_name, &reader, &requests));
    let mut greet = Some(greet);
    let mut plugin: Option<Arc<P>> = None;
    let mut web: Option<WebAnswers> = None;
    while let Ok(request) = requested.recv() {
        if let Some(web) = &web
            && request.method != "shutdown"
            && request.method != "initialize"
        {
            web.take(request);
            continue;
        }
        let Request {
            id, method, params, ..
        } = request;
        if method == "initialize" {
            let Some(greet) = greet.take() else {
                peer.refuse(&id, INVALID_REQUEST, "initialize again");
                continue;
            };
            if params.get("protocol").and_then(Value::as_u64) != Some(PROTOCOL) {
                eprintln!(
                    "{name}: UnifyTerm speaks protocol {:?}; this plugin {PROTOCOL}",
                    params.get("protocol")
                );
            }
            let hello = Hello::read(&params);
            let greeted = Arc::new(greet(&hello, peer.clone()));
            peer.line(
                &json!({"jsonrpc": "2.0", "id": id, "result": hello_answer(&*greeted, &hello)}),
            );
            if hello.started_for == StartedFor::Window {
                Arc::clone(&greeted).start();
            }
            if hello.started_for == StartedFor::Web {
                web = Some(WebAnswers::start(
                    Arc::clone(&greeted),
                    peer.clone(),
                    &hello,
                ));
            }
            plugin = Some(greeted);
            continue;
        }
        let answer = match (&plugin, method.as_str()) {
            (_, "shutdown") => Ok(Value::Null),
            (None, _) => Err(Refusal::new(
                INVALID_PARAMS,
                format!("{method} before initialize"),
            )),
            (Some(plugin), _) => plugin.answer(&method, &params),
        };
        match answer {
            Ok(result) => peer.line(&json!({"jsonrpc": "2.0", "id": id, "result": result})),
            Err(refusal) => peer.refuse(&id, refusal.code, &refusal.message),
        }
        if method == "shutdown" {
            break;
        }
    }
    if let Some(plugin) = &plugin {
        plugin.stop();
    }
    // Threads still looking for news end with the process; a program they wait for with a time
    // limit ends by itself, and one that would run on was ended by `stop`.
    std::process::exit(0)
}

fn read_input(name: &str, peer: &Peer, requests: &Sender<Request>) {
    let mut input = std::io::stdin().lock();
    let mut bytes = Vec::new();
    loop {
        bytes.clear();
        match input.read_until(b'\n', &mut bytes) {
            Ok(0) | Err(_) => break,
            Ok(_) => {}
        }
        // A line that is not UTF-8 is read as well as it can be, not taken as the end.
        let line = String::from_utf8_lossy(&bytes);
        if line.trim().is_empty() {
            continue;
        }
        let Ok(message) = serde_json::from_str::<Value>(line.trim()) else {
            eprintln!(
                "{name}: not a JSON message: {}",
                line.chars().take(120).collect::<String>()
            );
            peer.refuse(&Value::Null, PARSE_ERROR, "not a JSON message");
            continue;
        };
        let Some(id) = message.get("id") else {
            // A notification: UnifyTerm sends none these plugins need.
            continue;
        };
        match message.get("method").and_then(Value::as_str) {
            Some(method) => {
                let request = Request {
                    id: id.clone(),
                    method: method.to_owned(),
                    params: message.get("params").cloned().unwrap_or(Value::Null),
                    came: Instant::now(),
                };
                if requests.send(request).is_err() {
                    break;
                }
            }
            None if message.get("result").is_some() || message.get("error").is_some() => {
                if let Some(id) = id.as_str() {
                    peer.answered(id, &message);
                }
            }
            None => peer.refuse(id, INVALID_REQUEST, "a request with no method"),
        }
    }
}

/// A request's text parameter `key`, not empty.
pub fn text<'a>(params: &'a Value, key: &str) -> Result<&'a str> {
    params
        .get(key)
        .and_then(Value::as_str)
        .filter(|text| !text.is_empty())
        .with_context(|| format!("no {key}"))
}

/// For reads in the background: waits `pause`, or until woken (`R`). Wakes that came while the
/// last read ran count as one: ten presses make one read, not ten in a row. False when the run
/// ended (every sender dropped, as `stop` does).
pub fn rest(woken: &Receiver<()>, pause: Duration) -> bool {
    let go_on = match woken.recv_timeout(pause) {
        Ok(()) | Err(RecvTimeoutError::Timeout) => true,
        Err(RecvTimeoutError::Disconnected) => false,
    };
    while woken.try_recv().is_ok() {}
    go_on
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read_of(n: usize) -> String {
        LastAnswers::key("rows/list", &json!({"view": "things", "query": n})).expect("a read")
    }

    #[test]
    fn a_web_run_keeps_the_last_answers_of_the_reads_asked_last() {
        let mut last = LastAnswers::default();
        for n in 0..=LAST_ANSWERS_KEPT {
            last.keep(read_of(n), Ok(json!(n)));
        }
        assert_eq!(last.0.len(), LAST_ANSWERS_KEPT);
        assert_eq!(last.get(&read_of(0)), None, "the oldest let go");
        assert_eq!(last.get(&read_of(1)), Some(Ok(json!(1))));
        last.keep(read_of(1), Ok(json!("again")));
        assert_eq!(last.0.len(), LAST_ANSWERS_KEPT, "kept once");
        assert_eq!(last.get(&read_of(1)), Some(Ok(json!("again"))));
        last.keep(read_of(LAST_ANSWERS_KEPT + 1), Ok(json!("new")));
        assert_eq!(
            last.get(&read_of(1)),
            Some(Ok(json!("again"))),
            "kept again, so not the oldest"
        );
        assert_eq!(last.get(&read_of(2)), None);
        assert_eq!(
            LastAnswers::key("log/open", &json!({"view": "things"})),
            None
        );
        assert_eq!(LastAnswers::key("action/run", &json!({})), None);
    }

    /// Each run answers the three questions as `docs/design-web-mode.md` says, whatever the mode.
    #[test]
    fn each_purpose_answers_who_acts_how_it_reads_and_what_it_owns() {
        let answers = |purpose: Value| {
            let hello = Hello::read(&json!({"startedFor": purpose}));
            (
                hello.person_acts(),
                hello.reads_when_asked(),
                hello.owns_window(),
            )
        };
        assert_eq!(answers(json!("window")), (true, false, true));
        assert_eq!(answers(Value::Null), (true, false, true), "UnifyTerm 0.10");
        assert_eq!(answers(json!("web")), (true, true, false));
        assert_eq!(answers(json!("tools")), (false, true, false));
        assert_eq!(answers(json!("check")), (false, true, false));
        assert_eq!(
            answers(json!("later")),
            (false, true, false),
            "a purpose not known: nothing done, nothing owned"
        );
    }

    struct Said {
        web: bool,
    }

    impl Plugin for Said {
        fn manifest(&self) -> Value {
            json!({"name": "said", "views": []})
        }
        fn answer(&self, _: &str, _: &Value) -> Result<Value, Refusal> {
            Ok(Value::Null)
        }
        fn knows_web(&self) -> bool {
            self.web
        }
    }

    /// The hello says `"startedFor": "web"` only to the web page, and only for a plugin that
    /// knows it; nothing else of the manifest changes.
    #[test]
    fn the_hello_says_it_knows_the_web_page_only_when_it_does() {
        let hello = |purpose: &str| Hello::read(&json!({"startedFor": purpose}));
        let knows = Said { web: true };
        let answer = hello_answer(&knows, &hello("web"));
        assert_eq!(answer["startedFor"], "web");
        assert_eq!(answer["name"], "said");
        for purpose in ["window", "tools", "check"] {
            assert_eq!(
                hello_answer(&knows, &hello(purpose)),
                knows.manifest(),
                "{purpose}: as it was"
            );
        }
        let not_yet = Said { web: false };
        assert_eq!(
            hello_answer(&not_yet, &hello("web")),
            not_yet.manifest(),
            "a plugin not ready says nothing"
        );
    }

    #[test]
    fn many_wakes_are_one_rest_and_a_run_ended_says_so() {
        let (wake, woken) = channel();
        for _ in 0..10 {
            wake.send(()).expect("sent");
        }
        let began = std::time::Instant::now();
        assert!(rest(&woken, Duration::from_secs(5)), "woken: go on");
        assert!(began.elapsed() < Duration::from_secs(1), "at once");
        let began = std::time::Instant::now();
        assert!(rest(&woken, Duration::from_millis(200)), "the pause: go on");
        assert!(
            began.elapsed() >= Duration::from_millis(200),
            "the other nine were one: {:?}",
            began.elapsed()
        );
        drop(wake);
        assert!(!rest(&woken, Duration::from_secs(5)), "the run ended");
    }

    #[test]
    fn the_hello_is_read_with_defaults() {
        let hello = Hello::read(&json!({
            "protocol": 1, "host": {"version": "0.14.0"}, "dataDir": "/d", "locale": "zh-CN",
            "settings": {"poll_seconds": 0, "on": false}, "proxy": " socks5://h:1 ", "startedFor": "tools"
        }));
        assert_eq!(hello.data_dir, Some(PathBuf::from("/d")));
        assert!(hello.chinese());
        assert_eq!(hello.started_for, StartedFor::Tools);
        assert_eq!(hello.proxy.as_deref(), Some("socks5://h:1"));
        assert_eq!(hello.action_within(), ACTION_WITHIN);
        assert_eq!(
            hello.number("poll_seconds", 60, 5, 3600),
            5,
            "raised to the least"
        );
        assert_eq!(hello.number("absent", 60, 5, 3600), 60);
        assert!(!hello.flag("on", true));
        assert!(hello.flag("absent", true));

        let bare = Hello::read(&json!({"protocol": 1, "settings": "odd"}));
        assert_eq!(bare.settings, json!({}), "settings not an object: none");
        assert_eq!(
            bare.started_for,
            StartedFor::Window,
            "UnifyTerm 0.10 says nothing"
        );
        let purpose = |value: Value| Hello::read(&json!({"startedFor": value})).started_for;
        assert_eq!(purpose(json!("window")), StartedFor::Window);
        assert_eq!(purpose(json!(null)), StartedFor::Window, "null: as absent");
        assert_eq!(purpose(json!("tools")), StartedFor::Tools);
        assert_eq!(purpose(json!("web")), StartedFor::Web);
        assert_eq!(
            purpose(json!("preview")),
            StartedFor::Check,
            "a purpose not known: the least"
        );
        assert_eq!(purpose(json!(5)), StartedFor::Check);
        assert_eq!((bare.locale.as_str(), bare.chinese()), ("en", false));
        assert_eq!(
            bare.action_within(),
            ASKED_WITHIN,
            "unknown version: the shorter"
        );
        assert_eq!(bare.proxy, None);
        let older =
            Hello::read(&json!({"host": {"version": "0.10.2"}, "settings": {"locale": "zh"}}));
        assert_eq!(older.action_within(), ASKED_WITHIN);
        assert!(older.chinese(), "the settings' locale");
        let at = |version: &str| Hello::read(&json!({"host": {"version": version}}));
        assert!(at("0.16.0").host_at_least(0, 16));
        assert!(at("1.2.3").host_at_least(0, 16), "a later major");
        assert!(at("0.16.0-rc1").host_at_least(0, 16));
        assert!(!at("0.15.9").host_at_least(0, 16));
        assert!(!bare.host_at_least(0, 16), "unknown: older");
        assert!(!at("x.y").host_at_least(0, 1));
    }

    #[test]
    fn the_window_s_nerd_font_is_read_and_anything_else_is_no() {
        let nerd = |host: Value| Hello::read(&json!({"host": host})).nerd_font;
        assert!(nerd(json!({"version": "0.36.0", "nerdFont": true})));
        assert!(!nerd(json!({"version": "0.36.0", "nerdFont": false})));
        assert!(!nerd(json!({"version": "0.35.0"})), "not told: no");
        assert!(!nerd(json!({"nerdFont": "true"})), "not a bool: no");
        assert!(!nerd(json!({"nerdFont": 1})));
        assert!(!Hello::read(&json!({})).nerd_font);
    }

    #[test]
    fn an_answer_reaches_the_ask_that_waits_and_no_other() {
        let peer = Peer::default();
        let (answered, answer) = channel();
        peer.waiting().insert("ask-0".into(), answered);
        peer.answered("ask-9", &json!({"result": 1}));
        assert!(answer.try_recv().is_err(), "not another ask's");
        peer.answered(
            "ask-0",
            &json!({"error": {"code": -32000, "message": "no"}}),
        );
        assert_eq!(answer.try_recv().expect("given"), Err("no".to_owned()));
        assert!(peer.waiting().is_empty(), "given once");
    }

    #[test]
    fn a_path_unifyterm_would_refuse_is_refused_before_it_is_asked() {
        let peer = Peer::default();
        let folder = tempfile::tempdir().expect("a folder");
        let within = Duration::from_millis(50);
        let gone = folder.path().join("gone.txt");
        let line_end = folder.path().join("a\nb");
        let long = folder.path().join("x".repeat(9 * 1024));
        for (path, said) in [
            (std::path::Path::new("relative.txt"), "not a path"),
            (line_end.as_path(), "not a path"),
            (long.as_path(), "not a path"),
            (gone.as_path(), "not there"),
        ] {
            let refused = peer.open_path(path, within).expect_err("refused");
            assert!(format!("{refused:#}").contains(said), "{refused:#}");
        }
        assert!(peer.waiting().is_empty(), "UnifyTerm was not asked");
        // What a plugin opens itself instead (a name with a line end): not UnifyTerm's.
        assert!(!host_opens(&line_end) && !host_opens(&long));
        assert!(!host_opens(std::path::Path::new("relative.txt")));
        assert!(
            host_opens(&gone),
            "whole and plain: UnifyTerm's, there or not"
        );
    }
}
