//! UnifyTerm's Feishu plugin: the person's Feishu chats as an inbox view, with a count in the
//! tab row, a line at the window's foot for each new message, and replies (asked first).
//!
//! It speaks UnifyTerm's plugin protocol 1 (JSON-RPC 2.0, one message a line, on standard input
//! and output; `docs/plan-plugins.md` in UnifyTerm) and does all its Feishu work through
//! lark-cli, as the signed-in user. New messages are found by asking every `poll_seconds`, not by
//! `lark-cli event consume`: keepane listens on the same Feishu app, and Feishu hands each event
//! to only one of the listeners.

mod calendar;
mod inbox;
mod lark;
mod store;
mod sync;
mod tools;
mod words;

use std::collections::HashMap;
use std::io::{BufRead as _, Write as _};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use anyhow::{Context as _, Result, bail};
use serde_json::{Value, json};

use crate::inbox::{Filter, Inbox, Kept};
use crate::lark::Lark;
use crate::store::Store;
use crate::words::Words;

/// The plugin protocol this plugin speaks.
const PROTOCOL: u64 = 1;
/// The chats view (the calendar's is [`calendar::VIEW`]).
pub const VIEW: &str = "chats";
/// JSON-RPC's codes.
const PARSE_ERROR: i64 = -32700;
const INVALID_REQUEST: i64 = -32600;
const METHOD_NOT_FOUND: i64 = -32601;
const INVALID_PARAMS: i64 = -32602;
const FAILED: i64 = 1;
/// UnifyTerm waits 10 seconds for an answer (a minute for an action, from 0.11), and ends a
/// plugin that takes longer: what is asked of lark-cli while UnifyTerm waits must end before.
pub const ASKED_WITHIN: Duration = Duration::from_secs(8);
const ACTION_WITHIN: Duration = Duration::from_secs(50);
/// The messages of a chat shown.
const THREAD_MOST: &str = "30";
/// The settings' defaults and bounds.
const POLL_DEFAULT: u64 = 30;
const CHATS_DEFAULT: u64 = 50;
const CHATS_MOST: u64 = 100;

/// Standard output, one whole line at a time (answers and the sync's notices share it).
#[derive(Debug, Default)]
pub struct Out(Mutex<()>);

impl Out {
    pub fn line(&self, message: &Value) {
        let _held = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let mut out = std::io::stdout().lock();
        let _ = writeln!(out, "{message}");
        let _ = out.flush();
    }

    pub fn notify(&self, method: &str, params: &Value) {
        self.line(&json!({"jsonrpc": "2.0", "method": method, "params": params}));
    }

    pub fn status(&self, text: &str, tone: &str) {
        self.notify("status", &json!({"text": text, "tone": tone}));
    }
}

/// What the settings ask for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Settings {
    pub poll: Duration,
    pub chats: u64,
    /// The calendar view and its tool (`calendar = false`: neither).
    pub calendar: bool,
}

impl Settings {
    fn read(settings: &Value) -> Self {
        let number = |key: &str| settings.get(key).and_then(Value::as_u64);
        Self {
            poll: Duration::from_secs(number("poll_seconds").unwrap_or(POLL_DEFAULT).max(1)),
            chats: number("chats")
                .unwrap_or(CHATS_DEFAULT)
                .clamp(1, CHATS_MOST),
            calendar: settings
                .get("calendar")
                .and_then(Value::as_bool)
                .unwrap_or(true),
        }
    }
}

