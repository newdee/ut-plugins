//! UnifyTerm's Telegram plugin: the person's own account (not a bot). A view `chats` (the chats,
//! opening on the unread ones, and each chat's messages, with replies the person writes and sends), a view
//! `account` (signing in with a code and the cloud password), drafts agents leave, and a line at
//! the window's foot for a new message.
//!
//! It speaks UnifyTerm's plugin protocol 1 (`ut-plugin-kit`) and Telegram's MTProto through
//! grammers. The session (its data centers' keys) is a UnifyTerm secret, never a file.

mod client;
mod fake;
mod kept;
mod real;
mod tools;
mod words;

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant, SystemTime};

use anyhow::{Result, anyhow, bail};
use serde_json::{Value, json};
use ut_plugin_kit::address::without_user;
use ut_plugin_kit::rpc::{self, ASKED_WITHIN, Hello, Peer, Refusal, StartedFor};
use ut_plugin_kit::sources::{self, Asked, Entry, FieldValue};
use ut_plugin_kit::text::{fill, one_line, plain_breaks, shortened};

use crate::client::{
    Arrival, Chat, Kind, Me, Media, Msg, NoDownload, NotSent, OtherKind, Refused, SignedIn,
    Telegram, Unreached,
};
use crate::kept::{Account, Drafts};
use crate::words::Words;

pub const CHATS: &str = "chats";
pub const ACCOUNT: &str = "account";
/// The one entry of the account view.
const ENTRY: &str = "account";
/// The secret the session is kept as.
const SESSION: &str = "telegram-session";
/// The most bytes a medium downloaded may have.
const MEDIA_MOST: u64 = 50 * 1024 * 1024;
/// The most characters of a message Telegram takes.
pub const TEXT_MOST: usize = 4096;
/// The most characters of a message in a list row, a notice, a quote.
const EXCERPT_MOST: usize = 140;
const QUOTE_MOST: usize = 300;
/// The settings' defaults and bounds.
const MESSAGES_DEFAULT: u64 = 50;
const MESSAGES_MOST: u64 = 100;
const CHATS_DEFAULT: u64 = 300;
const CHATS_MOST: u64 = 1000;
/// How old the chats read may be when an agent's run lists them.
const TOOLS_FRESH: Duration = Duration::from_secs(15);
/// How often the window's run looks for drafts agents left.
const DRAFTS_EVERY: Duration = Duration::from_secs(2);
/// Arrivals that come close together are one read of the chats.
const ARRIVALS_SETTLE: Duration = Duration::from_millis(500);
/// UnifyTerm reads `preview` from 0.40 and a message's Markdown from 0.24.
const PREVIEW_FROM: (u64, u64) = (0, 40);
const MARKDOWN_FROM: (u64, u64) = (0, 24);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Settings {
    pub messages: usize,
    pub chats: usize,
    pub mark_read_on_open: bool,
    /// A SOCKS5 proxy: the setting `proxy`, else UnifyTerm's proxy when it is SOCKS5.
    pub proxy: Option<String>,
    /// A proxy given that is not SOCKS5 (left unused), without its user and password.
    pub proxy_left: Option<String>,
}

impl Settings {
    fn read(hello: &Hello) -> Self {
        let socks = |url: &str| {
            let url = url.trim();
            let lower = url.to_ascii_lowercase();
            // grammers speaks SOCKS5 only (`socks5://`, with a user and password or without).
            lower.starts_with("socks5://").then(|| url.to_owned())
        };
        let proxy = hello
            .settings
            .get("proxy")
            .and_then(Value::as_str)
            .and_then(socks)
            .or_else(|| hello.proxy.as_deref().and_then(socks));
        let given = hello
            .settings
            .get("proxy")
            .and_then(Value::as_str)
            .or(hello.proxy.as_deref())
            .map(str::trim)
            .filter(|url| !url.is_empty());
        let proxy_left = given.filter(|_| proxy.is_none()).map(without_user);
        let number = |key, default, most| {
            usize::try_from(hello.number(key, default, 1, most)).unwrap_or(usize::MAX)
        };
        Self {
            messages: number("messages", MESSAGES_DEFAULT, MESSAGES_MOST),
            chats: number("chats", CHATS_DEFAULT, CHATS_MOST),
            mark_read_on_open: hello.flag("mark_read_on_open", false),
            proxy,
            proxy_left,
        }
    }
}

/// Where signing in is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum State {
    NoAccount,
    Connecting,
    SendingCode,
    CodeSent { again: bool },
    Password { hint: String },
    SignedIn(Me),
    SignedOut { ended: bool },
    Failed(String),
}

/// The filters of the chats view, in the order of [`Words::filters`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Filter {
    Unread,
    All,
    People,
    Groups,
    Channels,
    Archived,
}

impl Filter {
    const ALL: [Self; 6] = [
        Self::Unread,
        Self::All,
        Self::People,
        Self::Groups,
        Self::Channels,
        Self::Archived,
    ];

    /// The filter UnifyTerm names (in either language); none or unknown: the first.
    fn named(name: Option<&str>) -> Self {
        let Some(name) = name else {
            return Self::Unread;
        };
        [&words::ZH, &words::EN]
            .iter()
            .find_map(|words| words.filters.iter().position(|filter| *filter == name))
            .map_or(Self::Unread, |at| Self::ALL[at])
    }

    fn holds(self, chat: &Chat) -> bool {
        match self {
            Self::Archived => chat.archived,
            _ if chat.archived => false,
            Self::Unread => unread(chat),
            Self::All => true,
            Self::People => matches!(chat.kind, Kind::Person | Kind::Bot | Kind::Saved),
            Self::Groups => chat.kind == Kind::Group,
            Self::Channels => chat.kind == Kind::Channel,
        }
    }
}

fn unread(chat: &Chat) -> bool {
    chat.unread > 0 || chat.marked_unread
}

fn guard<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

