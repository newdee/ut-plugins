//! A made-up Telegram account for the tests, behind the same [`Telegram`] as grammers: used only
//! when the plugin is started with the argument `--made-up-account` (a test's run; UnifyTerm
//! starts it with none), never otherwise. The account is the
//! file `fake-world.json` beside the plugin's folder (each test has its own folder), JSON read
//! again at each call (a test changes it between calls); what the plugin does to it is written, a
//! line of JSON each, to `fake-world.json.calls`; lines a test adds to `fake-world.json.arrivals`
//! come as new messages.

use std::collections::HashMap;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use anyhow::{Context as _, Result, bail};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::client::{
    Arrival, Chat, Kind, Me, Media, Msg, NoDownload, NotSent, OtherKind, Refused, SignedIn,
    Telegram, Told, Unreached, file_name,
};

/// The argument that turns the made-up account on.
pub const SWITCH: &str = "--made-up-account";
/// The made-up account's file, beside the plugin's folder.
const WORLD: &str = "fake-world.json";
/// What the made-up session is kept as.
const SESSION: &str = "made-up-session:";
/// How often arrivals are looked for.
const ARRIVALS_EVERY: Duration = Duration::from_millis(50);

#[derive(Deserialize, Default)]
#[serde(default)]
struct World {
    name: String,
    phone: String,
    code: String,
    /// The cloud password; none: the account has none.
    password: Option<String>,
    hint: String,
    chats: Vec<FakeChat>,
    /// Calls refused, by name, with what Telegram says.
    refuse: std::collections::BTreeMap<String, String>,
    /// Calls whose connection is lost (after the call may have been done), by name.
    lose: std::collections::BTreeMap<String, String>,
    /// Calls Telegram does not answer in time, by name, with the seconds waited.
    unanswered: std::collections::BTreeMap<String, u64>,
    /// Calls that take this long, by name, in milliseconds.
    slow: std::collections::BTreeMap<String, u64>,
}

#[allow(clippy::struct_excessive_bools)]
#[derive(Deserialize, Default, Clone)]
#[serde(default)]
struct FakeChat {
    id: i64,
    title: String,
    kind: String,
    unread: u32,
    marked_unread: bool,
    muted: bool,
    pinned: bool,
    archived: bool,
    messages: Vec<FakeMsg>,
}

#[derive(Deserialize, Default, Clone)]
#[serde(default)]
struct FakeMsg {
    id: i32,
    author: String,
    mine: bool,
    time: i64,
    text: String,
    media: Option<Value>,
    reply_to: Option<i32>,
}

#[derive(Default)]
struct Held {
    /// Each connection's number: a watch of an earlier one ends.
    generation: u64,
    connected: Option<i32>,
    kept: Option<String>,
    code_asked: bool,
    password_asked: bool,
    signed_in: bool,
    /// Messages sent or arrived in this run, by chat.
    added: Vec<FakeMsg>,
    added_to: Vec<i64>,
    /// The arrivals there when this connection was made: not news (grammers keeps the updates
    /// from the connection on, until they are watched).
    arrivals_before: usize,
    /// Unread counts changed in this run (an arrival adds one, marking read clears), by chat.
    unread: HashMap<i64, u32>,
}

pub struct Fake {
    world: PathBuf,
    held: Arc<Mutex<Held>>,
}

/// A call written down, a line each.
fn log_to(path: &Path, call: &Value) {
    if let Ok(mut file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
    {
        let _ = writeln!(file, "{call}");
    }
}

/// The lines of a file of arrivals (none when there is no file).
fn lines_in(path: &Path) -> usize {
    std::fs::read_to_string(path)
        .map(|text| {
            text.split_inclusive('\n')
                .filter(|line| line.ends_with('\n') && !line.trim().is_empty())
                .count()
        })
        .unwrap_or_default()
}

fn read_world(path: &Path) -> Result<World> {
    let text = std::fs::read_to_string(path).context("the made-up account's file")?;
    Ok(serde_json::from_str(&text)?)
}

/// A chat's unread count as the made-up account's file gives it.
fn world_unread(path: &Path, chat: i64) -> u32 {
    read_world(path)
        .ok()
        .and_then(|world| world.chats.into_iter().find(|one| one.id == chat))
        .map_or(0, |one| one.unread)
}

fn guard<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(suffix);
    PathBuf::from(name)
}

