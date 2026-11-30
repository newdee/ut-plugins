//! What two runs of the plugin share through its folder (`dataDir`): the one UnifyTerm's window
//! starts, and the one `ut mcp` starts for an agent's tools. Drafts an agent writes are read by
//! the window's run (shown under the chat, sent by the person); messages an agent sent are marked.
//!
//! A draft is a file of its own (`drafts/<chat>.txt`), so two runs never write the same file at
//! once over each other's other drafts.

use std::collections::HashSet;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use anyhow::{Context as _, Result, bail};

/// The longest chat id taken: Feishu's are `oc_` and 32 hex digits.
const CHAT_ID_MOST: usize = 64;

/// A chat id as a file name: letters, digits, `_` and `-` only, so it names a file in the folder
/// and nothing else.
pub fn chat_id(id: &str) -> Result<&str> {
    // Feishu's chat ids start `oc_`: that also keeps out a Windows device name (`COM1`).
    let fine = id.len() > "oc_".len()
        && id.starts_with("oc_")
        && id.len() <= CHAT_ID_MOST
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-');
    if !fine {
        bail!("{id:?} is not a chat id (oc_…)");
    }
    Ok(id)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Store {
    folder: PathBuf,
}

impl Store {
    pub fn new(folder: &Path) -> Self {
        Self {
            folder: folder.to_path_buf(),
        }
    }

    fn draft_path(&self, chat: &str) -> Result<PathBuf> {
        Ok(self
            .folder
            .join("drafts")
            .join(format!("{}.txt", chat_id(chat)?)))
    }

    /// The draft of `chat`, if one is kept.
    pub fn draft(&self, chat: &str) -> Option<String> {
        let text = std::fs::read_to_string(self.draft_path(chat).ok()?).ok()?;
        (!text.trim().is_empty()).then_some(text)
    }

    /// Keeps `text` as the draft of `chat`, in place of one before.
    pub fn set_draft(&self, chat: &str, text: &str) -> Result<()> {
        let path = self.draft_path(chat)?;
        write_whole(&path, text.as_bytes())
    }

    /// The person sent a reply in `chat`: its draft is done with.
    pub fn clear_draft(&self, chat: &str) {
        if let Ok(path) = self.draft_path(chat)
            && let Err(error) = std::fs::remove_file(&path)
            && error.kind() != std::io::ErrorKind::NotFound
        {
            eprintln!("feishu: removing {}: {error}", path.display());
        }
    }

    /// The chats whose drafts changed after `since`, and the latest change.
    pub fn drafts_changed(&self, since: SystemTime) -> (Vec<String>, SystemTime) {
        let mut chats = Vec::new();
        let mut latest = since;
        let Ok(entries) = std::fs::read_dir(self.folder.join("drafts")) else {
            return (chats, latest);
        };
        for entry in entries.flatten() {
            let Ok(modified) = entry.metadata().and_then(|meta| meta.modified()) else {
                continue;
            };
            let name = entry.file_name().to_string_lossy().into_owned();
            let Some(chat) = name.strip_suffix(".txt") else {
                continue;
            };
            if modified > since {
                chats.push(chat.to_owned());
                latest = latest.max(modified);
            }
        }
        chats.sort();
        (chats, latest)
    }

    /// An agent sent message `id`: written down, a line each.
    pub fn sent_by_agent(&self, id: &str) -> Result<()> {
        let path = self.folder.join("agent-sent.txt");
        std::fs::create_dir_all(&self.folder)
            .with_context(|| format!("making {}", self.folder.display()))?;
        let mut file = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)
            .with_context(|| format!("opening {}", path.display()))?;
        // One write of the whole line: two runs adding at once never mix their lines.
        file.write_all(format!("{id}\n").as_bytes())
            .with_context(|| format!("writing {}", path.display()))
    }

    /// The messages agents sent.
    pub fn agent_sent(&self) -> HashSet<String> {
        std::fs::read_to_string(self.folder.join("agent-sent.txt"))
            .unwrap_or_default()
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .map(str::to_owned)
            .collect()
    }
}

/// Writes a file whole or not at all (a new file, then renamed over the old).
pub fn write_whole(path: &Path, bytes: &[u8]) -> Result<()> {
    if let Some(folder) = path.parent() {
        std::fs::create_dir_all(folder).with_context(|| format!("making {}", folder.display()))?;
    }
    // A name of this run's own: two runs writing the same file never share the new one.
    let mut new = path.as_os_str().to_owned();
    new.push(format!(".{}.new", std::process::id()));
    let new = PathBuf::from(new);
    std::fs::write(&new, bytes).with_context(|| format!("writing {}", new.display()))?;
    std::fs::rename(&new, path).with_context(|| format!("replacing {}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_chat_id_names_a_file_in_the_folder_and_nothing_else() {
        assert!(chat_id("oc_0123456789abcdef").is_ok());
        for bad in ["oc_", "COM1", "NUL", "ou_123"] {
            assert!(chat_id(bad).is_err(), "{bad:?}: not oc_…");
        }
        for bad in [
            "",
            "../state",
            "oc_1/x",
            "oc_1\\x",
            "a b",
            "oc_1.txt",
            &"a".repeat(65),
        ] {
            assert!(chat_id(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn a_draft_is_kept_replaced_cleared_and_told_when_changed() {
        let folder = tempfile::tempdir().expect("a folder");
        let store = Store::new(folder.path());
        assert_eq!(store.draft("oc_1"), None);
        let before = SystemTime::now() - std::time::Duration::from_secs(5);
        store.set_draft("oc_1", "first").expect("kept");
        store.set_draft("oc_1", "second").expect("replaced");
        assert_eq!(store.draft("oc_1").as_deref(), Some("second"));
        let (changed, latest) = store.drafts_changed(before);
        assert_eq!(changed, ["oc_1"]);
        assert!(
            store.drafts_changed(latest).0.is_empty(),
            "nothing after the latest"
        );
        store.clear_draft("oc_1");
        assert_eq!(store.draft("oc_1"), None);
        assert!(
            store.set_draft("../x", "y").is_err(),
            "no file outside the drafts"
        );
        store.set_draft("oc_2", "  \n").expect("kept");
        assert_eq!(store.draft("oc_2"), None, "a blank draft is none");
    }

    #[test]
    fn what_agents_sent_is_written_down() {
        let folder = tempfile::tempdir().expect("a folder");
        let store = Store::new(&folder.path().join("deep"));
        assert!(store.agent_sent().is_empty());
        store.sent_by_agent("om_1").expect("written");
        store.sent_by_agent("om_2").expect("written");
        let sent = store.agent_sent();
        assert!(sent.contains("om_1") && sent.contains("om_2") && sent.len() == 2);
    }
}