pub struct Plugin {
    pub peer: Peer,
    pub words: &'static Words,
    started_for: StartedFor,
    hello: Hello,
    folder: Option<PathBuf>,
    settings: Settings,
    telegram: Box<dyn Telegram>,
    account: Mutex<Option<Account>>,
    state: Mutex<State>,
    /// The chats last read, and when.
    chats: Mutex<Vec<Chat>>,
    read_at: Mutex<Option<(i64, Instant)>>,
    /// Connected and the session tried, in this run.
    tried: Mutex<bool>,
    watching: AtomicBool,
    /// Held while a connection is made and watched: one at a time, so the news watched are always
    /// the connection's in use.
    connecting: Mutex<()>,
    /// The person said yes to agents reading the chats, in this run (tools.rs).
    agents_allowed: AtomicBool,
    /// The chats whose new message was told, until opened.
    told: Mutex<HashSet<i64>>,
    /// The draft each chat showed the person when last opened: a reply clears only that one.
    shown_drafts: Mutex<HashMap<i64, String>>,
    /// Wakes the reading of arrivals.
    arrived: Mutex<Option<std::sync::mpsc::Sender<()>>>,
    /// Arrivals not yet taken in.
    pending: Arc<Mutex<Vec<Arrival>>>,
    preview: bool,
    markdown: bool,
}

impl Plugin {
    fn greeted(hello: &Hello, peer: Peer) -> Self {
        let words = Words::of(hello.chinese());
        let settings = Settings::read(hello);
        let acted_within = hello.action_within();
        let telegram: Box<dyn Telegram> = match fake::Fake::from_args(hello.data_dir.as_deref()) {
            Some(fake) => Box::new(fake),
            None => match real::Real::new(ASKED_WITHIN, acted_within, settings.proxy.clone()) {
                Ok(real) => Box::new(real),
                Err(error) => Box::new(Unusable(format!("{error:#}"))),
            },
        };
        let folder = hello.data_dir.clone();
        let account = folder.as_deref().and_then(Account::load);
        let state = if account.is_some() {
            State::Connecting
        } else {
            State::NoAccount
        };
        let at_least = |(major, minor)| hello.host_at_least(major, minor);
        Self {
            peer,
            words,
            started_for: hello.started_for,
            hello: hello.clone(),
            folder,
            settings,
            telegram,
            account: Mutex::new(account),
            state: Mutex::new(state),
            chats: Mutex::new(Vec::new()),
            read_at: Mutex::new(None),
            tried: Mutex::new(false),
            watching: AtomicBool::new(false),
            connecting: Mutex::new(()),
            agents_allowed: AtomicBool::new(false),
            told: Mutex::new(HashSet::new()),
            shown_drafts: Mutex::new(HashMap::new()),
            arrived: Mutex::new(None),
            pending: Arc::new(Mutex::new(Vec::new())),
            preview: at_least(PREVIEW_FROM),
            markdown: at_least(MARKDOWN_FROM),
        }
    }

    pub fn for_tools(&self) -> bool {
        self.started_for == StartedFor::Tools
    }

    /// The window's run: it connects at once, watches the news, tells the window and keeps the
    /// account's name. Every other run (agents, the web page) connects when asked and tells
    /// nothing.
    fn window(&self) -> bool {
        self.hello.owns_window()
    }

    fn drafts(&self) -> Option<Drafts> {
        self.folder.as_deref().map(Drafts::new)
    }

    pub fn state(&self) -> State {
        guard(&self.state).clone()
    }

    /// The state from now on: said on the status line (in the window), the account row read again.
    fn set_state(&self, state: State) {
        let (text, tone) = self.state_words(&state);
        *guard(&self.state) = state;
        if self.window() {
            self.peer.status(&text, tone);
            self.peer.changed(ACCOUNT, None);
        }
    }

    fn state_words(&self, state: &State) -> (String, &'static str) {
        let words = self.words;
        match state {
            State::NoAccount => (words.no_account.to_owned(), "waiting"),
            State::Connecting => (words.connecting.to_owned(), "waiting"),
            State::SendingCode => (words.sending_code.to_owned(), "waiting"),
            State::CodeSent { again: false } => (words.code_sent.to_owned(), "waiting"),
            State::CodeSent { again: true } => (words.new_code_sent.to_owned(), "waiting"),
            State::Password { hint } if hint.trim().is_empty() => {
                (words.password_asked_no_hint.to_owned(), "waiting")
            }
            State::Password { hint } => (
                fill(words.password_asked, &[("hint", &one_line(hint))]),
                "waiting",
            ),
            State::SignedIn(me) => (
                fill(words.signed_in_as, &[("name", &one_line(&me.name))]),
                "fine",
            ),
            State::SignedOut { ended: false } => (words.signed_out.to_owned(), "wrong"),
            State::SignedOut { ended: true } => (words.session_ended.to_owned(), "wrong"),
            State::Failed(why) => (one_line(why), "wrong"),
        }
    }

    /// An error said in the person's language when it is one of the plugin's own (no answer in
    /// time, a download refused); Telegram's words and grammers' stay as they are.
    fn said(&self, error: &anyhow::Error) -> String {
        let words = self.words;
        if let Some(Unreached::NoAnswer { seconds }) = error.downcast_ref::<Unreached>() {
            return fill(words.unanswered, &[("seconds", &seconds.to_string())]);
        }
        match error.downcast_ref::<NoDownload>() {
            Some(NoDownload::NoMessage(message)) => {
                fill(words.no_message, &[("message", &message.to_string())])
            }
            Some(NoDownload::NoMedia) => words.no_media.to_owned(),
            Some(NoDownload::TooBig { bytes, most }) => fill(
                words.too_big,
                &[("size", &size_words(*bytes)), ("most", &size_words(*most))],
            ),
            None => format!("{error:#}"),
        }
    }

    /// [`Self::said`] as the error the person or the agent is given; any other error as it is.
    fn worded(&self, error: anyhow::Error) -> anyhow::Error {
        let own = error.downcast_ref::<NoDownload>().is_some()
            || matches!(
                error.downcast_ref::<Unreached>(),
                Some(Unreached::NoAnswer { .. })
            );
        if own {
            anyhow!("{}", self.said(&error))
        } else {
            error
        }
    }

    /// What went wrong, said; when Telegram was not reached and no proxy is used, how to set one
    /// (where Telegram is blocked a SOCKS5 proxy is needed).
    fn trouble(&self, error: &anyhow::Error) -> String {
        let said = one_line(&self.said(error));
        if self.settings.proxy.is_some() || error.downcast_ref::<Unreached>().is_none() {
            return said;
        }
        let hint = match &self.settings.proxy_left {
            Some(left) => fill(self.words.proxy_not_socks, &[("proxy", &one_line(left))]),
            None => self.words.proxy_hint.to_owned(),
        };
        fill(self.words.with_hint, &[("trouble", &said), ("hint", &hint)])
    }

