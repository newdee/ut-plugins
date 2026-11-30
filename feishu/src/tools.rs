//! The plugin's tools for agents (UnifyTerm 0.11 `tool/call`, given through `ut mcp`).
//!
//! - `recent_chats`, `read_chat`, `calendar_events`: only read (`calendar_events` not when the
//!   settings say `calendar = false`).
//! - `draft_reply`: writes a draft the person sees under the chat and sends, or not.
//! - `send_reply`: sends as the person. It says `sends: true` and neither reads only nor drafts,
//!   so UnifyTerm gives it to agents only when the person allows it (`agents = "send"`, 0.12);
//!   UnifyTerm 0.11 and before never give it.
//!
//! UnifyTerm waits 10 seconds for a tool: what a tool asks lark-cli ends within 8.

use std::time::{Duration, Instant};

use anyhow::{Context as _, Result, bail};
use chrono::TimeZone as _;
use serde_json::{Value, json};

use crate::store::{Store, chat_id};
use crate::{ASKED_WITHIN, Plugin};
use crate::{calendar, lark};

/// The most chats `recent_chats` lists, and messages `read_chat` reads (lark-cli's page sizes).
const CHATS_MOST: u64 = 100;
const MESSAGES_MOST: u64 = 50;
const MESSAGES_DEFAULT: u64 = 20;
/// The longest text a draft or a send takes, in characters.
const TEXT_MOST: usize = 10_000;
/// The least time worth asking lark-cli who the person is in.
const ASK_LEAST: Duration = Duration::from_secs(1);

/// The days `calendar_events` covers when not told.
const DAYS_DEFAULT: u64 = 7;

/// The tools, as the manifest offers them; `calendar_events` with the calendar on.
pub fn offered(calendar: bool) -> Value {
    let chat =
        json!({"type": "string", "description": "The chat's id (oc_…), as recent_chats gives it"});
    let text = json!({"type": "string", "description": "The words, plain text"});
    let mut tools = json!([
        {"name": "recent_chats", "title": "List the person's recent Feishu chats (id, name, kind), most recently active first",
         "readOnly": true,
         "inputSchema": {"type": "object", "properties": {
             "limit": {"type": "integer", "minimum": 1, "maximum": CHATS_MOST, "description": "How many (default 20)"}}}},
        {"name": "read_chat", "title": "Read the newest messages of one Feishu chat, oldest first",
         "readOnly": true,
         "inputSchema": {"type": "object", "required": ["chat"], "properties": {
             "chat": chat,
             "count": {"type": "integer", "minimum": 1, "maximum": MESSAGES_MOST, "description": "How many (default 20)"}}}},
        {"name": "draft_reply", "title": "Write a draft reply in a Feishu chat; the person sees it under the chat and sends it, or not",
         "draft": true,
         "inputSchema": {"type": "object", "required": ["chat", "text"], "properties": {"chat": chat, "text": text}}},
        {"name": "send_reply", "title": "Send a reply in a Feishu chat as the person (only when the person allows agents to send)",
         "sends": true,
         "inputSchema": {"type": "object", "required": ["chat", "text"], "properties": {"chat": chat, "text": text}}}
    ]);
    if calendar && let Some(list) = tools.as_array_mut() {
        list.push(json!(
            {"name": "calendar_events", "title": "List the events of the person's Feishu calendar, earliest first, with their answer to each",
             "readOnly": true,
             "inputSchema": {"type": "object", "properties": {
                 "from": {"type": "string", "description": "The first day, YYYY-MM-DD, in the person's time zone (default today)"},
                 "days": {"type": "integer", "minimum": 1, "maximum": calendar::DAYS_MOST,
                          "description": "How many days (default 7)"}}}}
        ));
    }
    tools
}