/// What the plugin works with once greeted.
#[derive(Debug)]
pub struct Plugin {
    pub out: Arc<Out>,
    /// lark-cli, or why there is none.
    pub lark: std::result::Result<Lark, String>,
    pub inbox: Mutex<Inbox>,
    pub words: &'static Words,
    pub settings: Settings,
    /// What it shares with its other run through its folder (drafts); none without a folder.
    pub store: Option<Store>,
    /// Started for the window (not for `ut plugin check`, nor for agents' tools).
    pub for_window: bool,
    /// How long a send the person asked for may take.
    send_within: Duration,
    /// The draft each chat showed the person when last opened: a reply clears only that one.
    shown_drafts: Mutex<HashMap<String, String>>,
    /// Asks the sync for a round now.
    wake: Mutex<Option<Sender<()>>>,
    sends: AtomicU64,
    /// The calendar's weeks, read in the background.
    calendar: calendar::Weeks,
}

impl Plugin {
    fn greeted(params: &Value, out: Arc<Out>) -> Self {
        let empty = json!({});
        let settings = params
            .get("settings")
            .filter(|value| value.is_object())
            .unwrap_or(&empty);
        // UnifyTerm's `locale` (the system's, from 0.11); the settings' `locale` over it.
        let locale = settings
            .get("locale")
            .or_else(|| params.get("locale"))
            .and_then(Value::as_str);
        let words = Words::for_locale(locale.unwrap_or("en"));
        let folder = params
            .get("dataDir")
            .and_then(Value::as_str)
            .map(std::path::Path::new);
        let kept_at = folder.map(|dir| dir.join("state.json"));
        let kept = kept_at.as_deref().map(Kept::load).unwrap_or_default();
        // Absent (UnifyTerm 0.10): the window.
        let started_for = params
            .get("startedFor")
            .and_then(Value::as_str)
            .unwrap_or("window");
        let host_version = params
            .pointer("/host/version")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let lark =
            Lark::from_setting(settings.get("lark_cli")).map_err(|error| format!("{error:#}"));
        let read = Settings::read(settings);
        Self {
            calendar: calendar::Weeks::new(lark.clone(), Arc::clone(&out), words, read.poll),
            out,
            lark,
            inbox: Mutex::new(Inbox {
                kept,
                kept_at,
                ..Inbox::default()
            }),
            words,
            settings: read,
            store: folder.map(Store::new),
            for_window: started_for == "window",
            send_within: send_within(host_version),
            shown_drafts: Mutex::new(HashMap::new()),
            wake: Mutex::new(None),
            sends: AtomicU64::new(0),
        }
    }

    pub fn inbox(&self) -> std::sync::MutexGuard<'_, Inbox> {
        self.inbox.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn lark(&self) -> Result<&Lark> {
        self.lark.as_ref().map_err(|why| anyhow::anyhow!("{why}"))
    }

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

    fn manifest(&self) -> Value {
        let words = self.words;
        // keys: UnifyTerm 0.14 opens the view with it (when nothing else has it); older ones skip it.
        let mut views = vec![
            json!({"id": VIEW, "kind": "inbox", "title": words.view, "filters": words.filters, "initials": true,
                   "place": "side", "keys": ["ctrl-alt-f"]}),
        ];
        if self.settings.calendar {
            // UnifyTerm 0.10 leaves out a kind it does not know, and keeps the chats.
            views.push(json!({"id": calendar::VIEW, "kind": "agenda", "title": words.calendar}));
        }
        json!({
            "protocol": PROTOCOL,
            "name": "feishu",
            "title": words.title,
            "version": env!("CARGO_PKG_VERSION"),
            "icon": "飞",
            "accent": "blue",
            "views": views,
            "actions": [
                {"id": "reply", "title": words.reply, "key": "r", "on": "thread", "sends": true,
                 "confirm": words.reply_confirm, "input": "compose"},
                {"id": "refresh", "title": words.refresh, "key": "R", "on": "view"}
            ],
            "tools": tools::offered(self.settings.calendar),
        })
    }

    /// `events/list`: the calendar's events, read from Feishu now.
    fn events(&self, params: &Value) -> Result<Value> {
        if !self.settings.calendar {
            bail!("the calendar is off (calendar = false in the settings)");
        }
        self.calendar.list(params)
    }

