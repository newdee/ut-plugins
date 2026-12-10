//! grammers behind [`Telegram`]: a tokio runtime of its own (the protocol's loop is not async),
//! a session in memory filled from the one kept, and each call bounded in time.

use std::collections::HashMap;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use anyhow::{Context as _, Result, anyhow};
use grammers_client::client::{LoginToken, PasswordToken};
use grammers_client::media::Media as Got;
use grammers_client::message::{InputMessage, Message};
use grammers_client::peer::Peer;
use grammers_client::update::Update;
use grammers_client::{Client, SignInError};
use grammers_mtsender::{ConnectionParams, InvocationError, SenderPool, UpdatesConfiguration};
use grammers_session::storages::MemorySession;
use grammers_session::types::{DcOption, PeerRef};
use grammers_session::updates::UpdatesLike;
use grammers_session::{Session as _, SessionData};
use grammers_tl_types as tl;
use serde::{Deserialize, Serialize};
use tokio::sync::mpsc;

use crate::client::{
    Arrival, Chat, Kind, Me, Media, Msg, NoDownload, NotSent, OtherKind, Refused, SignedIn,
    Telegram, Told, Unreached, file_name,
};

/// Telegram's data centers: 1 to 5.
const DATA_CENTERS: std::ops::RangeInclusive<i32> = 1..=5;
/// Telegram's archive is folder 1.
const ARCHIVE: i32 = 1;
/// How long the first call after connecting may take: it makes the connection (through a proxy,
/// and with a new key for a session without one), which took up to 11 s through a SOCKS5 proxy
/// where a read takes 1 s; a blocked network is still said within half a minute.
const CONNECTED_WITHIN: Duration = Duration::from_secs(30);
/// After the updates fail (no network), they are asked for again after 2 s, doubling to 60 s.
const UPDATES_RETRY_FIRST: Duration = Duration::from_secs(2);
const UPDATES_RETRY_MOST: Duration = Duration::from_secs(60);

/// What is kept between runs: the home data center and each data center's address and key.
#[derive(Serialize, Deserialize)]
struct Kept {
    home_dc: i32,
    dc_options: HashMap<i32, DcOption>,
}

struct Connected {
    client: Client,
    session: Arc<MemorySession>,
    /// Telegram's updates, until [`Telegram::watch`] takes them.
    updates: Option<mpsc::Receiver<UpdatesLike>>,
    pool: tokio::task::AbortHandle,
}

impl Drop for Connected {
    fn drop(&mut self) {
        self.client.disconnect();
        self.pool.abort();
    }
}

pub struct Real {
    runtime: tokio::runtime::Runtime,
    /// How long a read may take, and a send or a download.
    asked_within: Duration,
    acted_within: Duration,
    /// A SOCKS5 proxy (`socks5://host:port`), when one is set.
    proxy: Option<String>,
    connected: Mutex<Option<Connected>>,
    login: Mutex<Option<LoginToken>>,
    password: Mutex<Asked<PasswordToken>>,
    /// The chats read, by id: Telegram asks for a chat's access hash with its id.
    peers: Mutex<HashMap<i64, PeerRef>>,
}

/// The cloud password's question: not asked; asked, with its token; or asked, with its token
/// spent by a try that got no answer (grammers takes the token, and a time out drops it).
enum Asked<T> {
    No,
    Held(T),
    Spent,
}

impl<T> Asked<T> {
    fn is_asked(&self) -> bool {
        !matches!(self, Self::No)
    }

    /// The token for a try: the one held; none when it was spent (a new one is asked of
    /// Telegram) or the password was not asked. Spent from now on, until the try gives one back.
    fn take(&mut self) -> Option<T> {
        match std::mem::replace(self, Self::Spent) {
            Self::No => {
                *self = Self::No;
                None
            }
            Self::Held(token) => Some(token),
            Self::Spent => None,
        }
    }
}