    /// The person's answer to `message` (`person/confirm`): none when they cannot be asked.
    fn ask_person(&self, message: &str, within: Duration) -> Option<bool> {
        let answer = self
            .peer
            .ask("person/confirm", &json!({"message": message}), within)
            .ok()?;
        match answer.get("answer").and_then(Value::as_str) {
            Some("yes") => Some(true),
            Some("no") => Some(false),
            _ => None,
        }
    }

    // ---- Signing in ----

    /// Connects with the session kept and finds who it is signed in as. Once a run, unless
    /// `again`.
    fn resume(&self, again: bool) {
        {
            let mut tried = guard(&self.tried);
            if *tried && !again {
                return;
            }
            *tried = true;
        }
        // Another connection is being made: it is the one.
        let _connecting = match self.connecting.try_lock() {
            Ok(held) => held,
            Err(std::sync::TryLockError::Poisoned(poisoned)) => poisoned.into_inner(),
            Err(std::sync::TryLockError::WouldBlock) => return,
        };
        let Some(account) = guard(&self.account).clone() else {
            self.set_state(State::NoAccount);
            return;
        };
        let session = match self.peer.secret(SESSION, ASKED_WITHIN) {
            Ok(Some(session)) => session,
            Ok(None) => {
                self.set_state(State::SignedOut { ended: false });
                return;
            }
            Err(error) => {
                self.set_state(State::Failed(self.said(&error)));
                return;
            }
        };
        self.set_state(State::Connecting);
        // A new connection: its news are watched anew.
        self.watching.store(false, Ordering::SeqCst);
        let resumed = self
            .telegram
            .connect(account.api_id, Some(&session))
            .and_then(|()| self.telegram.me());
        match resumed {
            Ok(Some(me)) => self.signed_in(me, false),
            Ok(None) => self.set_state(State::SignedOut { ended: true }),
            Err(error) if matches!(error.downcast_ref(), Some(Refused::SessionUnreadable)) => {
                self.set_state(State::Failed(self.words.session_unreadable.to_owned()));
            }
            Err(error) => self.set_state(State::Failed(self.trouble(&error))),
        }
    }

    /// Signed in: the session kept (when `keep`), the name kept, the chats read, news watched.
    fn signed_in(&self, me: Me, keep: bool) {
        if keep {
            let kept = self
                .telegram
                .kept()
                .and_then(|session| self.peer.set_secret(SESSION, &session, ASKED_WITHIN));
            if let Err(error) = kept {
                self.peer.status(
                    &fill(
                        self.words.session_unkept,
                        &[("error", &one_line(&self.said(&error)))],
                    ),
                    "wrong",
                );
            }
        }
        if let (Some(folder), true) = (&self.folder, self.window()) {
            let mut account = guard(&self.account);
            if let Some(account) = account.as_mut()
                && account.name != me.name
            {
                account.name.clone_from(&me.name);
                if let Err(error) = account.save(folder) {
                    eprintln!("telegram: {error:#}");
                }
            }
        }
        self.set_state(State::SignedIn(me));
        if let Err(error) = self.read_chats() {
            self.peer.status(&one_line(&self.said(&error)), "wrong");
        }
        if self.window() {
            self.watch();
        }
    }

    /// Sends a code to the person's apps for the account kept (connecting anew).
    fn send_code(&self, again: bool) -> Result<()> {
        let account = guard(&self.account)
            .clone()
            .ok_or_else(|| anyhow!("{}", self.words.no_account))?;
        let api_hash = match self.peer.secret(&account.api_hash, ASKED_WITHIN) {
            Ok(Some(hash)) if !hash.trim().is_empty() => hash,
            Ok(_) => bail!("{}", self.words.api_hash_needed),
            Err(error) => bail!("{} ({error:#})", self.words.secret_unread),
        };
        let _connecting = guard(&self.connecting);
        self.set_state(State::SendingCode);
        self.watching.store(false, Ordering::SeqCst);
        let sent = self
            .telegram
            .connect(account.api_id, None)
            .and_then(|()| self.telegram.request_code(&account.phone, api_hash.trim()));
        *guard(&self.tried) = true;
        match sent {
            Ok(()) => {
                self.set_state(State::CodeSent { again });
                Ok(())
            }
            Err(error) => {
                self.set_state(State::Failed(self.trouble(&error)));
                Err(error)
            }
        }
    }

    /// `c`: the code the person was sent.
    fn enter_code(&self, code: &str) -> Result<Value> {
        let words = self.words;
        match self.telegram.sign_in(code.trim()) {
            Ok(SignedIn::Me(me)) => {
                let note = fill(words.signed_in_as, &[("name", &one_line(&me.name))]);
                self.signed_in(me, true);
                Ok(json!({"note": note}))
            }
            Ok(SignedIn::Password { hint }) => {
                let state = State::Password { hint };
                let note = self.state_words(&state).0;
                self.set_state(state);
                Ok(json!({"note": note}))
            }
            Err(error) => match error.downcast_ref::<Refused>() {
                Some(Refused::WrongCode) => bail!("{}", words.wrong_code),
                Some(Refused::NoAccount) => bail!("{}", words.no_telegram_account),
                // UnifyTerm was closed after the code was sent: the code is not known here.
                Some(Refused::NoCodeAsked) => {
                    self.send_code(true)?;
                    Ok(json!({"note": words.new_code_sent}))
                }
                _ => Err(error),
            },
        }
    }

    /// `p`: the cloud password.
    fn enter_password(&self, password: &str) -> Result<Value> {
        let words = self.words;
        match self.telegram.password(password) {
            Ok(me) => {
                let note = fill(words.signed_in_as, &[("name", &one_line(&me.name))]);
                self.signed_in(me, true);
                Ok(json!({"note": note}))
            }
            Err(error) => match error.downcast_ref::<Refused>() {
                Some(Refused::WrongPassword) => bail!("{}", words.wrong_password),
                Some(Refused::NoCodeAsked) => bail!("{}", words.no_password_asked),
                _ => Err(error),
            },
        }
    }

    // ---- The chats ----