/// The answer to `tool/call`, as an MCP tool's: what went wrong is an answer too (`isError`).
pub fn call(plugin: &Plugin, params: &Value) -> Value {
    let name = params
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let empty = json!({});
    let arguments = params
        .get("arguments")
        .filter(|value| value.is_object())
        .unwrap_or(&empty);
    let done = match name {
        "recent_chats" => recent_chats(plugin, arguments),
        "read_chat" => read_chat(plugin, arguments),
        "draft_reply" => draft_reply(plugin, arguments),
        "send_reply" => send_reply(plugin, arguments),
        "calendar_events" if plugin.settings.calendar => calendar_events(plugin, arguments),
        other => Err(anyhow::anyhow!("no tool {other:?}")),
    };
    match done {
        Ok(text) => json!({"content": [{"type": "text", "text": text}], "isError": false}),
        Err(error) => {
            json!({"content": [{"type": "text", "text": format!("{error:#}")}], "isError": true})
        }
    }
}

fn number(arguments: &Value, key: &str, default: u64, most: u64) -> u64 {
    arguments
        .get(key)
        .and_then(Value::as_u64)
        .unwrap_or(default)
        .clamp(1, most)
}

fn chat_of(arguments: &Value) -> Result<&str> {
    chat_id(
        arguments
            .get("chat")
            .and_then(Value::as_str)
            .context("no chat")?,
    )
}

fn text_of(arguments: &Value) -> Result<&str> {
    let text = arguments
        .get("text")
        .and_then(Value::as_str)
        .unwrap_or_default();
    if text.trim().is_empty() {
        bail!("no text");
    }
    if text.chars().count() > TEXT_MOST {
        bail!("the text is longer than {TEXT_MOST} characters");
    }
    Ok(text)
}

fn store(plugin: &Plugin) -> Result<&Store> {
    plugin
        .store
        .as_ref()
        .context("UnifyTerm gave the plugin no folder")
}

fn recent_chats(plugin: &Plugin, arguments: &Value) -> Result<String> {
    let page = number(arguments, "limit", 20, CHATS_MOST).to_string();
    let data = plugin.lark()?.run(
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
        ASKED_WITHIN,
    )?;
    let chats = lark::chats(&data);
    if chats.is_empty() {
        return Ok("No chats.".into());
    }
    let lines: Vec<String> = chats
        .iter()
        .map(|chat| {
            let kind = match (chat.group, chat.bot) {
                (true, _) => "group",
                (false, true) => "bot",
                (false, false) => "direct",
            };
            let external = if chat.external { ", external" } else { "" };
            format!("{}\t{}\t({kind}{external})", chat.id, chat.name)
        })
        .collect();
    Ok(lines.join("\n"))
}

fn read_chat(plugin: &Plugin, arguments: &Value) -> Result<String> {
    // Both lark-cli calls (the messages, and who the person is when not known) end by one time.
    let until = Instant::now() + ASKED_WITHIN;
    let chat = chat_of(arguments)?;
    let count = number(arguments, "count", MESSAGES_DEFAULT, MESSAGES_MOST).to_string();
    let data = plugin.lark()?.run(
        &[
            "im",
            "+chat-messages-list",
            "--as",
            "user",
            &format!("--chat-id={chat}"),
            "--page-size",
            &count,
            "--order",
            "desc",
            "--no-reactions",
        ],
        None,
        ASKED_WITHIN,
    )?;
    let mut msgs = lark::messages(&data);
    msgs.sort_by_key(|msg| msg.position);
    if msgs.is_empty() {
        return Ok("No messages.".into());
    }
    let me = me(plugin, until);
    let lines: Vec<String> = msgs
        .iter()
        .map(|msg| {
            let when = chrono::DateTime::from_timestamp_millis(msg.time)
                .filter(|_| msg.time > 0)
                .map_or_else(
                    || "?".to_owned(),
                    |time| {
                        time.with_timezone(&chrono::Local)
                            .format("%Y-%m-%d %H:%M")
                            .to_string()
                    },
                );
            let who = if me.as_deref() == Some(msg.author_id.as_str()) {
                "me".to_owned()
            } else {
                msg.author.clone()
            };
            // A message's further lines are set in: none of them reads as a message of its own
            // (a line "[time] me (om_…): …" written by someone else).
            let text = msg.text.replace('\n', "\n    ");
            format!("[{when}] {who} ({}): {text}", msg.id)
        })
        .collect();
    Ok(lines.join("\n"))
}

