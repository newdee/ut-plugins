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
use std::time::Duration;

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
}

/// A request read from standard input.
struct Request {
    id: Value,
    method: String,
    params: Value,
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
    while let Ok(request) = requested.recv() {
        let Request { id, method, params } = request;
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
            peer.line(&json!({"jsonrpc": "2.0", "id": id, "result": greeted.manifest()}));
            if hello.started_for == StartedFor::Window {
                Arc::clone(&greeted).start();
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