    fn items(&self, params: &Value) -> Value {
        let filter = Filter::named(params.get("filter").and_then(Value::as_str));
        let query = params.get("query").and_then(Value::as_str);
        let mut items = self.inbox().items(filter, query, self.words);
        // A chat with an agent's draft says so in the list (and the list changes when one comes).
        if let Some(store) = &self.store {
            for item in &mut items {
                let has_draft = item["id"]
                    .as_str()
                    .is_some_and(|chat| store.draft(chat).is_some());
                if has_draft && let Some(tags) = item["tags"].as_array_mut() {
                    tags.push(json!({"text": self.words.draft, "color": "magenta"}));
                }
            }
        }
        json!({"items": items})
    }

    /// A chat's newest messages, read from Feishu now; opening it is reading it.
    fn thread(&self, params: &Value) -> Result<Value> {
        let chat = text(params, "id")?;
        let data = self.lark()?.run(
            &[
                "im",
                "+chat-messages-list",
                "--as",
                "user",
                &format!("--chat-id={chat}"),
                "--page-size",
                THREAD_MOST,
                "--order",
                "desc",
                "--no-reactions",
            ],
            None,
            ASKED_WITHIN,
        )?;
        let mut msgs = lark::messages(&data);
        msgs.sort_by_key(|msg| msg.position);
        // What an agent sent is marked as such; what an agent drafted waits under the chat.
        let (agent_sent, draft) = self.store.as_ref().map_or_else(Default::default, |store| {
            (store.agent_sent(), store.draft(chat))
        });
        for msg in &mut msgs {
            if agent_sent.contains(&msg.id) {
                msg.author = format!("{} · {}", msg.author, self.words.by_agent);
            }
        }
        let mut inbox = self.inbox();
        inbox.absorb(msgs.clone());
        let mut thread = inbox.thread(chat, &msgs);
        let mut shown = self
            .shown_drafts
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if let Some(draft) = draft {
            thread["draft"] = json!(draft);
            shown.insert(chat.to_owned(), draft);
        } else {
            shown.remove(chat);
        }
        drop(shown);
        let changed = msgs
            .last()
            .is_some_and(|newest| inbox.seen(chat, newest.position));
        if changed {
            self.badge(&inbox);
        }
        drop(inbox);
        if changed {
            self.out
                .notify("view/changed", &json!({"view": VIEW, "items": [chat]}));
        }
        Ok(thread)
    }

    /// Tells the count of unread chats. Called with the inbox held, so the request loop and the
    /// sync tell their counts in the order they changed it, and the last one told is right.
    pub fn badge(&self, inbox: &Inbox) {
        self.out.notify(
            "badge",
            &json!({"view": VIEW, "count": inbox.unread_count()}),
        );
    }

    fn action(&self, params: &Value) -> Result<Value> {
        match text(params, "action")? {
            "reply" => self.reply(params),
            // In the calendar: UnifyTerm lists the events again, and so reads them from Feishu.
            "refresh" if params.get("view").and_then(Value::as_str) == Some(calendar::VIEW) => {
                self.calendar.all_stale();
                self.out
                    .notify("view/changed", &json!({"view": calendar::VIEW}));
                Ok(json!({"note": self.words.calendar_read}))
            }
            "refresh" => {
                self.wake();
                Ok(json!({"note": self.words.refreshing}))
            }
            other => bail!("no action {other:?}"),
        }
    }

    /// Sends what the person wrote to the chat they were in when they began, as them.
    fn reply(&self, params: &Value) -> Result<Value> {
        let chat = text(params, "item")?;
        let body = params
            .pointer("/compose/body")
            .and_then(Value::as_str)
            .unwrap_or_default();
        if body.trim().is_empty() {
            bail!("nothing to send");
        }
        self.send(chat, body, self.send_within)?;
        // The person sent their reply: the agent's draft they saw is done with. One the agent
        // wrote after it, which they have not seen, stays.
        let shown = self
            .shown_drafts
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(chat);
        if let Some(store) = &self.store
            && shown.is_some()
            && store.draft(chat) == shown
        {
            store.clear_draft(chat);
        }
        self.out
            .notify("view/changed", &json!({"view": VIEW, "items": [chat]}));
        self.wake();
        Ok(json!({"note": self.words.sent}))
    }

