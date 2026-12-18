//! Keeping the inbox up to date, on a thread of its own, and telling UnifyTerm what changed.
//!
//! The first round reads the chat list and each chat's newest message. Each round after reads
//! the chat list again (names, new chats) and searches the messages since the round before, all
//! chats in one call, from a few minutes earlier (a message may reach the search a little late;
//! one seen twice is taken once). Then Feishu is asked which newest messages were read.

use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::sync::{Arc, PoisonError};
use std::time::{Duration, Instant};

use anyhow::{Result, bail};
use chrono::{DateTime, Local, TimeDelta};
use serde_json::json;

use crate::inbox::{Arrival, Filter};
use crate::lark::{self, Lark, Msg};
use crate::{Plugin, VIEW};

/// How long a call of a round may take.
const CALL_WITHIN: Duration = Duration::from_secs(30);
/// How many chats' newest messages are read at once in the first round.
const AT_ONCE: usize = 4;
/// How far before the last round a search starts.
const SEARCH_BACK: TimeDelta = TimeDelta::minutes(5);
/// A chat new to the list with a message this much before the last round or later: the message
/// is news (otherwise the chat is an old one that came back into the list).
const NEW_CHAT_SLACK: TimeDelta = TimeDelta::minutes(1);
/// The most message ids asked about in one read-status call.
const READ_MOST: usize = 50;
/// The most pages of search results read in a round.
const SEARCH_PAGES: &str = "3";
/// How long a request waits for the round it started (the web page's run): within UnifyTerm's
/// wait; a round that takes longer goes on, and the next request shows what it read.
const ASKED_WAIT: Duration = Duration::from_secs(6);

/// The rounds of a run with no rounds of its own (the web page's): read when asked.
#[derive(Debug, Default)]
pub struct Asked {
    /// When the last round began (the next searches from a little before it).
    since: Option<DateTime<Local>>,
    /// When a round was last started.
    at: Option<Instant>,
    running: bool,
}

impl Asked {
    /// The next request reads again, whatever the age of the last round (a reply was sent).
    pub fn stale(&mut self) {
        self.at = None;
    }
}

/// Where no rounds run: one round now when the last is a poll old (`now`: whatever its age),
/// waited for up to [`ASKED_WAIT`]; none when one runs already.
pub fn when_asked(plugin: &Arc<Plugin>, now: bool) {
    let since = {
        let mut asked = plugin.asked.lock().unwrap_or_else(PoisonError::into_inner);
        let fresh = asked
            .at
            .is_some_and(|at| at.elapsed() < plugin.settings.poll);
        if asked.running || (fresh && !now) {
            return;
        }
        asked.running = true;
        asked.at = Some(Instant::now());
        asked.since
    };
    let (done, ended) = std::sync::mpsc::channel();
    let reading = Arc::clone(plugin);
    std::thread::spawn(move || {
        let began = Local::now();
        let read = round(&reading, since);
        if let Err(error) = &read {
            eprintln!("feishu: {error:#}");
        }
        let mut asked = reading.asked.lock().unwrap_or_else(PoisonError::into_inner);
        asked.running = false;
        if read.is_ok() {
            asked.since = Some(began);
        }
        drop(asked);
        let _ = done.send(());
    });
    let _ = ended.recv_timeout(ASKED_WAIT);
}

