//! Telegram as the plugin sees it: the account, the chats and their messages. The views are made
//! from [`Telegram`]; [`crate::real::Real`] is grammers behind it, [`crate::fake::Fake`] a made-up
//! account for the tests (no network).

use std::path::{Path, PathBuf};

use anyhow::Result;

/// The person signed in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Me {
    pub name: String,
}

/// What a code given at sign-in came to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SignedIn {
    Me(Me),
    /// The account has a cloud password: asked next, with its hint.
    Password {
        hint: String,
    },
}

/// Why a sign-in step did not go: the ones the person can do something about apart.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refused {
    WrongCode,
    WrongPassword,
    /// The phone has no Telegram account: one is made only in Telegram's own apps.
    NoAccount,
    /// No code was asked for in this run (UnifyTerm was closed after it was sent).
    NoCodeAsked,
    /// The session kept cannot be read (not as the plugin wrote it).
    SessionUnreadable,
}

impl std::fmt::Display for Refused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::WrongCode => "wrong code",
            Self::WrongPassword => "wrong password",
            Self::NoAccount => "no account",
            Self::NoCodeAsked => "no code asked",
            Self::SessionUnreadable => "the session kept cannot be read",
        })
    }
}

impl std::error::Error for Refused {}

/// Telegram refused a message: it was not sent (another failure, a time out or a dropped
/// connection, may come after it was).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotSent(pub String);

impl std::fmt::Display for NotSent {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for NotSent {}

/// Telegram was not reached (not a refusal): the plugin says which in the person's language.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Unreached {
    /// No answer within so many seconds.
    NoAnswer { seconds: u64 },
    /// The connection could not be made or broke, in grammers' words.
    Failed(String),
}

impl std::fmt::Display for Unreached {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NoAnswer { seconds } => write!(f, "Telegram did not answer within {seconds}s"),
            Self::Failed(why) => f.write_str(why),
        }
    }
}

impl std::error::Error for Unreached {}

/// Why a message's media was not downloaded: the plugin says it in the person's language.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NoDownload {
    NoMessage(i32),
    /// The message holds nothing to download.
    NoMedia,
    TooBig {
        bytes: u64,
        most: u64,
    },
}

impl std::fmt::Display for NoDownload {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NoMessage(message) => write!(f, "no message {message} in the chat"),
            Self::NoMedia => f.write_str("the message has nothing to download"),
            Self::TooBig { bytes, most } => {
                write!(
                    f,
                    "the file has {bytes} bytes; at most {most} are downloaded"
                )
            }
        }
    }
}

impl std::error::Error for NoDownload {}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Person,
    Bot,
    /// The person's own chat ("Saved Messages").
    Saved,
    Group,
    Channel,
}

/// A chat of the person's list (a dialog), as Telegram orders them: pinned first, then by the
/// last message. Its marks are Telegram's own flags of a dialog, each a yes or no.
#[allow(clippy::struct_excessive_bools)]
#[derive(Debug, Clone, PartialEq)]
pub struct Chat {
    /// Telegram's id as its Bot API writes it (a group's and a channel's are below zero).
    pub id: i64,
    /// Empty for [`Kind::Saved`] (the plugin names it in the person's language) and for an account
    /// deleted (said as having no name).
    pub title: String,
    pub kind: Kind,
    pub unread: u32,
    /// Marked unread by the person (Telegram's "mark as unread").
    pub marked_unread: bool,
    pub muted: bool,
    pub pinned: bool,
    pub archived: bool,
    pub last: Option<Msg>,
}

/// A message of a chat.
#[derive(Debug, Clone, PartialEq)]
pub struct Msg {
    pub id: i32,
    pub chat: i64,
    /// Who wrote it; empty for the person's own, and for one with no name (an account deleted).
    pub author: String,
    pub mine: bool,
    /// In milliseconds.
    pub time: i64,
    /// Telegram's formatting as Markdown.
    pub text: String,
    pub media: Option<Media>,
    /// The words of the message it answers, when it answers one.
    pub quoted: Option<String>,
}

/// What a message holds besides words.
#[derive(Debug, Clone, PartialEq)]
pub enum Media {
    Photo {
        bytes: u64,
    },
    File {
        name: String,
        bytes: u64,
    },
    Voice {
        seconds: u64,
        bytes: u64,
    },
    Video {
        seconds: u64,
        bytes: u64,
    },
    Sticker {
        emoji: String,
    },
    /// A poll, a place, a contact, dice: said by its kind only.
    Other(OtherKind),
}

/// What a message holds that is said by its kind only.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OtherKind {
    Contact,
    Poll,
    Place,
    Dice,
    /// A kind the plugin does not name.
    Unknown,
}

impl Media {
    /// The size of what can be downloaded; none: nothing to download.
    pub fn bytes(&self) -> Option<u64> {
        match self {
            Self::Photo { bytes }
            | Self::File { bytes, .. }
            | Self::Voice { bytes, .. }
            | Self::Video { bytes, .. } => Some(*bytes),
            Self::Sticker { .. } | Self::Other(_) => None,
        }
    }
}

/// A new message, told by Telegram's updates.
#[derive(Debug, Clone, PartialEq)]
pub struct Arrival {
    pub chat: i64,
    pub mine: bool,
    pub author: String,
    pub text: String,
}

/// What is told of each arrival.
pub type Told = Box<dyn Fn(Arrival) + Send + Sync>;