fn kind_of(word: &str) -> Kind {
    match word {
        "bot" => Kind::Bot,
        "saved" => Kind::Saved,
        "group" => Kind::Group,
        "channel" => Kind::Channel,
        _ => Kind::Person,
    }
}

fn media_of(value: &Value) -> Option<Media> {
    let number = |key: &str| value.get(key).and_then(Value::as_u64).unwrap_or_default();
    Some(match value.get("kind").and_then(Value::as_str)? {
        "photo" => Media::Photo {
            bytes: number("bytes"),
        },
        "file" => Media::File {
            name: value
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned(),
            bytes: number("bytes"),
        },
        "voice" => Media::Voice {
            seconds: number("seconds"),
            bytes: number("bytes"),
        },
        "video" => Media::Video {
            seconds: number("seconds"),
            bytes: number("bytes"),
        },
        "sticker" => Media::Sticker {
            emoji: value
                .get("emoji")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned(),
        },
        "contact" => Media::Other(OtherKind::Contact),
        "poll" => Media::Other(OtherKind::Poll),
        "place" => Media::Other(OtherKind::Place),
        "dice" => Media::Other(OtherKind::Dice),
        _ => Media::Other(OtherKind::Unknown),
    })
}

impl Fake {
    /// The made-up account, when the plugin was started with [`SWITCH`] and has a folder.
    pub fn from_args(folder: Option<&Path>) -> Option<Self> {
        if !std::env::args_os()
            .skip(1)
            .any(|argument| argument == SWITCH)
        {
            return None;
        }
        let world = folder?.parent()?.join(WORLD);
        Some(Self {
            world,
            held: Arc::new(Mutex::new(Held::default())),
        })
    }

    fn read(&self) -> Result<World> {
        read_world(&self.world)
    }

    fn log(&self, call: &Value) {
        log_to(&with_suffix(&self.world, ".calls"), call);
    }

    /// The world, after a call's wait and refusal.
    fn called(&self, name: &str) -> Result<World> {
        let world = self.read()?;
        if let Some(millis) = world.slow.get(name) {
            std::thread::sleep(Duration::from_millis(*millis));
        }
        if let Some(why) = world.refuse.get(name) {
            if name == "send" {
                return Err(NotSent(format!("rpc error 420: {why}")).into());
            }
            bail!("rpc error 400: {why}");
        }
        if let Some(seconds) = world.unanswered.get(name) {
            return Err(Unreached::NoAnswer { seconds: *seconds }.into());
        }
        if let Some(why) = world.lose.get(name) {
            return Err(Unreached::Failed(format!("connection lost: {why}")).into());
        }
        Ok(world)
    }

    fn signed_in(&self) -> Result<World> {
        if !guard(&self.held).signed_in {
            bail!("rpc error 401: AUTH_KEY_UNREGISTERED");
        }
        self.read()
    }

    fn msgs_of(&self, world: &World, chat: i64) -> Vec<FakeMsg> {
        let held = guard(&self.held);
        let mut msgs: Vec<FakeMsg> = world
            .chats
            .iter()
            .find(|one| one.id == chat)
            .map(|one| one.messages.clone())
            .unwrap_or_default();
        msgs.extend(
            held.added
                .iter()
                .zip(&held.added_to)
                .filter(|(_, to)| **to == chat)
                .map(|(msg, _)| msg.clone()),
        );
        msgs
    }

    fn msg(raw: &FakeMsg, chat: i64, all: &[FakeMsg]) -> Msg {
        Msg {
            id: raw.id,
            chat,
            author: if raw.mine {
                String::new()
            } else {
                raw.author.clone()
            },
            mine: raw.mine,
            time: raw.time,
            text: raw.text.clone(),
            media: raw.media.as_ref().and_then(media_of),
            quoted: raw.reply_to.and_then(|id| {
                all.iter()
                    .find(|other| other.id == id)
                    .map(|other| other.text.clone())
            }),
        }
    }

    fn add(&self, chat: i64, msg: FakeMsg) {
        let mut held = guard(&self.held);
        held.added.push(msg);
        held.added_to.push(chat);
    }

    fn me_of(world: &World) -> Me {
        Me {
            name: world.name.clone(),
        }
    }
}