fn guard<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Real {
    pub fn new(
        asked_within: Duration,
        acted_within: Duration,
        proxy: Option<String>,
    ) -> Result<Self> {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .context("starting the Telegram client's runtime")?;
        Ok(Self {
            runtime,
            asked_within,
            acted_within,
            proxy,
            connected: Mutex::new(None),
            login: Mutex::new(None),
            password: Mutex::new(Asked::No),
            peers: Mutex::new(HashMap::new()),
        })
    }

    /// `work`, waited for at most `within`; no answer in time, or a connection that failed, is
    /// [`Unreached`].
    fn run<T>(&self, within: Duration, work: impl Future<Output = Result<T>>) -> Result<T> {
        self.runtime.block_on(async {
            match tokio::time::timeout(within, work).await {
                Err(_) => Err(unanswered(within).into()),
                Ok(Err(error)) => Err(unreached(error)),
                Ok(done) => done,
            }
        })
    }

    fn client(&self) -> Result<Client> {
        guard(&self.connected)
            .as_ref()
            .map(|connected| connected.client.clone())
            .context("not connected to Telegram")
    }

    fn peer(&self, chat: i64) -> Result<PeerRef> {
        guard(&self.peers)
            .get(&chat)
            .copied()
            .with_context(|| format!("the chat {chat} is not in the chats read"))
    }
}

fn unanswered(within: Duration) -> Unreached {
    Unreached::NoAnswer {
        seconds: within.as_secs(),
    }
}

/// A connection that could not be made or broke (grammers' `Io`: refused, reset, a proxy not
/// there) as [`Unreached`]; Telegram's answers and grammers' other errors stay as they are.
fn unreached(error: anyhow::Error) -> anyhow::Error {
    match error.downcast_ref::<InvocationError>() {
        Some(io @ InvocationError::Io(_)) => Unreached::Failed(io.to_string()).into(),
        _ => error,
    }
}

/// A file being downloaded: removed when dropped before the download ends.
struct Partial<'a>(&'a Path);

impl Drop for Partial<'_> {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(self.0);
    }
}

fn me_of(user: &grammers_client::peer::User) -> Me {
    Me {
        name: user.full_name(),
    }
}

fn chat_id(peer: grammers_session::types::PeerId) -> i64 {
    peer.bot_api_dialog_id_unchecked()
}

/// What a message holds besides words; a link's preview is none (the link is in the words). A
/// length is whole seconds, never below zero.
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
fn media_of(media: &Got) -> Option<Media> {
    let size = |bytes: Option<usize>| bytes.map_or(0, |bytes| bytes as u64);
    Some(match media {
        Got::Photo(photo) => Media::Photo {
            bytes: size(photo.size()),
        },
        Got::Sticker(sticker) => Media::Sticker {
            emoji: sticker.emoji().to_owned(),
        },
        Got::Document(document) => {
            let bytes = size(document.size());
            let mime = document.mime_type().unwrap_or_default();
            let seconds = document
                .duration()
                .map_or(0, |seconds| seconds.max(0.0) as u64);
            let name = document.name().unwrap_or_default();
            if mime.starts_with("video/") && document.duration().is_some() {
                Media::Video { seconds, bytes }
            } else if mime.starts_with("audio/") && name.is_empty() {
                Media::Voice { seconds, bytes }
            } else {
                Media::File {
                    name: name.to_owned(),
                    bytes,
                }
            }
        }
        Got::WebPage(_) => return None,
        Got::Contact(_) => Media::Other(OtherKind::Contact),
        Got::Poll(_) => Media::Other(OtherKind::Poll),
        Got::Geo(_) | Got::GeoLive(_) | Got::Venue(_) => Media::Other(OtherKind::Place),
        Got::Dice(_) => Media::Other(OtherKind::Dice),
        _ => Media::Other(OtherKind::Unknown),
    })
}

/// The words of a message: Telegram's formatting as Markdown when it has any.
fn words_of(message: &Message) -> String {
    if message
        .fmt_entities()
        .is_some_and(|entities| !entities.is_empty())
    {
        message.markdown_text()
    } else {
        message.text().to_owned()
    }
}

fn author_of(message: &Message) -> String {
    if message.outgoing() {
        return String::new();
    }
    message
        .sender()
        .and_then(Peer::name)
        .or_else(|| message.post_author())
        .unwrap_or_default()
        .to_owned()
}

fn msg_of(message: &Message, chat: i64) -> Msg {
    Msg {
        id: message.id(),
        chat,
        author: author_of(message),
        mine: message.outgoing(),
        time: message.date().as_millisecond(),
        text: words_of(message),
        media: message.media().as_ref().and_then(media_of),
        quoted: None,
    }
}

