//! UnifyTerm's Feishu plugin: the person's Feishu chats as an inbox view, with a count in the
//! tab row, a line at the window's foot for each new message, and replies (asked first).
//!
//! It speaks UnifyTerm's plugin protocol 1 (`ut-plugin-kit`, shared with this repository's other
//! plugins) and does all its Feishu work through lark-cli, as the signed-in user. New messages are
//! found by asking every `poll_seconds`, not by `lark-cli event consume`: keepane listens on the
//! same Feishu app, and Feishu hands each event to only one of the listeners.

mod calendar;
mod inbox;
mod lark;
mod store;
mod sync;
mod tools;
mod words;

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use anyhow::{Result, bail};
use serde_json::{Value, json};
use ut_plugin_kit::kept::Kept as KeptFile;
pub use ut_plugin_kit::rpc::ASKED_WITHIN;
use ut_plugin_kit::rpc::{self, Hello, Peer, Refusal};

use crate::inbox::{Filter, Inbox, Kept};
use crate::lark::Lark;
use crate::store::Store;
use crate::words::Words;

/// The chats view (the calendar's is [`calendar::VIEW`]).
pub const VIEW: &str = "chats";
/// The messages of a chat shown.
const THREAD_MOST: &str = "30";
/// The settings' defaults and bounds.
const POLL_DEFAULT: u64 = 30;
const CHATS_DEFAULT: u64 = 50;
const CHATS_MOST: u64 = 100;

/// What the settings ask for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Settings {
    pub poll: Duration,
    pub chats: u64,
    /// The calendar view and its tool (`calendar = false`: neither).
    pub calendar: bool,
}

impl Settings {
    fn read(hello: &Hello) -> Self {
        Self {
            poll: Duration::from_secs(hello.number("poll_seconds", POLL_DEFAULT, 1, u64::MAX)),
            chats: hello.number("chats", CHATS_DEFAULT, 1, CHATS_MOST),
            calendar: hello.flag("calendar", true),
        }
    }
}

/// What the plugin works with once greeted.
#[derive(Debug)]
pub struct Plugin {
    /// UnifyTerm: answers, notices (the sync's and the calendar's too), asks.
    pub peer: Peer,
    /// lark-cli, or why there is none.
    pub lark: std::result::Result<Lark, String>,
    pub inbox: Mutex<Inbox>,
    pub words: &'static Words,
    pub settings: Settings,
    /// What it shares with its other run through its folder (drafts); none without a folder.
    pub store: Option<Store>,
    /// How long a send the person asked for may take.
    send_within: Duration,
    /// The draft each chat showed the person when last opened: a reply clears only that one.
    shown_drafts: Mutex<HashMap<String, String>>,
    /// Asks the sync for a round now.
    wake: Mutex<Option<Sender<()>>>,
    sends: AtomicU64,
    /// The calendar's weeks, read in the background.
    calendar: calendar::Weeks,
    /// UnifyTerm reads a message's `format` (0.24): a rich-text message is given as Markdown.
    rich: bool,
    hello: Hello,
    /// Where no rounds run (the web page's run): the round read when asked.
    pub asked: Mutex<sync::Asked>,
}

impl Plugin {
    fn greeted(hello: &Hello, peer: Peer) -> Self {
        // UnifyTerm's `locale` (the system's, from 0.11); the settings' `locale` over it.
        let words = Words::for_locale(&hello.locale);
        let folder = hello.data_dir.as_deref();
        let kept_file: Option<KeptFile<Kept>> =
            folder.map(|dir| KeptFile::new(Some(dir.join("state.json"))));
        let kept = kept_file.as_ref().map(KeptFile::get).unwrap_or_default();
        let lark = Lark::from_setting(hello.settings.get("lark_cli"))
            .map_err(|error| format!("{error:#}"));
        let read = Settings::read(hello);
        Self {
            calendar: calendar::Weeks::new(
                lark.clone(),
                peer.clone(),
                words,
                read.poll,
                !hello.reads_when_asked(),
            ),
            peer,
            lark,
            inbox: Mutex::new(Inbox {
                kept,
                kept_file,
                ..Inbox::default()
            }),
            words,
            settings: read,
            store: folder.map(Store::new),
            send_within: hello.action_within(),
            shown_drafts: Mutex::new(HashMap::new()),
            wake: Mutex::new(None),
            sends: AtomicU64::new(0),
            rich: hello.host_at_least(0, 24),
            hello: hello.clone(),
            asked: Mutex::new(sync::Asked::default()),
        }
    }