impl Telegram for Fake {
    fn connect(&self, api_id: i32, kept: Option<&str>) -> Result<()> {
        self.called("connect")?;
        self.log(&json!({"call": "connect", "api_id": api_id, "kept": kept.is_some()}));
        if kept.is_some_and(|kept| !kept.starts_with(SESSION)) {
            return Err(Refused::SessionUnreadable.into());
        }
        let mut held = guard(&self.held);
        *held = Held {
            generation: held.generation + 1,
            arrivals_before: lines_in(&with_suffix(&self.world, ".arrivals")),
            connected: Some(api_id),
            kept: kept.map(str::to_owned),
            ..Held::default()
        };
        Ok(())
    }

    fn me(&self) -> Result<Option<Me>> {
        let world = self.called("me")?;
        let mut held = guard(&self.held);
        if held.connected.is_none() {
            bail!("not connected to Telegram");
        }
        let resumed = held.kept.as_deref() == Some(&format!("{SESSION}{}", world.phone));
        if resumed && !world.refuse.contains_key("session") {
            held.signed_in = true;
        }
        Ok(held.signed_in.then(|| Self::me_of(&world)))
    }

    fn request_code(&self, phone: &str, api_hash: &str) -> Result<()> {
        self.called("request_code")?;
        self.log(&json!({"call": "request_code", "phone": phone, "api_hash": api_hash}));
        let mut held = guard(&self.held);
        held.code_asked = true;
        held.password_asked = false;
        Ok(())
    }

    fn sign_in(&self, code: &str) -> Result<SignedIn> {
        let world = self.called("sign_in")?;
        self.log(&json!({"call": "sign_in"}));
        let mut held = guard(&self.held);
        if !held.code_asked {
            return Err(Refused::NoCodeAsked.into());
        }
        if code.trim() != world.code {
            return Err(Refused::WrongCode.into());
        }
        held.code_asked = false;
        if world.password.is_some() {
            held.password_asked = true;
            return Ok(SignedIn::Password { hint: world.hint });
        }
        held.signed_in = true;
        Ok(SignedIn::Me(Self::me_of(&world)))
    }

    fn password(&self, password: &str) -> Result<Me> {
        let world = self.called("password")?;
        self.log(&json!({"call": "password"}));
        let mut held = guard(&self.held);
        if !held.password_asked {
            return Err(Refused::NoCodeAsked.into());
        }
        if world.password.as_deref() != Some(password) {
            return Err(Refused::WrongPassword.into());
        }
        held.password_asked = false;
        held.signed_in = true;
        Ok(Self::me_of(&world))
    }

    fn kept(&self) -> Result<String> {
        let world = self.read()?;
        let held = guard(&self.held);
        Ok(if held.signed_in {
            format!("{SESSION}{}", world.phone)
        } else {
            format!("{SESSION}none")
        })
    }

    fn sign_out(&self) -> Result<()> {
        self.called("sign_out")?;
        self.log(&json!({"call": "sign_out"}));
        guard(&self.held).signed_in = false;
        Ok(())
    }

    fn chats(&self, most: usize) -> Result<Vec<Chat>> {
        self.called("chats")?;
        let world = self.signed_in()?;
        let unread = guard(&self.held).unread.clone();
        Ok(world
            .chats
            .iter()
            .take(most)
            .map(|one| {
                let msgs = self.msgs_of(&world, one.id);
                Chat {
                    id: one.id,
                    title: one.title.clone(),
                    kind: kind_of(&one.kind),
                    unread: unread.get(&one.id).copied().unwrap_or(one.unread),
                    marked_unread: one.marked_unread,
                    muted: one.muted,
                    pinned: one.pinned,
                    archived: one.archived,
                    last: msgs.last().map(|raw| Self::msg(raw, one.id, &msgs)),
                }
            })
            .collect())
    }

    fn messages(&self, chat: i64, count: usize) -> Result<Vec<Msg>> {
        self.called("messages")?;
        let world = self.signed_in()?;
        if !world.chats.iter().any(|one| one.id == chat) {
            bail!("the chat {chat} is not in the chats read");
        }
        let msgs = self.msgs_of(&world, chat);
        let from = msgs.len().saturating_sub(count);
        Ok(msgs[from..]
            .iter()
            .map(|raw| Self::msg(raw, chat, &msgs))
            .collect())
    }