/// Telegram, as the plugin asks it. Each call waits a bounded time and says so when it ends
/// without an answer.
pub trait Telegram: Send + Sync {
    /// Starts speaking to Telegram as the app `api_id`, from a session kept before (none: a new
    /// one). Again: the session before is let go.
    fn connect(&self, api_id: i32, kept: Option<&str>) -> Result<()>;
    /// The person the session is signed in as; none: not signed in. The first call after
    /// [`Telegram::connect`]: it makes the connection, so it may wait longer than a read.
    fn me(&self) -> Result<Option<Me>>;
    /// Asks Telegram to send a code to the person's other apps.
    fn request_code(&self, phone: &str, api_hash: &str) -> Result<()>;
    /// The code the person was sent ([`Refused`] when it is not right).
    fn sign_in(&self, code: &str) -> Result<SignedIn>;
    /// The cloud password, after [`SignedIn::Password`].
    fn password(&self, password: &str) -> Result<Me>;
    /// The session as kept between runs (its data centers and their keys), as JSON.
    fn kept(&self) -> Result<String>;
    /// Logs the session out at Telegram.
    fn sign_out(&self) -> Result<()>;
    /// The person's chats, at most `most`.
    fn chats(&self, most: usize) -> Result<Vec<Chat>>;
    /// The newest `count` messages of `chat`, oldest first.
    fn messages(&self, chat: i64, count: usize) -> Result<Vec<Msg>>;
    /// Sends `text` to `chat` as the person, answering `reply_to` when given.
    fn send(&self, chat: i64, text: &str, reply_to: Option<i32>) -> Result<()>;
    fn mark_read(&self, chat: i64) -> Result<()>;
    /// Downloads the media of a message into `folder` when it has at most `most` bytes: the file.
    fn download(&self, chat: i64, message: i32, folder: &Path, most: u64) -> Result<PathBuf>;
    /// Tells each new message from now on (in the background, until the process ends).
    fn watch(&self, told: Told) -> Result<()>;
}

/// The most bytes of a file's own name kept: a name's part may have 255 bytes on most file
/// systems, and the plugin puts the chat and the message before it.
const NAME_MOST: usize = 120;

/// `name` cut to [`NAME_MOST`] bytes at a character's end, its extension (up to 16 bytes) kept.
fn shortened_name(name: &str) -> String {
    if name.len() <= NAME_MOST {
        return name.to_owned();
    }
    let (stem, extension) = match name.rsplit_once('.') {
        Some((stem, extension)) if !stem.is_empty() && extension.len() <= 16 => {
            (stem, format!(".{extension}"))
        }
        _ => (name, String::new()),
    };
    let room = NAME_MOST - extension.len();
    let mut end = room.min(stem.len());
    while !stem.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}{extension}", stem[..end].trim_end())
}

/// A file name for a message's media: its own name when it has one (only its last part, with
/// letters, digits and `.-_ ` kept, others as `_`, at most 120 bytes), else by its kind and the
/// message.
pub fn file_name(media: &Media, message: i32) -> String {
    let named = match media {
        Media::File { name, .. } => {
            let last = name.rsplit(['/', '\\']).next().unwrap_or_default();
            let kept: String = last
                .chars()
                .map(|c| {
                    if c.is_alphanumeric() || matches!(c, '.' | '-' | '_' | ' ') {
                        c
                    } else {
                        '_'
                    }
                })
                .collect();
            let kept = shortened_name(kept.trim().trim_start_matches('.'));
            (!kept.is_empty()).then_some(kept)
        }
        _ => None,
    };
    named.unwrap_or_else(|| match media {
        Media::Photo { .. } => format!("photo-{message}.jpg"),
        Media::Voice { .. } => format!("voice-{message}.ogg"),
        Media::Video { .. } => format!("video-{message}.mp4"),
        _ => format!("file-{message}"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_is_named_by_its_last_part_cleaned_or_by_its_kind() {
        let file = |name: &str| Media::File {
            name: name.into(),
            bytes: 1,
        };
        assert_eq!(file_name(&file("report.pdf"), 7), "report.pdf");
        assert_eq!(file_name(&file("../../etc/passwd"), 7), "passwd");
        assert_eq!(file_name(&file("a\\b\\c:d?.txt"), 7), "c_d_.txt");
        assert_eq!(file_name(&file("..."), 7), "file-7", "nothing left");
        assert_eq!(file_name(&file(".hidden"), 7), "hidden");
        // A long name: cut at a character's end, its extension kept.
        let long = format!("{}.pdf", "报告".repeat(40));
        let cut = file_name(&file(&long), 7);
        assert!(
            cut.len() <= 120
                && cut.rsplit_once('.').map(|(_, extension)| extension) == Some("pdf")
                && cut.starts_with("报告"),
            "{cut}"
        );
        assert_eq!(cut.len(), 117 + 4 - 3, "{cut}");
        let plain = "a".repeat(200);
        assert_eq!(file_name(&file(&plain), 7), "a".repeat(120));
        assert_eq!(
            file_name(&file(&"x".repeat(120)), 7).len(),
            120,
            "120 stays"
        );
        assert_eq!(file_name(&Media::Photo { bytes: 1 }, 9), "photo-9.jpg");
        assert_eq!(
            file_name(
                &Media::Voice {
                    seconds: 1,
                    bytes: 1
                },
                3
            ),
            "voice-3.ogg"
        );
    }
}