fn chat_of(dialog: &grammers_client::peer::Dialog, now: i64) -> Option<Chat> {
    let tl::enums::Dialog::Dialog(raw) = &dialog.raw else {
        // A folder's entry or a community: not a chat.
        return None;
    };
    let peer = dialog.peer();
    let (kind, title) = match peer {
        Peer::User(user) if user.is_self() => (Kind::Saved, String::new()),
        Peer::User(user) if user.is_bot() => (Kind::Bot, user.full_name()),
        Peer::User(user) => (Kind::Person, user.full_name()),
        Peer::Group(_) | Peer::Community(_) => {
            (Kind::Group, peer.name().unwrap_or_default().to_owned())
        }
        Peer::Channel(_) => (Kind::Channel, peer.name().unwrap_or_default().to_owned()),
    };
    let tl::enums::PeerNotifySettings::Settings(notify) = &raw.notify_settings;
    let id = chat_id(dialog.peer_id());
    Some(Chat {
        id,
        title,
        kind,
        unread: u32::try_from(raw.unread_count).unwrap_or_default(),
        marked_unread: raw.unread_mark,
        muted: notify
            .mute_until
            .is_some_and(|until| i64::from(until) > now),
        pinned: raw.pinned,
        archived: raw.folder_id == Some(ARCHIVE),
        last: dialog
            .last_message
            .as_ref()
            .map(|message| msg_of(message, id)),
    })
}

impl Telegram for Real {
    fn connect(&self, api_id: i32, kept: Option<&str>) -> Result<()> {
        let mut data = SessionData::default();
        if let Some(text) = kept {
            let kept: Kept = serde_json::from_str(text).map_err(|_| Refused::SessionUnreadable)?;
            data.home_dc = kept.home_dc;
            data.dc_options.extend(kept.dc_options);
        }
        let session = Arc::new(MemorySession::from(data));
        let params = ConnectionParams {
            device_model: "UnifyTerm".into(),
            app_version: env!("CARGO_PKG_VERSION").into(),
            proxy_url: self.proxy.clone(),
            ..ConnectionParams::default()
        };
        let _inside = self.runtime.enter();
        let SenderPool {
            runner,
            updates,
            handle,
        } = SenderPool::with_configuration(Arc::clone(&session), api_id, params);
        let client = Client::new(handle);
        let pool = self.runtime.spawn(runner.run()).abort_handle();
        guard(&self.peers).clear();
        guard(&self.login).take();
        *guard(&self.password) = Asked::No;
        *guard(&self.connected) = Some(Connected {
            client,
            session,
            updates: Some(updates),
            pool,
        });
        Ok(())
    }

    fn me(&self) -> Result<Option<Me>> {
        let client = self.client()?;
        self.run(CONNECTED_WITHIN, async move {
            if !client.is_authorized().await? {
                return Ok(None);
            }
            Ok(Some(me_of(&client.get_me().await?)))
        })
    }

    fn request_code(&self, phone: &str, api_hash: &str) -> Result<()> {
        let client = self.client()?;
        let token = self.run(self.acted_within, async move {
            Ok(client.request_login_code(phone, api_hash).await?)
        })?;
        *guard(&self.login) = Some(token);
        *guard(&self.password) = Asked::No;
        Ok(())
    }

    fn sign_in(&self, code: &str) -> Result<SignedIn> {
        let client = self.client()?;
        let mut login = guard(&self.login);
        let Some(token) = login.as_ref() else {
            return Err(Refused::NoCodeAsked.into());
        };
        let signed = self
            .runtime
            .block_on(async {
                tokio::time::timeout(self.acted_within, client.sign_in(token, code)).await
            })
            .map_err(|_| unanswered(self.acted_within))?;
        match signed {
            Ok(user) => {
                login.take();
                Ok(SignedIn::Me(me_of(&user)))
            }
            Err(SignInError::PasswordRequired(password)) => {
                login.take();
                let hint = password.hint().unwrap_or_default().to_owned();
                *guard(&self.password) = Asked::Held(password);
                Ok(SignedIn::Password { hint })
            }
            Err(SignInError::InvalidCode) => Err(Refused::WrongCode.into()),
            Err(SignInError::SignUpRequired) => Err(Refused::NoAccount.into()),
            Err(SignInError::Other(error)) => Err(unreached(error.into())),
            Err(other) => Err(anyhow!("{other}")),
        }
    }