    /// Reads the chats from Telegram; the view and the count told.
    fn read_chats(&self) -> Result<()> {
        let chats = self.telegram.chats(self.settings.chats)?;
        *guard(&self.chats) = chats;
        *guard(&self.read_at) = Some((now_ms(), Instant::now()));
        if self.window() {
            self.badge();
            self.peer.changed(CHATS, None);
            self.peer.changed(ACCOUNT, None);
        }
        Ok(())
    }

    fn signed(&self) -> bool {
        matches!(*guard(&self.state), State::SignedIn(_))
    }

    /// Before a list or a chat: signed in, the chats read (an agent's run: read again when old).
    fn ensure(&self) -> Result<()> {
        self.resume(false);
        if !self.signed() {
            bail!("{}", self.state_words(&self.state()).0);
        }
        let old = guard(&self.read_at)
            .is_none_or(|(_, at)| self.hello.reads_when_asked() && at.elapsed() > TOOLS_FRESH);
        if old {
            self.read_chats()?;
        }
        Ok(())
    }

    fn badge(&self) {
        let count = guard(&self.chats)
            .iter()
            .filter(|chat| !chat.archived && !chat.muted && unread(chat))
            .count();
        self.peer.notify(
            "badge",
            &json!({"view": CHATS, "count": u32::try_from(count).unwrap_or(u32::MAX)}),
        );
    }

    pub fn chat(&self, id: i64) -> Option<Chat> {
        guard(&self.chats)
            .iter()
            .find(|chat| chat.id == id)
            .cloned()
    }

    pub fn title(&self, chat: &Chat) -> String {
        if chat.kind == Kind::Saved {
            self.words.saved.to_owned()
        } else {
            self.named(&chat.title)
        }
    }

    /// A name on one line; none (a deleted account's): said so.
    fn named(&self, name: &str) -> String {
        if name.trim().is_empty() {
            self.words.no_name.to_owned()
        } else {
            one_line(name)
        }
    }

    fn media_words(&self, media: &Media) -> String {
        let words = self.words;
        let size = |bytes: u64| size_words(bytes);
        match media {
            Media::Photo { bytes } => format!("[{} {}]", words.photo, size(*bytes)),
            Media::File { name, bytes } => {
                let name = if name.trim().is_empty() {
                    words.file.to_owned()
                } else {
                    format!("{} {}", words.file, one_line(name))
                };
                format!("[{name} {}]", size(*bytes))
            }
            Media::Voice { seconds, .. } => format!("[{} {}]", words.voice, duration(*seconds)),
            Media::Video { seconds, bytes } => {
                format!("[{} {} {}]", words.video, duration(*seconds), size(*bytes))
            }
            Media::Sticker { emoji } => format!("[{} {}]", words.sticker, one_line(emoji)),
            Media::Other(kind) => format!(
                "[{}]",
                match kind {
                    OtherKind::Contact => words.contact,
                    OtherKind::Poll => words.poll,
                    OtherKind::Place => words.place,
                    OtherKind::Dice => words.dice,
                    OtherKind::Unknown => words.media,
                }
            ),
        }
    }

    /// A message on one line: its words, else what it holds.
    fn excerpt(&self, msg: &Msg) -> String {
        let text = one_line(&msg.text);
        if text.trim().is_empty() {
            msg.media
                .as_ref()
                .map(|media| self.media_words(media))
                .unwrap_or_default()
        } else {
            shortened(&text, EXCERPT_MOST)
        }
    }