    /// Sends `text` to `chat` as the person, waiting at most `within`; the message's id, when
    /// lark-cli says it.
    pub fn send(&self, chat: &str, text: &str, within: Duration) -> Result<Option<String>> {
        let chat = store::chat_id(chat)?;
        let sent = self.sends.fetch_add(1, Ordering::Relaxed);
        // This run's own: the window's run and the run for tools never give one key twice.
        let key = format!(
            "ut-feishu-{}-{}-{sent}",
            std::process::id(),
            chrono::Utc::now().timestamp_millis()
        );
        // The words go on standard input: `--text` would read a file for a reply starting with @.
        let result = self.lark()?.run(
            &[
                "im",
                "+messages-send",
                "--as",
                "user",
                &format!("--chat-id={chat}"),
                "--text",
                "-",
                "--idempotency-key",
                &key,
            ],
            Some(text),
            within,
        );
        match result {
            Ok(data) => Ok(data
                .get("message_id")
                .and_then(Value::as_str)
                .map(str::to_owned)),
            // Only a refusal says nothing went; a time out or a crash may come after the send.
            Err(error) if error.downcast_ref::<lark::Refused>().is_none() => {
                bail!("{} ({error:#})", self.words.send_unsure)
            }
            Err(error) => Err(error),
        }
    }
}

/// How long a send may take: UnifyTerm 0.11 and later wait a minute for an action, 0.10 waits
/// 10 seconds for everything.
fn send_within(host_version: &str) -> Duration {
    let mut parts = host_version
        .trim()
        .split(['.', '-', '+'])
        .map(|part| part.parse::<u64>().ok());
    let (major, minor) = (parts.next().flatten(), parts.next().flatten());
    match (major, minor) {
        (Some(major), Some(minor)) if (major, minor) >= (0, 11) => ACTION_WITHIN,
        _ => ASKED_WITHIN,
    }
}

fn text<'a>(params: &'a Value, key: &str) -> Result<&'a str> {
    params
        .get(key)
        .and_then(Value::as_str)
        .filter(|text| !text.is_empty())
        .with_context(|| format!("no {key}"))
}

/// The answer to one request: a result, or an error's code and message.
fn answer(
    plugin: Option<&Plugin>,
    method: &str,
    params: &Value,
) -> std::result::Result<Value, (i64, String)> {
    let Some(plugin) = plugin else {
        return Err((INVALID_PARAMS, format!("{method} before initialize")));
    };
    let failed = |error: anyhow::Error| (FAILED, format!("{error:#}"));
    match method {
        "items/list" => Ok(plugin.items(params)),
        "thread/get" => plugin.thread(params).map_err(failed),
        "events/list" => plugin.events(params).map_err(failed),
        "action/run" => plugin.action(params).map_err(failed),
        "tool/call" => Ok(tools::call(plugin, params)),
        "file/get" => Err((FAILED, "this version shows no files".into())),
        "shutdown" => Ok(Value::Null),
        other => Err((METHOD_NOT_FOUND, format!("no method {other}"))),
    }
}