/// The person's open_id: known to the window's run (and kept in the folder for this one), or
/// asked of lark-cli in what is left of the time until `until`; none when there is too little.
fn me(plugin: &Plugin, until: Instant) -> Option<String> {
    let known = {
        let inbox = plugin.inbox();
        inbox.me.clone().or_else(|| inbox.kept.me.clone())
    };
    if known.is_some() {
        return known;
    }
    let left = until.saturating_duration_since(Instant::now());
    if left < ASK_LEAST {
        return None;
    }
    let me = plugin
        .lark()
        .ok()?
        .auth_status(left)
        .ok()
        .and_then(|status| lark::open_id(&status))?;
    plugin.inbox().me = Some(me.clone());
    Some(me)
}
fn draft_reply(plugin: &Plugin, arguments: &Value) -> Result<String> {
    let chat = chat_of(arguments)?;
    let text = text_of(arguments)?;
    store(plugin)?.set_draft(chat, text)?;
    Ok(format!(
        "Draft kept for {chat}. It is not sent: the person sees it under the chat in UnifyTerm and sends it, or not."
    ))
}

fn calendar_events(plugin: &Plugin, arguments: &Value) -> Result<String> {
    let first = match arguments.get("from") {
        None | Some(Value::Null) => chrono::Local::now().date_naive(),
        Some(Value::String(day)) => chrono::NaiveDate::parse_from_str(day.trim(), "%Y-%m-%d")
            .with_context(|| format!("from is not a day YYYY-MM-DD: {day:?}"))?,
        Some(other) => bail!("from is not a day YYYY-MM-DD: {other}"),
    };
    let days = number(
        arguments,
        "days",
        DAYS_DEFAULT,
        calendar::DAYS_MOST.unsigned_abs(),
    );
    let midnight = |day: chrono::NaiveDate| {
        day.and_hms_opt(0, 0, 0)
            .and_then(|time| chrono::Local.from_local_datetime(&time).earliest())
            .map(|time| time.timestamp_millis())
            .context("no such day here")
    };
    let after = first
        .checked_add_days(chrono::Days::new(days))
        .context("too far")?;
    let (from, to) = (midnight(first)?, midnight(after)?);
    let events = calendar::read(plugin.lark()?, from, to, plugin.words, ASKED_WITHIN)?;
    if events.is_empty() {
        return Ok(format!("No events from {first} for {days} day(s)."));
    }
    let at = |millis: i64, format: &str| {
        chrono::DateTime::from_timestamp_millis(millis).map_or_else(
            || "?".to_owned(),
            |time| {
                time.with_timezone(&chrono::Local)
                    .format(format)
                    .to_string()
            },
        )
    };
    let lines: Vec<String> = events
        .iter()
        .map(|event| {
            let when = if event.all_day {
                format!("{} all day", at(event.start, "%Y-%m-%d"))
            } else {
                format!(
                    "{}–{}",
                    at(event.start, "%Y-%m-%d %H:%M"),
                    at(event.end, "%H:%M")
                )
            };
            let place = if event.place.is_empty() {
                String::new()
            } else {
                format!(" @ {}", event.place.replace(['\r', '\n'], " "))
            };
            let organizer = if event.organizer.is_empty() {
                String::new()
            } else {
                format!(", by {}", event.organizer)
            };
            // The title on one line: none of it reads as an event of its own.
            let title = event.title.replace(['\r', '\n'], " ");
            format!(
                "{when}  {title}{place}  [{}{organizer}] ({})",
                event.status, event.id
            )
        })
        .collect();
    Ok(lines.join("\n"))
}

fn send_reply(plugin: &Plugin, arguments: &Value) -> Result<String> {
    let chat = chat_of(arguments)?;
    let text = text_of(arguments)?;
    let id = plugin.send(chat, text, ASKED_WITHIN)?;
    if let Ok(store) = store(plugin) {
        // The agent sent its reply: a draft it wrote for this chat is done with.
        store.clear_draft(chat);
        if let Some(id) = id.as_deref()
            && let Err(error) = store.sent_by_agent(id)
        {
            eprintln!("feishu: {error:#}");
        }
    }
    Ok(match id {
        Some(id) => format!("Sent to {chat} as the person: message {id}."),
        None => format!("Sent to {chat} as the person."),
    })
}
