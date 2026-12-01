//! A JSON file in the plugin's folder: read back as it was written, or as nothing when it is
//! absent or unreadable (a plugin starts again from Feishu, GitHub or the feeds, not from an
//! error), and written whole or not at all.

use std::path::Path;

use anyhow::{Context as _, Result};
use serde::Serialize;
use serde::de::DeserializeOwned;

/// What `path` holds; the default when it is absent or not what `T` reads.
#[must_use]
pub fn load<T: DeserializeOwned + Default>(path: &Path) -> T {
    std::fs::read(path)
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

/// Writes `value` to `path` as JSON, whole or not at all ([`write_whole`]).
pub fn save<T: Serialize>(path: &Path, value: &T) -> Result<()> {
    write_whole(path, &serde_json::to_vec(value)?)
}

/// Writes `bytes` to `path`: to a file beside it first (named for this run, so two runs writing
/// the same file never share it), then put in its place, so a reader never sees half of it.
pub fn write_whole(path: &Path, bytes: &[u8]) -> Result<()> {
    if let Some(folder) = path.parent() {
        std::fs::create_dir_all(folder).with_context(|| format!("making {}", folder.display()))?;
    }
    let mut beside = path.as_os_str().to_owned();
    beside.push(format!(".{}.new", std::process::id()));
    let beside = std::path::PathBuf::from(beside);
    std::fs::write(&beside, bytes).with_context(|| format!("writing {}", beside.display()))?;
    std::fs::rename(&beside, path).with_context(|| format!("replacing {}", path.display()))
}
#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    #[test]
    fn what_is_written_is_read_back_and_nothing_else_breaks_it() {
        let folder = tempfile::tempdir().expect("a folder");
        let path = folder.path().join("deep").join("state.json");
        let absent: BTreeMap<String, u32> = load(&path);
        assert!(absent.is_empty());
        let mut kept = BTreeMap::new();
        kept.insert("a".to_owned(), 1_u32);
        save(&path, &kept).expect("written");
        assert_eq!(load::<BTreeMap<String, u32>>(&path), kept);
        std::fs::write(&path, b"{half").expect("broken");
        assert!(
            load::<BTreeMap<String, u32>>(&path).is_empty(),
            "unreadable: nothing"
        );
        let names: Vec<String> = std::fs::read_dir(path.parent().expect("folder"))
            .expect("listed")
            .map(|entry| {
                entry
                    .expect("entry")
                    .file_name()
                    .to_string_lossy()
                    .into_owned()
            })
            .collect();
        assert_eq!(names, ["state.json"], "nothing left beside it");
    }
}