    fn items(&self, params: &Value) -> Result<Value> {
        // The window's run signs in on its own (the view shows the account's state meanwhile);
        // another run connects now.
        if !self.signed() && self.window() {
            return Ok(json!({"items": []}));
        }
        self.ensure()?;
        let words = self.words;
        let filter = Filter::named(params.get("filter").and_then(Value::as_str));
        let query = params
            .get("query")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|query| !query.is_empty())
            .map(str::to_lowercase);
        let drafts = self.drafts();
        let items: Vec<Value> = guard(&self.chats)
            .iter()
            .filter(|chat| filter.holds(chat))
            .filter(|chat| {
                query.as_ref().is_none_or(|query| {
                    self.title(chat).to_lowercase().contains(query)
                        || chat
                            .last
                            .as_ref()
                            .is_some_and(|msg| msg.text.to_lowercase().contains(query))
                })
            })
            .map(|chat| {
                let subtitle = chat.last.as_ref().map_or_else(String::new, |msg| {
                    let text = self.excerpt(msg);
                    if msg.mine {
                        format!("{}: {text}", words.you)
                    } else if matches!(chat.kind, Kind::Group) && !msg.author.is_empty() {
                        format!("{}: {text}", one_line(&msg.author))
                    } else {
                        text
                    }
                });
                let mut tags = Vec::new();
                if chat.unread > 0 {
                    tags.push(json!({"text": chat.unread.to_string(), "color": "cyan"}));
                }
                match chat.kind {
                    Kind::Group => tags.push(json!(words.group)),
                    Kind::Channel => tags.push(json!(words.channel)),
                    Kind::Bot => tags.push(json!(words.bot)),
                    Kind::Person | Kind::Saved => {}
                }
                if chat.pinned {
                    tags.push(json!(words.pinned));
                }
                if chat.muted {
                    tags.push(json!(words.muted));
                }
                if drafts
                    .as_ref()
                    .is_some_and(|drafts| drafts.of(chat.id).is_some())
                {
                    tags.push(json!({"text": words.draft, "color": "magenta"}));
                }
                let mut item = json!({
                    "id": chat.id.to_string(),
                    "title": self.title(chat),
                    "subtitle": subtitle,
                    "time": chat.last.as_ref().map_or(0, |msg| msg.time),
                    "unread": unread(chat),
                    "tags": tags,
                });
                if let Some(last) = &chat.last
                    && chat.kind != Kind::Channel
                {
                    item["waiting"] = json!(if last.mine { "them" } else { "you" });
                }
                item
            })
            .collect();
        Ok(json!({"items": items}))
    }

    /// The chat an id names, read again when it is not among those read.
    fn chat_named(&self, id: &str) -> Result<Chat> {
        let words = self.words;
        let no_chat = || anyhow!("{}", fill(words.no_chat, &[("chat", &one_line(id))]));
        let number: i64 = id.trim().parse().map_err(|_| no_chat())?;
        if let Some(chat) = self.chat(number) {
            return Ok(chat);
        }
        self.read_chats()?;
        self.chat(number).ok_or_else(no_chat)
    }

    fn thread(&self, params: &Value) -> Result<Value> {
        self.ensure()?;
        let chat = self.chat_named(rpc::text(params, "id")?)?;
        let msgs = self.telegram.messages(chat.id, self.settings.messages)?;
        if self.settings.mark_read_on_open
            && !self.for_tools()
            && unread(&chat)
            && let Err(error) = self.telegram.mark_read(chat.id)
        {
            eprintln!("telegram: marking read: {error:#}");
        }
        guard(&self.told).remove(&chat.id);
        let messages: Vec<Value> = msgs.iter().map(|msg| self.message(msg)).collect();
        let mut thread = json!({
            "id": chat.id.to_string(),
            "title": self.title(&chat),
            "messages": messages,
        });
        let draft = self.drafts().and_then(|drafts| drafts.of(chat.id));
        let mut shown = guard(&self.shown_drafts);
        if let Some(draft) = draft {
            thread["draft"] = json!(draft);
            shown.insert(chat.id, draft);
        } else {
            shown.remove(&chat.id);
        }
        Ok(thread)
    }

    fn message(&self, msg: &Msg) -> Value {
        let mut text = plain_breaks(&msg.text);
        if let Some(media) = &msg.media {
            let line = self.media_words(media);
            text = if text.trim().is_empty() {
                line
            } else {
                format!("{line}\n\n{text}")
            };
        }
        let author = if msg.mine {
            self.words.you.to_owned()
        } else {
            self.named(&msg.author)
        };
        let mut message = json!({
            "id": msg.id.to_string(),
            "author": author,
            "mine": msg.mine,
            "time": msg.time,
            "text": text,
        });
        if self.markdown {
            message["format"] = json!("markdown");
        }
        if let Some(quoted) = &msg.quoted {
            message["quoted"] = json!(shortened(&plain_breaks(quoted), QUOTE_MOST));
        }
        if let Some(media) = &msg.media
            && let Some(bytes) = media.bytes()
        {
            message["files"] = json!([{"name": client::file_name(media, msg.id), "bytes": bytes}]);
        }
        message
    }

    /// Downloads a message's media into the plugin's folder: the file.
    fn download(&self, chat: &str, message: &str) -> Result<PathBuf> {
        self.ensure()?;
        let folder = kept::needed(self.folder.as_deref(), self.words.no_folder)?;
        // A window open for weeks: what was downloaded a week ago goes now, not at the next start.
        kept::clear_old_media(&folder);
        let chat = self.chat_named(chat)?;
        let message: i32 = message
            .parse()
            .map_err(|_| anyhow!("{}", self.words.no_media))?;
        self.telegram
            .download(chat.id, message, &kept::media_folder(&folder), MEDIA_MOST)
    }

    // ---- Actions ----

    fn act(&self, params: &Value) -> Result<Value> {
        let words = self.words;
        let action = rpc::text(params, "action")?;
        let form = |field: &str| {
            params
                .pointer(&format!("/form/{field}"))
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned()
        };
        // Signing in keeps a connection waiting for the code: the window's run's, not the web
        // page's (stopped when its page goes).
        if matches!(action, "code" | "password") && !self.window() {
            return Ok(json!({"note": words.sign_in_in_window}));
        }
        if matches!(action, "code" | "password") && guard(&self.account).is_none() {
            bail!("{}", words.no_account);
        }
        match (action, self.state()) {
            ("code" | "password", State::SignedIn(_)) => bail!("{}", words.signed_in_already),
            ("code", State::Password { .. }) => bail!("{}", words.password_now),
            ("code", _) => self.enter_code(&form("code")),
            ("password", _) => self.enter_password(&form("password")),
            ("refresh", State::SignedIn(_)) => {
                self.read_chats()?;
                Ok(json!({"note": words.reading}))
            }
            // The session is tried again only when it failed or ended; a sign-in under way stays.
            ("refresh", State::Failed(_) | State::SignedOut { .. }) => {
                self.resume(true);
                Ok(json!({"note": self.state_words(&self.state()).0}))
            }
            ("refresh", State::NoAccount) => bail!("{}", words.no_account),
            ("refresh", state) => Ok(json!({"note": self.state_words(&state).0})),
            _ => self.act_on_chats(action, params),
        }
    }

    /// The actions of the chats view.
    fn act_on_chats(&self, action: &str, params: &Value) -> Result<Value> {
        let words = self.words;
        match action {
            "reply" | "answer" => {
                self.ensure()?;
                let chat = self.chat_named(rpc::text(params, "item")?)?;
                let body = params
                    .pointer("/compose/body")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                let reply_to = if action == "answer" {
                    let message = rpc::text(params, "message")?;
                    Some(message.parse::<i32>().map_err(|_| {
                        anyhow!(
                            "{}",
                            fill(words.no_message, &[("message", &one_line(message))])
                        )
                    })?)
                } else {
                    None
                };
                self.send(chat.id, body, reply_to)?;
                Ok(json!({"note": words.sent}))
            }
            "mark_read" => {
                self.ensure()?;
                let chat = self.chat_named(rpc::text(params, "item")?)?;
                self.telegram.mark_read(chat.id)?;
                self.read_chats()?;
                Ok(json!({"note": words.marked_read}))
            }
            "preview" => {
                let path =
                    self.download(rpc::text(params, "item")?, rpc::text(params, "message")?)?;
                Ok(json!({"preview": path}))
            }
            other => bail!("no action {other:?}"),
        }
    }

    /// Sends what the person wrote, as them; the draft they saw is done with.
    fn send(&self, chat: i64, body: &str, reply_to: Option<i32>) -> Result<()> {
        let words = self.words;
        let body = plain_breaks(body);
        if body.trim().is_empty() {
            bail!("{}", words.nothing_to_send);
        }
        let n = body.chars().count();
        if n > TEXT_MOST {
            bail!(
                "{}",
                fill(
                    words.too_long,
                    &[("most", &TEXT_MOST.to_string()), ("n", &n.to_string())]
                )
            );
        }
        if let Err(error) = self.telegram.send(chat, &body, reply_to) {
            match error.downcast_ref::<NotSent>() {
                Some(NotSent(why)) => {
                    bail!("{}", fill(words.not_sent, &[("why", &one_line(why))]))
                }
                None => bail!("{} ({})", words.send_unsure, self.said(&error)),
            }
        }
        let shown = guard(&self.shown_drafts).remove(&chat);
        if let Some(drafts) = self.drafts()
            && shown.is_some()
            && drafts.of(chat) == shown
        {
            drafts.clear(chat);
        }
        if let Err(error) = self.read_chats() {
            eprintln!("telegram: {error:#}");
        }
        if self.window() {
            self.peer.changed(CHATS, Some(&[chat.to_string()]));
        }
        Ok(())
    }

    // ---- The account view ----

    fn entries(&self) -> Vec<Entry> {
        let Some(account) = guard(&self.account).clone() else {
            return Vec::new();
        };
        let state = self.state();
        let (text, tone) = match &state {
            State::SignedIn(me) => (one_line(&me.name), "fine"),
            other => self.state_words(other),
        };
        let read = guard(&self.read_at).map(|(at, _)| at);
        let count = self.signed().then(|| guard(&self.chats).len() as u64);
        vec![Entry {
            id: ENTRY.to_owned(),
            fields: vec![
                (
                    "phone".to_owned(),
                    FieldValue::Text(kept::masked(&account.phone)),
                ),
                (
                    "api_id".to_owned(),
                    FieldValue::Text(account.api_id.to_string()),
                ),
                (
                    "api_hash".to_owned(),
                    FieldValue::Secret(account.api_hash.clone()),
                ),
            ],
            from: sources::From::Here,
            state: Some((text, tone)),
            read,
            count,
        }]
    }

    fn fields(&self) -> Value {
        let words = self.words;
        json!([
            {"id": "phone", "label": words.phone, "kind": "text", "required": true, "hint": words.phone_hint},
            {"id": "api_id", "label": words.api_id, "kind": "text", "required": true, "hint": words.api_id_hint},
            {"id": "api_hash", "label": words.api_hash, "kind": "secret", "required": true}
        ])
    }

    fn sources_asked(self: &Arc<Self>, method: &str, params: &Value) -> Result<Value> {
        let words = self.words;
        let asked = Asked::read(params)?;
        if asked.view != ACCOUNT {
            bail!("no sources view {:?}", asked.view);
        }
        match method {
            "sources/list" => Ok(sources::listed(&self.entries(), &[])),
            // The account is added (a code sent, then signed in) and removed in the window.
            "sources/add" | "sources/remove" if !self.window() => {
                bail!("{}", words.sign_in_in_window)
            }
            "sources/add" => {
                let folder = kept::needed(self.folder.as_deref(), words.no_folder)?;
                if guard(&self.account).is_some() {
                    bail!("{}", words.one_account);
                }
                let phone = kept::phone(asked.text("phone"))
                    .ok_or_else(|| anyhow!("{}", words.phone_refused))?;
                let api_id: i32 = asked
                    .text("api_id")
                    .parse()
                    .ok()
                    .filter(|id| *id > 0)
                    .ok_or_else(|| anyhow!("{}", words.api_id_refused))?;
                let Some(FieldValue::Secret(api_hash)) = asked.fields.get("api_hash") else {
                    bail!("{}", words.api_hash_needed);
                };
                let account = Account {
                    phone,
                    api_id,
                    api_hash: api_hash.clone(),
                    name: String::new(),
                };
                account.save(&folder)?;
                *guard(&self.account) = Some(account);
                self.set_state(State::SendingCode);
                // Telegram may take a while to answer: the view shows the state meanwhile.
                let plugin = Arc::clone(self);
                std::thread::spawn(move || {
                    let _ = plugin.send_code(false);
                });
                Ok(json!({"id": ENTRY, "note": words.sending_code}))
            }
            "sources/update" => bail!("{}", words.no_change),
            "sources/remove" => Ok(json!({"note": self.remove_account()?})),
            other => bail!("no method {other:?}"),
        }
    }

    /// Signs out at Telegram (when signed in), lets the session go and removes the account.
    fn remove_account(&self) -> Result<String> {
        let words = self.words;
        let folder = kept::needed(self.folder.as_deref(), words.no_folder)?;
        let signed_out = if self.signed() {
            self.telegram.sign_out()
        } else {
            Ok(())
        };
        self.peer.delete_secret(SESSION, ASKED_WITHIN)?;
        Account::remove(&folder)?;
        *guard(&self.account) = None;
        guard(&self.shown_drafts).clear();
        if let Err(error) = kept::forget(&folder) {
            eprintln!("telegram: {error:#}");
        }
        guard(&self.chats).clear();
        *guard(&self.read_at) = None;
        self.set_state(State::NoAccount);
        if self.window() {
            self.badge();
            self.peer.changed(CHATS, None);
        }
        Ok(match signed_out {
            Ok(()) => words.signed_out_note.to_owned(),
            Err(error) => fill(
                words.sign_out_failed,
                &[("error", &one_line(&self.said(&error)))],
            ),
        })
    }

    fn manifest_of(&self) -> Value {
        let words = self.words;
        let mut actions = vec![
            json!({"id": "reply", "title": words.reply, "key": "r", "on": "thread", "views": [CHATS],
                   "sends": true, "confirm": words.reply_confirm, "input": "compose"}),
            json!({"id": "answer", "title": words.answer, "key": "a", "on": "message", "views": [CHATS],
                   "sends": true, "confirm": words.answer_confirm, "input": "compose"}),
            json!({"id": "mark_read", "title": words.mark_read, "key": "m", "on": "item", "views": [CHATS]}),
            json!({"id": "refresh", "title": words.refresh, "key": "R", "on": "view", "views": [CHATS, ACCOUNT]}),
            json!({"id": "code", "title": words.enter_code, "key": "c", "on": "item", "views": [ACCOUNT],
                   "input": {"form": {"title": words.code_title, "submit": words.sign_in, "fields": [
                       {"id": "code", "label": words.code, "kind": "text", "required": true, "hint": words.code_hint}]}}}),
            json!({"id": "password", "title": words.enter_password, "key": "p", "on": "item", "views": [ACCOUNT],
                   "input": {"form": {"title": words.password_title, "submit": words.sign_in, "fields": [
                       {"id": "password", "label": words.password, "kind": "secret", "required": true}]}}}),
        ];
        if self.preview {
            actions.push(
                json!({"id": "preview", "title": words.preview, "key": "p", "on": "message",
                                "views": [CHATS]}),
            );
        }
        json!({
            "protocol": rpc::PROTOCOL,
            "name": "telegram",
            "title": words.title,
            "version": env!("CARGO_PKG_VERSION"),
            "icon": "TG",
            "accent": "cyan",
            "views": [
                {"id": CHATS, "kind": "inbox", "title": words.chats, "filters": words.filters,
                 "initials": true},
                {"id": ACCOUNT, "kind": "sources", "title": words.account,
                 "components": [sources::component(&self.fields(), &[], false)]}
            ],
            "actions": actions,
            "tools": tools::offered(),
        })
    }

    // ---- News ----

    /// Watches Telegram's updates: a new message in a chat not muted or archived is told once
    /// until the chat is opened; the chats are read again when arrivals settle.
    fn watch(&self) {
        if self.watching.swap(true, Ordering::SeqCst) {
            return;
        }
        let Some(wake) = guard(&self.arrived).clone() else {
            return;
        };
        let sink = Arc::clone(&self.pending);
        let watched = self.telegram.watch(Box::new(move |arrival| {
            guard(&sink).push(arrival);
            let _ = wake.send(());
        }));
        if let Err(error) = watched {
            self.peer.status(&one_line(&self.said(&error)), "wrong");
        }
    }
    /// Takes the arrivals in: told (once a chat), then the chats read again.
    fn arrivals(&self) {
        let arrivals: Vec<Arrival> = std::mem::take(&mut *guard(&self.pending));
        if arrivals.is_empty() {
            return;
        }
        if let Err(error) = self.read_chats() {
            self.peer.status(&one_line(&self.said(&error)), "wrong");
        }
        for arrival in arrivals {
            let chat_id = arrival.chat;
            if arrival.mine {
                continue;
            }
            let Some(chat) = self.chat(chat_id) else {
                continue;
            };
            if chat.muted || chat.archived || !guard(&self.told).insert(chat_id) {
                continue;
            }
            let text = one_line(&arrival.text);
            let body = if chat.kind == Kind::Group && !arrival.author.is_empty() {
                format!(
                    "{}: {}",
                    one_line(&arrival.author),
                    shortened(&text, EXCERPT_MOST)
                )
            } else {
                shortened(&text, EXCERPT_MOST)
            };
            self.peer.notify(
                "notify",
                &json!({"view": CHATS, "item": chat_id.to_string(), "title": self.title(&chat), "body": body}),
            );
        }
    }
}