    fn password(&self, password: &str) -> Result<Me> {
        let client = self.client()?;
        let held = {
            let mut asked = guard(&self.password);
            if !asked.is_asked() {
                return Err(Refused::NoCodeAsked.into());
            }
            asked.take()
        };
        let token = if let Some(token) = held {
            token
        } else {
            // The last try got no answer: the question is asked again (account.getPassword).
            let asking = client.clone();
            self.run(self.asked_within, async move {
                let asked = asking
                    .invoke(&tl::functions::account::GetPassword {})
                    .await?;
                Ok(PasswordToken::new(asked.into()))
            })?
        };
        let checked = self
            .runtime
            .block_on(async {
                tokio::time::timeout(self.acted_within, client.check_password(token, password))
                    .await
            })
            .map_err(|_| unanswered(self.acted_within))?;
        match checked {
            Ok(user) => {
                *guard(&self.password) = Asked::No;
                Ok(me_of(&user))
            }
            Err(SignInError::InvalidPassword(token)) => {
                *guard(&self.password) = Asked::Held(token);
                Err(Refused::WrongPassword.into())
            }
            Err(SignInError::Other(error)) => Err(unreached(error.into())),
            Err(other) => Err(anyhow!("{other}")),
        }
    }

    fn kept(&self) -> Result<String> {
        let connected = guard(&self.connected);
        let session = &connected
            .as_ref()
            .context("not connected to Telegram")?
            .session;
        let mut dc_options = HashMap::new();
        for id in DATA_CENTERS {
            if let Some(option) = session.dc_option(id)? {
                dc_options.insert(id, option);
            }
        }
        let kept = Kept {
            home_dc: session.home_dc_id()?,
            dc_options,
        };
        Ok(serde_json::to_string(&kept)?)
    }

    fn sign_out(&self) -> Result<()> {
        let client = self.client()?;
        self.run(self.acted_within, async move {
            client.sign_out().await?;
            Ok(())
        })
    }

    fn chats(&self, most: usize) -> Result<Vec<Chat>> {
        let client = self.client()?;
        let now = chrono::Utc::now().timestamp();
        let (chats, peers) = self.run(self.asked_within, async move {
            let mut chats = Vec::new();
            let mut peers = HashMap::new();
            let mut dialogs = client.iter_dialogs();
            while chats.len() < most {
                let Some(dialog) = dialogs.next().await? else {
                    break;
                };
                if let Some(chat) = chat_of(&dialog, now) {
                    peers.insert(chat.id, dialog.peer_ref());
                    chats.push(chat);
                }
            }
            Ok((chats, peers))
        })?;
        guard(&self.peers).extend(peers);
        Ok(chats)
    }

    fn messages(&self, chat: i64, count: usize) -> Result<Vec<Msg>> {
        let client = self.client()?;
        let peer = self.peer(chat)?;
        self.run(self.asked_within, async move {
            let mut got = Vec::new();
            let mut replies = Vec::new();
            let mut iter = client.iter_messages(peer).limit(count);
            while let Some(message) = iter.next().await? {
                replies.push(message.reply_to_message_id());
                got.push(msg_of(&message, chat));
            }
            got.reverse();
            replies.reverse();
            // The words of each message answered: from those read, else asked for at once.
            let mut words: HashMap<i32, String> =
                got.iter().map(|msg| (msg.id, msg.text.clone())).collect();
            let mut missing: Vec<i32> = replies
                .iter()
                .flatten()
                .filter(|id| !words.contains_key(id))
                .copied()
                .collect();
            missing.sort_unstable();
            missing.dedup();
            if !missing.is_empty() {
                for message in client
                    .get_messages_by_id(peer, &missing)
                    .await?
                    .into_iter()
                    .flatten()
                {
                    words.insert(message.id(), words_of(&message));
                }
            }
            for (msg, reply) in got.iter_mut().zip(replies) {
                msg.quoted = reply.and_then(|id| words.get(&id).cloned());
            }
            Ok(got)
        })
    }

    fn send(&self, chat: i64, text: &str, reply_to: Option<i32>) -> Result<()> {
        let client = self.client()?;
        let peer = self.peer(chat)?;
        let message = InputMessage::new().text(text).reply_to(reply_to);
        // grammers' send is a large future: kept on the heap.
        self.run(self.acted_within, async move {
            match Box::pin(client.send_message(peer, message)).await {
                Ok(_) => Ok(()),
                // Telegram answered with a refusal: nothing was sent.
                Err(InvocationError::Rpc(refused)) => Err(NotSent(refused.to_string()).into()),
                Err(other) => Err(other.into()),
            }
        })
    }

    fn mark_read(&self, chat: i64) -> Result<()> {
        let client = self.client()?;
        let peer = self.peer(chat)?;
        self.run(self.asked_within, async move {
            client.mark_as_read(peer).await?;
            Ok(())
        })
    }