/// Rounds until the plugin ends: one at once, then one each `poll`, or when woken.
pub fn run(plugin: &Plugin, woken: &Receiver<()>) {
    plugin.peer.status(plugin.words.syncing, "waiting");
    let mut since: Option<DateTime<Local>> = None;
    // Drafts an agent writes (in the run `ut mcp` starts): their chats are shown again.
    let mut drafts_seen = std::time::SystemTime::now();
    loop {
        if let Some(store) = &plugin.store {
            let (changed, latest) = store.drafts_changed(drafts_seen);
            drafts_seen = latest;
            if !changed.is_empty() {
                plugin
                    .peer
                    .notify("view/changed", &json!({"view": VIEW, "items": changed}));
            }
        }
        let began = Local::now();
        match round(plugin, since) {
            Ok(()) => {
                since = Some(began);
                let text = format!("{} {}", plugin.words.synced, Local::now().format("%H:%M"));
                plugin.peer.status(&text, "fine");
            }
            Err(error) => {
                let said = format!("{error:#}");
                eprintln!("feishu: {said}");
                plugin.peer.status(&said, "wrong");
            }
        }
        match woken.recv_timeout(plugin.settings.poll) {
            // Refresh pressed many times while a round ran: one round more, not many.
            Ok(()) => while woken.try_recv().is_ok() {},
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
    }
}

/// One round: the first when `since` is none.
fn round(plugin: &Plugin, since: Option<DateTime<Local>>) -> Result<()> {
    let lark = plugin.lark()?;
    if plugin.inbox().me.is_none() {
        let status = lark.auth_status(CALL_WITHIN)?;
        let Some(me) = lark::open_id(&status) else {
            bail!("{}", plugin.words.signed_out)
        };
        plugin.inbox().learned_me(me);
    }
    let page = plugin.settings.chats.to_string();
    let listed = lark.run(
        &[
            "im",
            "+chat-list",
            "--as",
            "user",
            "--types",
            "p2p,group",
            "--sort",
            "active_time",
            "--page-size",
            &page,
        ],
        None,
        CALL_WITHIN,
    )?;
    let chats = lark::chats(&listed);
    let (before, unloaded) = {
        let mut inbox = plugin.inbox();
        let before = snapshot(plugin, &inbox);
        inbox.chats = chats;
        let unloaded: Vec<String> = inbox
            .chats
            .iter()
            .filter(|chat| !inbox.loaded.contains(&chat.id))
            .map(|chat| chat.id.clone())
            .collect();
        (before, unloaded)
    };
    let mut arrivals = Vec::new();
    let mut unread = Vec::new();
    for group in unloaded.chunks(AT_ONCE) {
        let (told, failed) = take_newest(plugin, lark, group, since);
        arrivals.extend(told);
        unread.extend(failed);
        // The first round reads many chats: the list is shown as it fills.
        if since.is_none() && plugin.watches() {
            plugin.peer.notify("view/changed", &json!({"view": VIEW}));
        }
    }
    // A failed search is said after what was found is told (it is not taken in twice: the next
    // round searches from the same time again).
    let mut trouble = None;
    if let Some(since) = since {
        match search(lark, since - SEARCH_BACK) {
            Ok((found, complete)) => {
                let mut inbox = plugin.inbox();
                // A new chat whose newest could not be read, with a message just now: news.
                let recent = (since - NEW_CHAT_SLACK).timestamp_millis();
                for msg in &found {
                    if unread.contains(&msg.chat) && msg.time >= recent {
                        inbox.loaded(&msg.chat);
                    }
                }
                arrivals.extend(inbox.absorb(found));
                drop(inbox);
                if !complete {
                    // More than the search gives in a round: each chat's newest is read instead.
                    eprintln!("feishu: more new messages than a search gives; reading each chat");
                    let all: Vec<String> = plugin
                        .inbox()
                        .chats
                        .iter()
                        .map(|chat| chat.id.clone())
                        .collect();
                    for group in all.chunks(AT_ONCE) {
                        arrivals.extend(take_newest(plugin, lark, group, Some(since)).0);
                    }
                }
            }
            Err(error) => trouble = Some(error),
        }
    }
    let asked = plugin.inbox().unknown_read();
    for ids in asked.chunks(READ_MOST) {
        let joined = ids.join(",");
        match lark.run(
            &[
                "im",
                "+messages-read-status",
                "--as",
                "user",
                "--message-ids",
                &joined,
            ],
            None,
            CALL_WITHIN,
        ) {
            Ok(data) => plugin.inbox().read.extend(lark::read_status(&data)),
            Err(error) => eprintln!("feishu: read status: {error:#}"),
        }
    }
    tell(plugin, &before, &arrivals, since.is_none());
    trouble.map_or(Ok(()), Err)
}

/// What UnifyTerm is shown now, to tell whether a round changed it.
fn snapshot(plugin: &Plugin, inbox: &crate::inbox::Inbox) -> (u32, Vec<serde_json::Value>) {
    (
        inbox.unread_count(),
        inbox.items(Filter::All, None, plugin.words),
    )
}

fn tell(
    plugin: &Plugin,
    before: &(u32, Vec<serde_json::Value>),
    arrivals: &[Arrival],
    first: bool,
) {
    if !plugin.watches() {
        return;
    }
    // Told with the inbox held: see [`Plugin::badge`].
    let inbox = plugin.inbox();
    let now = snapshot(plugin, &inbox);
    for arrival in arrivals {
        plugin.peer.notify(
            "notify",
            &json!({"view": VIEW, "item": arrival.chat, "title": arrival.title, "body": arrival.body}),
        );
    }
    // The first round tells the count even when it is 0, so a count from before a restart goes.
    if first || now.0 != before.0 {
        plugin.badge(&inbox);
    }
    if now.1 != before.1 {
        plugin.peer.notify("view/changed", &json!({"view": VIEW}));
    }
}

/// Reads and takes in the newest message of `chats`: what is news, and the chats that could not
/// be read.
fn take_newest(
    plugin: &Plugin,
    lark: &Lark,
    chats: &[String],
    since: Option<DateTime<Local>>,
) -> (Vec<Arrival>, Vec<String>) {
    let mut arrivals = Vec::new();
    let mut failed = Vec::new();
    for (chat, newest) in newest_of(lark, chats) {
        let mut inbox = plugin.inbox();
        match newest {
            Ok(msgs) => {
                // Between rounds, a chat new to the list with a message just now: that message is news.
                let fresh = since
                    .zip(msgs.iter().map(|msg| msg.time).max())
                    .is_some_and(|(since, time)| {
                        time >= (since - NEW_CHAT_SLACK).timestamp_millis()
                    });
                if fresh {
                    inbox.loaded(&chat);
                }
                arrivals.extend(inbox.absorb(msgs));
                inbox.loaded(&chat);
            }
            Err(error) => {
                eprintln!("feishu: the newest message of {chat}: {error:#}");
                failed.push(chat);
            }
        }
    }
    (arrivals, failed)
}

/// The newest message of each chat (none for an empty chat), all at once.
fn newest_of(lark: &Lark, chats: &[String]) -> Vec<(String, Result<Vec<Msg>>)> {
    std::thread::scope(|scope| {
        let running: Vec<_> = chats
            .iter()
            .map(|chat| {
                scope.spawn(move || {
                    lark.run(
                        &[
                            "im",
                            "+chat-messages-list",
                            "--as",
                            "user",
                            &format!("--chat-id={chat}"),
                            "--page-size",
                            "1",
                            "--order",
                            "desc",
                            "--no-reactions",
                        ],
                        None,
                        CALL_WITHIN,
                    )
                    .map(|data| lark::messages(&data))
                })
            })
            .collect();
        chats
            .iter()
            .zip(running)
            .map(|(chat, handle)| {
                (
                    chat.clone(),
                    handle
                        .join()
                        .unwrap_or_else(|_| Err(anyhow::anyhow!("a reader failed"))),
                )
            })
            .collect()
    })
}

/// The messages of all chats since `from`, and whether that is all of them.
fn search(lark: &Lark, from: DateTime<Local>) -> Result<(Vec<Msg>, bool)> {
    let start = from.format("%Y-%m-%dT%H:%M:%S%:z").to_string();
    let end = (Local::now() + TimeDelta::hours(1))
        .format("%Y-%m-%dT%H:%M:%S%:z")
        .to_string();
    let data = lark.run(
        &[
            "im",
            "+messages-search",
            "--as",
            "user",
            "--query",
            "",
            "--start",
            &start,
            "--end",
            &end,
            "--page-size",
            "50",
            "--page-limit",
            SEARCH_PAGES,
            "--no-reactions",
        ],
        None,
        CALL_WITHIN,
    )?;
    let complete = data.get("has_more").and_then(serde_json::Value::as_bool) != Some(true);
    Ok((lark::messages(&data), complete))
}