/// Telegram when its client could not be started: each call says why.
struct Unusable(String);

impl Telegram for Unusable {
    fn connect(&self, _: i32, _: Option<&str>) -> Result<()> {
        bail!("{}", self.0)
    }
    fn me(&self) -> Result<Option<Me>> {
        bail!("{}", self.0)
    }
    fn request_code(&self, _: &str, _: &str) -> Result<()> {
        bail!("{}", self.0)
    }
    fn sign_in(&self, _: &str) -> Result<SignedIn> {
        bail!("{}", self.0)
    }
    fn password(&self, _: &str) -> Result<Me> {
        bail!("{}", self.0)
    }
    fn kept(&self) -> Result<String> {
        bail!("{}", self.0)
    }
    fn sign_out(&self) -> Result<()> {
        bail!("{}", self.0)
    }
    fn chats(&self, _: usize) -> Result<Vec<Chat>> {
        bail!("{}", self.0)
    }
    fn messages(&self, _: i64, _: usize) -> Result<Vec<Msg>> {
        bail!("{}", self.0)
    }
    fn send(&self, _: i64, _: &str, _: Option<i32>) -> Result<()> {
        bail!("{}", self.0)
    }
    fn mark_read(&self, _: i64) -> Result<()> {
        bail!("{}", self.0)
    }
    fn download(&self, _: i64, _: i32, _: &Path, _: u64) -> Result<PathBuf> {
        bail!("{}", self.0)
    }
    fn watch(&self, _: client::Told) -> Result<()> {
        bail!("{}", self.0)
    }
}