fn main() {
    let out = Arc::new(Out::default());
    let mut plugin: Option<Arc<Plugin>> = None;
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
        let refuse = |id: &Value, code: i64, said: &str| {
            out.line(
                &json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": said}}),
            );
        };
        let Ok(message) = serde_json::from_str::<Value>(line.trim()) else {
            eprintln!(
                "feishu: not a JSON message: {}",
                line.chars().take(120).collect::<String>()
            );
            refuse(&Value::Null, PARSE_ERROR, "not a JSON message");
            continue;
        };
        let Some(id) = message.get("id") else {
            // A notification: UnifyTerm sends none this version needs.
            continue;
        };
        let Some(method) = message.get("method").and_then(Value::as_str) else {
            if message.get("result").is_none() && message.get("error").is_none() {
                refuse(id, INVALID_REQUEST, "a request with no method");
            }
            continue;
        };
        let params = message.get("params").cloned().unwrap_or(Value::Null);
        if method == "initialize" && plugin.is_some() {
            refuse(id, INVALID_REQUEST, "initialize again");
            continue;
        }
        if method == "initialize" {
            if params.get("protocol").and_then(Value::as_u64) != Some(PROTOCOL) {
                eprintln!(
                    "feishu: UnifyTerm speaks protocol {:?}; this plugin {PROTOCOL}",
                    params.get("protocol")
                );
            }
            let greeted = Arc::new(Plugin::greeted(&params, Arc::clone(&out)));
            out.line(&json!({"jsonrpc": "2.0", "id": id, "result": greeted.manifest()}));
            // Only the window's run looks for news: a run for `ut plugin check` ends at once, and
            // one for agents' tools (`ut mcp`) answers its tools and nothing more.
            if greeted.for_window {
                let (wake, woken) = std::sync::mpsc::channel();
                *greeted.wake.lock().unwrap_or_else(PoisonError::into_inner) = Some(wake);
                let syncing = Arc::clone(&greeted);
                std::thread::spawn(move || sync::run(&syncing, &woken));
                if greeted.settings.calendar {
                    greeted.calendar.read_this_week();
                }
            }
            plugin = Some(greeted);
            continue;
        }
        let reply = match answer(plugin.as_deref(), method, &params) {
            Ok(result) => json!({"jsonrpc": "2.0", "id": id, "result": result}),
            Err((code, said)) => {
                json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": said}})
            }
        };
        out.line(&reply);
        if method == "shutdown" {
            break;
        }
    }
    // The sync's thread ends with the process; a lark-cli it waits for ends by itself (a read).
    std::process::exit(0);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_send_may_take_the_wait_the_unifyterm_gives_an_action() {
        assert_eq!(send_within("0.11.0"), ACTION_WITHIN);
        assert_eq!(send_within("0.12.3-dev"), ACTION_WITHIN);
        assert_eq!(send_within("1.0.0"), ACTION_WITHIN);
        assert_eq!(send_within("0.10.0"), ASKED_WITHIN);
        assert_eq!(send_within("test"), ASKED_WITHIN, "unknown: the shorter");
        assert_eq!(send_within(""), ASKED_WITHIN);
        assert!(
            ACTION_WITHIN < Duration::from_mins(1),
            "under UnifyTerm's minute"
        );
    }

    #[test]
    fn settings_have_defaults_and_bounds() {
        assert_eq!(
            Settings::read(&json!({})),
            Settings {
                poll: Duration::from_secs(30),
                chats: 50,
                calendar: true
            }
        );
        assert!(!Settings::read(&json!({"calendar": false})).calendar);
        assert!(
            Settings::read(&json!({"calendar": "no"})).calendar,
            "not a yes or no: the default"
        );
        let odd = Settings::read(&json!({"poll_seconds": 0, "chats": 1000}));
        assert_eq!((odd.poll.as_secs(), odd.chats), (1, CHATS_MOST));
        assert_eq!(
            Settings::read(&json!({"chats": "many"})).chats,
            CHATS_DEFAULT,
            "not a number: the default"
        );
    }

    #[test]
    fn nothing_is_answered_before_the_hello_but_the_refusal() {
        let (code, said) = answer(None, "items/list", &json!({})).expect_err("refused");
        assert_eq!(code, INVALID_PARAMS);
        assert!(said.contains("before initialize"));
    }
}