    fn download(&self, chat: i64, message: i32, folder: &Path, most: u64) -> Result<PathBuf> {
        let client = self.client()?;
        let peer = self.peer(chat)?;
        let folder = folder.to_path_buf();
        self.run(self.acted_within, async move {
            let found = client
                .get_messages_by_id(peer, &[message])
                .await?
                .into_iter()
                .next()
                .flatten()
                .ok_or(NoDownload::NoMessage(message))?;
            let got = found.media().ok_or(NoDownload::NoMedia)?;
            let media = media_of(&got).ok_or(NoDownload::NoMedia)?;
            let bytes = media.bytes().ok_or(NoDownload::NoMedia)?;
            if bytes > most {
                return Err(NoDownload::TooBig { bytes, most }.into());
            }
            std::fs::create_dir_all(&folder)?;
            let path = folder.join(format!("{chat}-{message}-{}", file_name(&media, message)));
            // Downloaded before, whole: shown again without asking Telegram.
            if std::fs::metadata(&path).is_ok_and(|kept| bytes > 0 && kept.len() == bytes) {
                return Ok(path);
            }
            // A download that fails or runs out of time leaves no part of the file behind.
            let partial = Partial(&path);
            client.download_media(&got, &path).await?;
            std::mem::forget(partial);
            Ok(path)
        })
    }

    fn watch(&self, told: Told) -> Result<()> {
        let (client, updates) = {
            let mut connected = guard(&self.connected);
            let connected = connected.as_mut().context("not connected to Telegram")?;
            let updates = connected
                .updates
                .take()
                .context("Telegram's updates are watched already")?;
            (connected.client.clone(), updates)
        };
        self.runtime.spawn(Box::pin(async move {
            let configuration = UpdatesConfiguration { catch_up: false };
            let mut stream = match client.stream_updates(updates, configuration).await {
                Ok(stream) => stream,
                Err(error) => {
                    eprintln!("telegram: updates: {error}");
                    return;
                }
            };
            let mut wait = UPDATES_RETRY_FIRST;
            loop {
                match stream.next().await {
                    Ok(Update::NewMessage(message)) => {
                        wait = UPDATES_RETRY_FIRST;
                        let chat = chat_id(message.peer_id());
                        told(Arrival {
                            chat,
                            mine: message.outgoing(),
                            author: author_of(&message),
                            text: words_of(&message),
                        });
                    }
                    Ok(_) => wait = UPDATES_RETRY_FIRST,
                    // The connection was replaced or closed, or the session ended: no more news.
                    Err(InvocationError::Dropped(why)) => {
                        eprintln!("telegram: updates end: {why}");
                        return;
                    }
                    Err(InvocationError::Rpc(refused)) if refused.code == 401 => {
                        eprintln!("telegram: updates end: {refused}");
                        return;
                    }
                    // Most often the network is away (a laptop asleep): the stream keeps its place
                    // and asks Telegram for what it missed once a connection is made again.
                    Err(error) => {
                        eprintln!("telegram: updates: {error}; again in {}s", wait.as_secs());
                        tokio::time::sleep(wait).await;
                        wait = (wait * 2).min(UPDATES_RETRY_MOST);
                    }
                }
            }
        }));
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::{Asked, Partial};

    #[test]
    fn a_password_token_spent_by_a_try_without_answer_is_asked_for_again() {
        let mut asked: Asked<u8> = Asked::No;
        assert!(!asked.is_asked());
        assert_eq!(asked.take(), None);
        assert!(
            !asked.is_asked(),
            "taking from a question not asked asks nothing"
        );
        asked = Asked::Held(7);
        assert_eq!(asked.take(), Some(7), "the token held");
        // The try got no answer: nothing gave the token back.
        assert!(asked.is_asked(), "still asked");
        assert_eq!(asked.take(), None, "spent: a new one is asked for");
        assert!(asked.is_asked(), "and still asked, until a try ends it");
        asked = Asked::Held(8);
        assert_eq!(asked.take(), Some(8));
    }

    #[test]
    fn a_partial_file_is_removed_unless_its_download_ended() {
        let folder = tempfile::tempdir().expect("a folder");
        let failed = folder.path().join("failed.bin");
        std::fs::write(&failed, b"part").expect("written");
        drop(Partial(&failed));
        assert!(!failed.exists());
        let ended = folder.path().join("ended.bin");
        std::fs::write(&ended, b"whole").expect("written");
        std::mem::forget(Partial(&ended));
        assert_eq!(std::fs::read(&ended).expect("kept"), b"whole");
    }
}