    fn send(&self, chat: i64, text: &str, reply_to: Option<i32>) -> Result<()> {
        self.called("send")?;
        let world = self.signed_in()?;
        if !world.chats.iter().any(|one| one.id == chat) {
            bail!("the chat {chat} is not in the chats read");
        }
        self.log(&json!({"call": "send", "chat": chat, "text": text, "reply_to": reply_to}));
        let next = self
            .msgs_of(&world, chat)
            .iter()
            .map(|msg| msg.id)
            .max()
            .unwrap_or_default()
            + 1;
        self.add(
            chat,
            FakeMsg {
                id: next,
                mine: true,
                time: chrono::Utc::now().timestamp_millis(),
                text: text.to_owned(),
                reply_to,
                ..FakeMsg::default()
            },
        );
        Ok(())
    }

    fn mark_read(&self, chat: i64) -> Result<()> {
        self.called("mark_read")?;
        self.signed_in()?;
        self.log(&json!({"call": "mark_read", "chat": chat}));
        guard(&self.held).unread.insert(chat, 0);
        Ok(())
    }

    fn download(&self, chat: i64, message: i32, folder: &Path, most: u64) -> Result<PathBuf> {
        self.called("download")?;
        let world = self.signed_in()?;
        let msgs = self.msgs_of(&world, chat);
        let raw = msgs
            .iter()
            .find(|msg| msg.id == message)
            .ok_or(NoDownload::NoMessage(message))?;
        let media = raw
            .media
            .as_ref()
            .and_then(media_of)
            .ok_or(NoDownload::NoMedia)?;
        let bytes = media.bytes().ok_or(NoDownload::NoMedia)?;
        if bytes > most {
            return Err(NoDownload::TooBig { bytes, most }.into());
        }
        std::fs::create_dir_all(folder)?;
        let path = folder.join(format!("{chat}-{message}-{}", file_name(&media, message)));
        std::fs::write(&path, format!("made-up content of message {message}"))?;
        self.log(&json!({"call": "download", "chat": chat, "message": message}));
        Ok(path)
    }

    fn watch(&self, told: Told) -> Result<()> {
        let arrivals = with_suffix(&self.world, ".arrivals");
        let held = Arc::clone(&self.held);
        let generation = guard(&held).generation;
        let mut seen = guard(&held).arrivals_before;
        self.log(&json!({"call": "watch", "from": seen}));
        let path_of_world = self.world.clone();
        let calls = with_suffix(&self.world, ".calls");
        std::thread::spawn(move || {
            loop {
                std::thread::sleep(ARRIVALS_EVERY);
                if guard(&held).generation != generation {
                    return;
                }
                let Ok(text) = std::fs::read_to_string(&arrivals) else {
                    continue;
                };
                // Only whole lines: a line being written is read the next time.
                let lines: Vec<&str> = text
                    .split_inclusive('\n')
                    .filter(|line| line.ends_with('\n') && !line.trim().is_empty())
                    .collect();
                for line in lines.iter().skip(seen) {
                    let Ok(value) = serde_json::from_str::<Value>(line) else {
                        continue;
                    };
                    let text = |key: &str| {
                        value
                            .get(key)
                            .and_then(Value::as_str)
                            .unwrap_or_default()
                            .to_owned()
                    };
                    let arrival = Arrival {
                        chat: value
                            .get("chat")
                            .and_then(Value::as_i64)
                            .unwrap_or_default(),
                        mine: value
                            .get("mine")
                            .and_then(Value::as_bool)
                            .unwrap_or_default(),
                        author: text("author"),
                        text: text("text"),
                    };
                    let id = value
                        .get("id")
                        .and_then(Value::as_i64)
                        .and_then(|id| i32::try_from(id).ok())
                        .unwrap_or_default();
                    {
                        let mut held = guard(&held);
                        held.added.push(FakeMsg {
                            id,
                            author: arrival.author.clone(),
                            mine: arrival.mine,
                            time: chrono::Utc::now().timestamp_millis(),
                            text: arrival.text.clone(),
                            ..FakeMsg::default()
                        });
                        held.added_to.push(arrival.chat);
                        log_to(&calls, &json!({"call": "arrival", "chat": arrival.chat}));
                        if !arrival.mine {
                            let before = world_unread(&path_of_world, arrival.chat);
                            *held.unread.entry(arrival.chat).or_insert(before) += 1;
                        }
                    }
                    told(arrival);
                }
                seen = lines.len();
            }
        });
        Ok(())
    }
}