/// A size as people read it (a file's size is far below 2^52: no precision is lost).
#[allow(clippy::cast_precision_loss)]
fn size_words(bytes: u64) -> String {
    const KB: u64 = 1024;
    const MB: u64 = KB * 1024;
    if bytes >= MB {
        format!("{:.1} MB", bytes as f64 / MB as f64)
    } else if bytes >= KB {
        format!("{} KB", bytes.div_ceil(KB))
    } else {
        format!("{bytes} B")
    }
}

/// A length of time as `m:ss`.
fn duration(seconds: u64) -> String {
    format!("{}:{:02}", seconds / 60, seconds % 60)
}

/// The plugin as the protocol's loop holds it: shared with the threads it starts.
struct Shared(Arc<Plugin>);

impl rpc::Plugin for Shared {
    fn manifest(&self) -> Value {
        self.0.manifest_of()
    }

    fn answer(&self, method: &str, params: &Value) -> std::result::Result<Value, Refusal> {
        let plugin = &self.0;
        // A run for agents reads and leaves drafts: it acts on nothing and changes no account.
        if !plugin.hello.person_acts() && (method == "action/run" || method.starts_with("sources/"))
        {
            return Err(anyhow!("{}", plugin.words.only_read).into());
        }
        // The chats are read by agents only after the person said yes (tools.rs), whoever asks.
        if plugin.for_tools()
            && matches!(method, "items/list" | "thread/get" | "file/get")
            && !plugin.agents_allowed.load(Ordering::SeqCst)
        {
            return Err(anyhow!("{}", plugin.words.agents_not_allowed).into());
        }
        let answered = match method {
            "items/list" => plugin.items(params),
            "thread/get" => plugin.thread(params),
            "action/run" => plugin.act(params),
            "file/get" => rpc::text(params, "item")
                .and_then(|item| plugin.download(item, rpc::text(params, "message")?))
                .map(|path| json!({"path": path})),
            "tool/call" => return Ok(tools::call(plugin, params)),
            method @ ("sources/list" | "sources/add" | "sources/update" | "sources/remove") => {
                plugin.sources_asked(method, params)
            }
            other => return Err(Refusal::no_method(other)),
        };
        answered.map_err(|error| plugin.worded(error).into())
    }

