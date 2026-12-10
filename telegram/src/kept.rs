//! What is kept in the plugin's folder: the account (its phone, app id and the name of the secret
//! UnifyTerm keeps its api hash under; never the session, which is a UnifyTerm secret), the drafts
//! agents leave (a file a chat, read by the window's run), and the media downloaded (a week).

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use anyhow::{Context as _, Result, bail};
use serde::{Deserialize, Serialize};

/// How long downloaded media are kept.
const MEDIA_KEPT: Duration = Duration::from_hours(7 * 24);

#[derive(Serialize, Deserialize, Debug, Clone, Default, PartialEq, Eq)]
pub struct Account {
    pub phone: String,
    pub api_id: i32,
    /// The secret UnifyTerm keeps the api hash under.
    pub api_hash: String,
    /// The person's name, once signed in.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub name: String,
}

impl Account {
    fn path(folder: &Path) -> PathBuf {
        folder.join("account.json")
    }

    /// The account kept; none when there is none, or it cannot be read.
    pub fn load(folder: &Path) -> Option<Self> {
        let account: Option<Self> = ut_plugin_kit::state::load(&Self::path(folder));
        account.filter(|account| account.api_id > 0 && !account.phone.is_empty())
    }

    pub fn save(&self, folder: &Path) -> Result<()> {
        ut_plugin_kit::state::save(&Self::path(folder), &Some(self))
    }

    pub fn remove(folder: &Path) -> Result<()> {
        match std::fs::remove_file(Self::path(folder)) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
                Err(error).context("removing the account")
            }
            _ => Ok(()),
        }
    }
}

/// A phone number as given (spaces, dashes, brackets dropped): `+` and digits; none when it has
/// fewer than 5 digits or anything else.
pub fn phone(given: &str) -> Option<String> {
    let kept: String = given
        .trim()
        .chars()
        .filter(|c| !matches!(c, ' ' | '-' | '(' | ')' | '.'))
        .collect();
    let digits = kept.strip_prefix('+').unwrap_or(&kept);
    let fine = (5..=20).contains(&digits.len()) && digits.chars().all(|c| c.is_ascii_digit());
    fine.then_some(kept)
}

/// A phone number with its middle digits as dots: the first two and the last two shown.
pub fn masked(phone: &str) -> String {
    let plus = phone.starts_with('+');
    let digits: Vec<char> = phone.chars().filter(char::is_ascii_digit).collect();
    let shown: String = if digits.len() <= 4 {
        "•".repeat(digits.len())
    } else {
        let head: String = digits[..2].iter().collect();
        let tail: String = digits[digits.len() - 2..].iter().collect();
        format!("{head}{}{tail}", "•".repeat(digits.len() - 4))
    };
    if plus { format!("+{shown}") } else { shown }
}

/// The drafts agents leave, a file a chat (`drafts/<chat>.txt`), so that two runs never write
/// one file over the other's other drafts.
#[derive(Debug, Clone)]
pub struct Drafts {
    folder: PathBuf,
}

impl Drafts {
    pub fn new(folder: &Path) -> Self {
        Self {
            folder: folder.join("drafts"),
        }
    }

    /// A chat's id names its file: a number only (Telegram's ids), so it names nothing else.
    fn path(&self, chat: i64) -> PathBuf {
        self.folder.join(format!("{chat}.txt"))
    }

    pub fn of(&self, chat: i64) -> Option<String> {
        let text = std::fs::read_to_string(self.path(chat)).ok()?;
        (!text.trim().is_empty()).then_some(text)
    }

    pub fn set(&self, chat: i64, text: &str) -> Result<()> {
        ut_plugin_kit::state::write_whole(&self.path(chat), text.as_bytes())
    }

    pub fn clear(&self, chat: i64) {
        let path = self.path(chat);
        if let Err(error) = std::fs::remove_file(&path)
            && error.kind() != std::io::ErrorKind::NotFound
        {
            eprintln!("telegram: removing {}: {error}", path.display());
        }
    }