    /// The window's run reads in rounds and tells the window; every other run (agents, the web
    /// page) reads when asked and tells nothing.
    pub fn watches(&self) -> bool {
        !self.hello.reads_when_asked()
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

    fn manifest_of(&self) -> Value {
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
            "protocol": rpc::PROTOCOL,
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
        let mut items = {
            let mut inbox = self.inbox();
            // A chat read in another run (the window, the web page) is read here too.
            if self.hello.person_acts() {
                inbox.reload_kept();
            }
            inbox.items(filter, query, self.words)
        };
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
        let chat = rpc::text(params, "id")?;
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
        let mut thread = inbox.thread(chat, &msgs, self.rich, self.words.image);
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
        if changed && self.watches() {
            self.peer.changed(VIEW, Some(&[chat.to_owned()]));
        }
        Ok(thread)
    }

    /// Tells the count of unread chats. Called with the inbox held, so the request loop and the
    /// sync tell their counts in the order they changed it, and the last one told is right.
    pub fn badge(&self, inbox: &Inbox) {
        if !self.watches() {
            return;
        }
        self.peer.notify(
            "badge",
            &json!({"view": VIEW, "count": inbox.unread_count()}),
        );
    }

    fn action(self: &Arc<Self>, params: &Value) -> Result<Value> {
        match rpc::text(params, "action")? {
            "reply" => self.reply(params),
            // In the calendar: UnifyTerm lists the events again, and so reads them from Feishu.
            "refresh" if params.get("view").and_then(Value::as_str) == Some(calendar::VIEW) => {
                self.calendar.all_stale();
                if self.watches() {
                    self.peer.changed(calendar::VIEW, None);
                }
                Ok(json!({"note": self.words.calendar_read}))
            }
            "refresh" if self.watches() => {
                self.wake();
                Ok(json!({"note": self.words.refreshing}))
            }
            // No rounds here: one read now, whatever the age of the last.
            "refresh" => {
                sync::when_asked(self, true);
                Ok(json!({"note": self.words.refreshing}))
            }
            other => bail!("no action {other:?}"),
        }
    }

    /// Sends what the person wrote to the chat they were in when they began, as them.
    fn reply(&self, params: &Value) -> Result<Value> {
        let chat = rpc::text(params, "item")?;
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
        if self.watches() {
            self.peer.changed(VIEW, Some(&[chat.to_owned()]));
            self.wake();
        } else {
            self.asked
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .stale();
        }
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

/// The plugin as the protocol's loop holds it: shared with the threads that read.
struct Shared(Arc<Plugin>);

impl rpc::Plugin for Shared {
    fn manifest(&self) -> Value {
        self.0.manifest_of()
    }

    fn answer(&self, method: &str, params: &Value) -> std::result::Result<Value, Refusal> {
        let plugin = &self.0;
        // The web page's run has no rounds: the chats are read when asked, at most once a poll.
        if method == "items/list" && plugin.hello.person_acts() && !plugin.watches() {
            sync::when_asked(plugin, false);
        }
        match method {
            "items/list" => Ok(plugin.items(params)),
            "thread/get" => Ok(plugin.thread(params)?),
            "events/list" => Ok(plugin.events(params)?),
            "action/run" => Ok(plugin.action(params)?),
            "tool/call" => Ok(tools::call(plugin, params)),
            "file/get" => Err(Refusal::new(rpc::FAILED, "this version shows no files")),
            other => Err(Refusal::no_method(other)),
        }
    }

    /// For the web page: no event connection and no rounds (the chats read when asked), the
    /// read marks shared, nothing told.
    fn knows_web(&self) -> bool {
        true
    }

    /// Only the window's run looks for news: a run for `ut plugin check` ends at once, and one for
    /// agents' tools (`ut mcp`) answers its tools and nothing more.
    fn start(self: Arc<Self>) {
        let plugin = &self.0;
        let (wake, woken) = std::sync::mpsc::channel();
        *plugin.wake.lock().unwrap_or_else(PoisonError::into_inner) = Some(wake);
        let syncing = Arc::clone(plugin);
        std::thread::spawn(move || sync::run(&syncing, &woken));
        if plugin.settings.calendar {
            plugin.calendar.read_this_week();
        }
    }
}

fn main() {
    // The sync's thread ends with the process; a lark-cli it waits for ends by itself (a read).
    rpc::serve("feishu", |hello, peer| {
        Shared(Arc::new(Plugin::greeted(hello, peer)))
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settings(given: &Value) -> Settings {
        Settings::read(&Hello::read(&json!({"settings": given})))
    }

    #[test]
    fn settings_have_defaults_and_bounds() {
        assert_eq!(
            settings(&json!({})),
            Settings {
                poll: Duration::from_secs(30),
                chats: 50,
                calendar: true
            }
        );
        assert!(!settings(&json!({"calendar": false})).calendar);
        assert!(
            settings(&json!({"calendar": "no"})).calendar,
            "not a yes or no: the default"
        );
        let odd = settings(&json!({"poll_seconds": 0, "chats": 1000}));
        assert_eq!((odd.poll.as_secs(), odd.chats), (1, CHATS_MOST));
        assert_eq!(
            settings(&json!({"chats": "many"})).chats,
            CHATS_DEFAULT,
            "not a number: the default"
        );
    }
}