    /// For the web page: it connects with the kept session when asked, reads, replies and marks
    /// read; it watches no news and signs in nowhere (the window does); it tells nothing.
    fn knows_web(&self) -> bool {
        true
    }

    /// Only the window's run connects at once and looks for news; a run for agents or the web
    /// page connects at its first read, and one for `ut plugin check` never.
    fn start(self: Arc<Self>) {
        let plugin = Arc::clone(&self.0);
        if !plugin.window() {
            return;
        }
        let (wake, woken) = std::sync::mpsc::channel();
        *guard(&plugin.arrived) = Some(wake);
        if let Some(folder) = &plugin.folder {
            kept::clear_old_media(folder);
        }
        let resuming = Arc::clone(&plugin);
        std::thread::spawn(move || {
            resuming.resume(false);
            if resuming.state() == State::NoAccount {
                resuming.set_state(State::NoAccount);
            }
        });
        let reading = Arc::clone(&plugin);
        std::thread::spawn(move || {
            while woken.recv().is_ok() {
                // Arrivals close together are one read.
                std::thread::sleep(ARRIVALS_SETTLE);
                while woken.try_recv().is_ok() {}
                reading.arrivals();
            }
        });
        if let Some(drafts) = plugin.drafts() {
            let peer = plugin.peer.clone();
            std::thread::spawn(move || {
                let mut since = SystemTime::now();
                let mut known = Vec::new();
                drafts.changed(SystemTime::UNIX_EPOCH, &mut known);
                loop {
                    std::thread::sleep(DRAFTS_EVERY);
                    let (changed, at) = drafts.changed(since, &mut known);
                    since = at;
                    if !changed.is_empty() {
                        let ids: Vec<String> = changed.iter().map(ToString::to_string).collect();
                        peer.changed(CHATS, Some(&ids));
                    }
                }
            });
        }
    }
}

fn main() {
    rpc::serve("unifyterm-telegram", |hello, peer| {
        Shared(Arc::new(Plugin::greeted(hello, peer)))
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chat(kind: Kind, unread: u32, archived: bool) -> Chat {
        Chat {
            id: 1,
            title: "c".into(),
            kind,
            unread,
            marked_unread: false,
            muted: false,
            pinned: false,
            archived,
            last: None,
        }
    }

    #[test]
    fn filters_split_the_chats_and_archived_ones_are_only_in_archived() {
        let person = chat(Kind::Person, 2, false);
        let group = chat(Kind::Group, 0, false);
        let channel = chat(Kind::Channel, 0, false);
        let archived = chat(Kind::Person, 5, true);
        let mut marked = chat(Kind::Saved, 0, false);
        marked.marked_unread = true;
        let holds = |filter: Filter| {
            [&person, &group, &channel, &archived, &marked]
                .iter()
                .map(|chat| filter.holds(chat))
                .collect::<Vec<_>>()
        };
        assert_eq!(holds(Filter::Unread), [true, false, false, false, true]);
        assert_eq!(holds(Filter::All), [true, true, true, false, true]);
        assert_eq!(holds(Filter::People), [true, false, false, false, true]);
        assert_eq!(holds(Filter::Groups), [false, true, false, false, false]);
        assert_eq!(holds(Filter::Channels), [false, false, true, false, false]);
        assert_eq!(holds(Filter::Archived), [false, false, false, true, false]);
        assert_eq!(Filter::named(Some("已归档")), Filter::Archived);
        assert_eq!(Filter::named(Some("Groups")), Filter::Groups);
        assert_eq!(Filter::named(None), Filter::Unread);
        assert_eq!(Filter::named(Some("nothing")), Filter::Unread);
    }

    #[test]
    fn sizes_and_lengths_read_as_people_read_them() {
        assert_eq!(size_words(0), "0 B");
        assert_eq!(size_words(1023), "1023 B");
        assert_eq!(size_words(1024), "1 KB");
        assert_eq!(size_words(1500), "2 KB");
        assert_eq!(size_words(2_202_009), "2.1 MB");
        assert_eq!(duration(14), "0:14");
        assert_eq!(duration(605), "10:05");
    }

    fn hello(settings: &Value, proxy: Option<&str>) -> Hello {
        let mut params = json!({"settings": settings.clone()});
        if let Some(proxy) = proxy {
            params["proxy"] = json!(proxy);
        }
        Hello::read(&params)
    }

    #[test]
    fn settings_are_bounded_and_only_a_socks5_proxy_is_taken() {
        let read = Settings::read(&hello(&json!({}), None));
        assert_eq!(
            read,
            Settings {
                messages: 50,
                chats: 300,
                mark_read_on_open: false,
                proxy: None,
                proxy_left: None,
            }
        );
        let read = Settings::read(&hello(
            &json!({"messages": 500, "chats": 0, "mark_read_on_open": true, "proxy": " socks5://127.0.0.1:1080 "}),
            None,
        ));
        assert_eq!(
            (read.messages, read.chats, read.mark_read_on_open),
            (100, 1, true)
        );
        assert_eq!(read.proxy.as_deref(), Some("socks5://127.0.0.1:1080"));
        assert_eq!(
            Settings::read(&hello(&json!({}), Some("http://127.0.0.1:7890"))).proxy,
            None,
            "an HTTP proxy is not one Telegram's connection can use"
        );
        assert_eq!(
            Settings::read(&hello(&json!({}), Some("SOCKS5://10.0.0.1:1080")))
                .proxy
                .as_deref(),
            Some("SOCKS5://10.0.0.1:1080")
        );
        // A proxy left unused is kept to be named, without its user and password.
        let left = Settings::read(&hello(&json!({}), Some("http://me:secret@127.0.0.1:7890")));
        assert_eq!(left.proxy_left.as_deref(), Some("http://127.0.0.1:7890"));
        let set = Settings::read(&hello(
            &json!({"proxy": "https://proxy.example:443"}),
            Some("socks5://127.0.0.1:1080"),
        ));
        assert_eq!(set.proxy.as_deref(), Some("socks5://127.0.0.1:1080"));
        assert_eq!(
            set.proxy_left, None,
            "a SOCKS5 proxy is used: nothing to name"
        );
    }
}