    /// The chats whose drafts changed after `since` (written or removed), and the time to look
    /// from next.
    pub fn changed(&self, since: SystemTime, known: &mut Vec<i64>) -> (Vec<i64>, SystemTime) {
        let mut latest = since;
        let mut now: Vec<i64> = Vec::new();
        let mut changed = Vec::new();
        if let Ok(entries) = std::fs::read_dir(&self.folder) {
            for entry in entries.flatten() {
                let name = entry.file_name();
                let Some(chat) = name
                    .to_str()
                    .and_then(|name| name.strip_suffix(".txt"))
                    .and_then(|id| id.parse::<i64>().ok())
                else {
                    continue;
                };
                now.push(chat);
                let at = entry.metadata().and_then(|meta| meta.modified()).ok();
                if let Some(at) = at
                    && at > since
                {
                    changed.push(chat);
                    latest = latest.max(at);
                }
            }
        }
        changed.extend(known.iter().filter(|chat| !now.contains(chat)));
        now.sort_unstable();
        *known = now;
        changed.sort_unstable();
        changed.dedup();
        (changed, latest)
    }
}

/// Removes what the plugin keeps of an account besides the account itself: its drafts and the
/// files downloaded.
pub fn forget(folder: &Path) -> Result<()> {
    for kept in [folder.join("drafts"), media_folder(folder)] {
        match std::fs::remove_dir_all(&kept) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
                return Err(error).with_context(|| format!("removing {}", kept.display()));
            }
            _ => {}
        }
    }
    Ok(())
}

/// Where media are downloaded.
pub fn media_folder(folder: &Path) -> PathBuf {
    folder.join("media")
}

/// Removes media downloaded more than a week ago.
pub fn clear_old_media(folder: &Path) {
    let Ok(entries) = std::fs::read_dir(media_folder(folder)) else {
        return;
    };
    for entry in entries.flatten() {
        let old = entry
            .metadata()
            .and_then(|meta| meta.modified())
            .ok()
            .and_then(|at| at.elapsed().ok())
            .is_some_and(|age| age > MEDIA_KEPT);
        if old && entry.path().is_file() {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

/// The folder, or why there is none.
pub fn needed(folder: Option<&Path>, why: &str) -> Result<PathBuf> {
    match folder {
        Some(folder) => Ok(folder.to_path_buf()),
        None => bail!("{why}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_phone_keeps_plus_and_digits_and_is_masked_in_the_middle() {
        assert_eq!(
            phone(" +44 (7700) 900-123 ").as_deref(),
            Some("+447700900123")
        );
        assert_eq!(phone("8613800000000").as_deref(), Some("8613800000000"));
        for odd in [
            "",
            "+",
            "1234",
            "+44 7700 ext 1",
            "++4477009",
            "12345678901234567890123",
        ] {
            assert_eq!(phone(odd), None, "{odd:?}");
        }
        assert_eq!(masked("+447700900123"), "+44••••••••23");
        assert_eq!(masked("12345"), "12•45");
        assert_eq!(masked("1234"), "••••");
        assert_eq!(masked(""), "");
    }

    #[test]
    fn an_account_is_kept_read_back_and_removed() {
        let folder = tempfile::tempdir().expect("a folder");
        assert_eq!(Account::load(folder.path()), None);
        let account = Account {
            phone: "+15550001234".into(),
            api_id: 12345,
            api_hash: "sources:account:api_hash".into(),
            name: String::new(),
        };
        account.save(folder.path()).expect("saved");
        assert_eq!(Account::load(folder.path()), Some(account));
        Account::remove(folder.path()).expect("removed");
        Account::remove(folder.path()).expect("removed twice: nothing to do");
        assert_eq!(Account::load(folder.path()), None);
        std::fs::write(folder.path().join("account.json"), "{broken").expect("written");
        assert_eq!(Account::load(folder.path()), None, "a broken file: none");
    }

    #[test]
    fn drafts_are_kept_a_file_a_chat_and_their_changes_found() {
        let folder = tempfile::tempdir().expect("a folder");
        let drafts = Drafts::new(folder.path());
        let start = SystemTime::now() - Duration::from_secs(5);
        let mut known = Vec::new();
        assert_eq!(drafts.changed(start, &mut known).0, Vec::<i64>::new());
        drafts.set(-1001, "hello").expect("kept");
        drafts.set(42, "  ").expect("kept");
        assert_eq!(drafts.of(-1001).as_deref(), Some("hello"));
        assert_eq!(drafts.of(42), None, "only spaces: none");
        let (changed, at) = drafts.changed(start, &mut known);
        assert_eq!(changed, [-1001, 42]);
        assert_eq!(
            drafts.changed(at, &mut known).0,
            Vec::<i64>::new(),
            "nothing since"
        );
        drafts.clear(-1001);
        drafts.clear(-1001);
        assert_eq!(
            drafts.changed(at, &mut known).0,
            [-1001],
            "a draft removed is a change"
        );
    }
}
