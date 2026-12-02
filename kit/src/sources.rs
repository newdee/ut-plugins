//! The person's own entries (UnifyTerm 0.21's `sources` component, `docs/plan-plugins.md` 15.2 in
//! UnifyTerm): the requests `sources/list`, `sources/add`, `sources/update`, `sources/remove`
//! read, and what they are answered with. What an entry is (a feed, a calendar) is the plugin's;
//! UnifyTerm draws the table and the forms, and keeps secret fields in its secrets.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use anyhow::{Result, bail};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::state;

/// A field's value as UnifyTerm gives it: words, or the name of a secret it keeps (the plugin
/// reads it with `secret/get`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FieldValue {
    Text(String),
    Secret(String),
}

impl FieldValue {
    /// The value as the protocol writes it.
    #[must_use]
    pub fn to_json(&self) -> Value {
        match self {
            Self::Text(text) => json!(text),
            Self::Secret(name) => json!({"secret": name}),
        }
    }

    /// The words, trimmed; empty for a secret.
    #[must_use]
    pub fn text(&self) -> &str {
        match self {
            Self::Text(text) => text.trim(),
            Self::Secret(_) => "",
        }
    }
}

/// What one of the requests asks: the view, the entry (`update`, `remove`, `decline`: the
/// proposal), the fields given (`add`, `update`, `propose`), the proposal an `add` takes and who
/// proposes (`propose`, as the agent names itself) (0.22).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Asked {
    pub view: String,
    pub id: Option<String>,
    pub fields: BTreeMap<String, FieldValue>,
    pub proposal: Option<String>,
    pub by: String,
}

impl Asked {
    /// Reads a request's params. A field neither words nor `{"secret": name}` is refused.
    pub fn read(params: &Value) -> Result<Self> {
        let view = params
            .get("view")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned();
        if view.is_empty() {
            bail!("no view");
        }
        let id = params
            .get("id")
            .and_then(Value::as_str)
            .filter(|id| !id.is_empty())
            .map(str::to_owned);
        let mut fields = BTreeMap::new();
        if let Some(given) = params.get("fields").and_then(Value::as_object) {
            for (name, value) in given {
                let value = match value {
                    Value::String(text) => FieldValue::Text(text.clone()),
                    Value::Object(secret) => match secret.get("secret").and_then(Value::as_str) {
                        Some(name) if !name.is_empty() => FieldValue::Secret(name.to_owned()),
                        _ => bail!("field {name:?} is neither words nor a secret's name"),
                    },
                    Value::Null => continue,
                    other => bail!("field {name:?} is neither words nor a secret's name: {other}"),
                };
                fields.insert(name.clone(), value);
            }
        }
        let proposal = params
            .get("proposal")
            .and_then(Value::as_str)
            .filter(|id| !id.is_empty())
            .map(str::to_owned);
        let by = crate::text::one_line(
            params
                .get("by")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .trim(),
        );
        Ok(Self {
            view,
            id,
            fields,
            proposal,
            by,
        })
    }

    /// The entry asked for (`update`, `remove`).
    pub fn id(&self) -> Result<&str> {
        match &self.id {
            Some(id) => Ok(id),
            None => bail!("no id"),
        }
    }

    /// A text field's words, trimmed (empty when absent or a secret).
    #[must_use]
    pub fn text(&self, field: &str) -> &str {
        self.fields.get(field).map_or("", FieldValue::text)
    }
}

/// Where an entry comes from: the settings (read only in the window) or added here.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum From {
    Settings,
    Here,
}

/// One entry of `sources/list`.
#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    pub id: String,
    pub fields: Vec<(String, FieldValue)>,
    pub from: From,
    /// How it is: words and a tone (`fine`, `waiting`, `wrong`).
    pub state: Option<(String, &'static str)>,
    /// When it was read last, in milliseconds.
    pub read: Option<i64>,
    /// How many things of it are kept (articles, events).
    pub count: Option<u64>,
}

impl Entry {
    #[must_use]
    pub fn to_json(&self) -> Value {
        let fields: Map<String, Value> = self
            .fields
            .iter()
            .map(|(name, value)| (name.clone(), value.to_json()))
            .collect();
        let mut entry = json!({
            "id": self.id,
            "fields": fields,
            "from": match self.from { From::Settings => "settings", From::Here => "here" },
        });
        if let Some((text, tone)) = &self.state {
            entry["state"] = json!({"text": text, "tone": tone});
        }
        if let Some(read) = self.read {
            entry["read"] = json!(read);
        }
        if let Some(count) = self.count {
            entry["count"] = json!(count);
        }
        entry
    }
}

/// `sources/list`'s answer: the entries, and the proposals waiting (0.22; none: left out).
#[must_use]
pub fn listed(entries: &[Entry], proposals: &[Proposal]) -> Value {
    let mut answer = json!({"sources": entries.iter().map(Entry::to_json).collect::<Vec<_>>()});
    if !proposals.is_empty() {
        answer["proposals"] = proposals
            .iter()
            .map(
                |proposal| json!({"id": proposal.id, "fields": proposal.fields, "by": proposal.by}),
            )
            .collect();
    }
    answer
}

/// The component of a sources view: its fields (as a form's), those that can be changed, and
/// whether agents may propose entries (0.22).
#[must_use]
pub fn component(fields: &Value, editable: &[&str], proposals: bool) -> Value {
    let mut component = json!({"type": "sources", "fields": fields, "editable": editable});
    if proposals {
        component["proposals"] = json!(true);
    }
    component
}

/// The most proposals kept waiting for one view: an agent cannot fill the view.
pub const PROPOSALS_MOST: usize = 50;

/// An entry an agent proposed, waiting for the person (`y` takes it to the add form, `n` declines).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Proposal {
    pub id: String,
    /// The fields as the agent gave them (words only: UnifyTerm takes no secret from an agent).
    pub fields: BTreeMap<String, String>,
    /// Who proposed it, as the agent named itself.
    pub by: String,
    /// When, in milliseconds.
    pub at: i64,
}

/// The proposals of a plugin's sources views, kept in a file of its folder: the run for agents
/// writes them, the window's shows them (two processes; each change reads the file first).
#[derive(Debug, Clone)]
pub struct Proposals {
    path: PathBuf,
}

type Kept = BTreeMap<String, Vec<Proposal>>;

impl Proposals {
    #[must_use]
    pub fn at(path: PathBuf) -> Self {
        Self { path }
    }

    /// The proposals of `view`, oldest first.
    #[must_use]
    pub fn of(&self, view: &str) -> Vec<Proposal> {
        let mut kept: Kept = state::load(&self.path);
        kept.remove(view).unwrap_or_default()
    }

    /// Keeps a proposal: its id, or none when `view` has [`PROPOSALS_MOST`] waiting.
    pub fn add(
        &self,
        view: &str,
        fields: BTreeMap<String, String>,
        by: &str,
    ) -> Result<Option<String>> {
        self.changed(|kept| {
            let waiting = kept.entry(view.to_owned()).or_default();
            if waiting.len() >= PROPOSALS_MOST {
                return (None, false);
            }
            let id = new_id();
            waiting.push(Proposal {
                id: id.clone(),
                fields,
                by: by.to_owned(),
                at: now_ms(),
            });
            (Some(id), true)
        })
    }

    /// Lets the proposal `id` of `view` go (declined, or taken): whether it was there.
    pub fn remove(&self, view: &str, id: &str) -> Result<bool> {
        self.changed(|kept| {
            let Some(waiting) = kept.get_mut(view) else {
                return (false, false);
            };
            let before = waiting.len();
            waiting.retain(|proposal| proposal.id != id);
            if waiting.len() == before {
                return (false, false);
            }
            if waiting.is_empty() {
                kept.remove(view);
            }
            (true, true)
        })
    }

    /// Reads the file, lets `change` change it, and writes it when `change` says so, with the
    /// file's lock held: the window's run and the runs for agents (other processes) each change
    /// it whole, never one over another's change.
    fn changed<T>(&self, change: impl FnOnce(&mut Kept) -> (T, bool)) -> Result<T> {
        let _held = Lock::take(&self.path)?;
        let mut kept: Kept = state::load(&self.path);
        let (answer, write) = change(&mut kept);
        if write {
            state::save(&self.path, &kept)?;
        }
        Ok(answer)
    }

    /// Reads the file each `every` on a thread of its own, and calls `told` with each proposal that
    /// was not there before (by view): the window's run tells the person of those the run for
    /// agents keeps. Those there when it begins are not told. (Read whole each time, not by its
    /// time: a file's time is too coarse on some disks, and the file is small.)
    pub fn watch(self, every: Duration, told: impl Fn(&str, &Proposal) + Send + 'static) {
        let mut known = ids(&state::load(&self.path));
        std::thread::spawn(move || {
            loop {
                std::thread::sleep(every);
                let kept: Kept = state::load(&self.path);
                for (view, waiting) in &kept {
                    for proposal in waiting
                        .iter()
                        .filter(|proposal| !known.contains(&proposal.id))
                    {
                        told(view, proposal);
                    }
                }
                known = ids(&kept);
            }
        });
    }
}

/// How long a change waits for another to let the file go.
const LOCK_WAIT: Duration = Duration::from_secs(3);
/// A lock this old was left by a run that ended while it held it: taken over.
const LOCK_STALE: Duration = Duration::from_secs(10);

/// `<file>.lock` beside a file, made only if absent (by one run at a time, of any process), and
/// deleted when let go.
struct Lock {
    path: PathBuf,
}

impl Lock {
    fn take(file: &std::path::Path) -> Result<Self> {
        let mut name = file.as_os_str().to_owned();
        name.push(".lock");
        let path = PathBuf::from(name);
        if let Some(folder) = path.parent() {
            std::fs::create_dir_all(folder)?;
        }
        let began = std::time::Instant::now();
        loop {
            match std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&path)
            {
                Ok(_) => return Ok(Self { path }),
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                    let stale = std::fs::metadata(&path)
                        .and_then(|meta| meta.modified())
                        .ok()
                        .and_then(|at| at.elapsed().ok())
                        .is_some_and(|age| age > LOCK_STALE);
                    if stale {
                        let _ = std::fs::remove_file(&path);
                        continue;
                    }
                    if began.elapsed() > LOCK_WAIT {
                        bail!("{} is held by another run", path.display());
                    }
                    std::thread::sleep(Duration::from_millis(5));
                }
                // On Windows a lock just let go is "delete pending" while another run looks at
                // it, and making it again is refused as not allowed: busy, for a moment. Not
                // allowed for longer than the wait: said as it is.
                Err(error)
                    if error.kind() == std::io::ErrorKind::PermissionDenied
                        && began.elapsed() <= LOCK_WAIT =>
                {
                    std::thread::sleep(Duration::from_millis(5));
                }
                Err(error) => {
                    return Err(
                        anyhow::Error::new(error).context(format!("making {}", path.display()))
                    );
                }
            }
        }
    }
}

impl Drop for Lock {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

fn ids(kept: &Kept) -> BTreeSet<String> {
    kept.values()
        .flatten()
        .map(|proposal| proposal.id.clone())
        .collect()
}

/// The words of each field of a proposal, as `propose` gives them (secrets are not taken).
#[must_use]
pub fn texts(fields: &BTreeMap<String, FieldValue>) -> BTreeMap<String, String> {
    fields
        .iter()
        .filter_map(|(name, value)| match value {
            FieldValue::Text(text) => Some((name.clone(), text.trim().to_owned())),
            FieldValue::Secret(_) => None,
        })
        .collect()
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| {
            i64::try_from(since.as_millis()).unwrap_or(i64::MAX)
        })
}

/// 12 hex characters, new each time (the time, the process, a count).
fn new_id() -> String {
    static MADE: AtomicU64 = AtomicU64::new(0);
    let now = u64::try_from(now_ms()).unwrap_or_default();
    let mixed = now.wrapping_mul(0x9e37_79b9_7f4a_7c15)
        ^ (u64::from(std::process::id()) << 20)
        ^ MADE.fetch_add(1, Ordering::Relaxed).rotate_left(41);
    format!("{:012x}", mixed & 0xffff_ffff_ffff)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requests_are_read_with_their_fields() {
        let asked = Asked::read(&json!({"view": "feeds", "id": "ab12",
            "fields": {"url": " https://e.com/feed ", "link": {"secret": "url:Home"}, "gone": null}}))
        .expect("read");
        assert_eq!(asked.view, "feeds");
        assert_eq!(asked.id().expect("an id"), "ab12");
        assert_eq!(asked.text("url"), "https://e.com/feed", "trimmed");
        assert_eq!(
            asked.fields.get("link"),
            Some(&FieldValue::Secret("url:Home".into()))
        );
        assert_eq!(asked.text("link"), "", "a secret has no words");
        assert_eq!(asked.text("absent"), "");
        assert!(!asked.fields.contains_key("gone"), "null: not given");

        let bare = Asked::read(&json!({"view": "feeds"})).expect("read");
        assert!(bare.fields.is_empty() && bare.id().is_err());
        let empty = Asked::read(&json!({"view": "feeds", "id": ""})).expect("read");
        assert!(empty.id().is_err(), "an empty id is none");
        for odd in [
            json!({}),
            json!({"view": ""}),
            json!({"view": "v", "fields": {"a": 5}}),
            json!({"view": "v", "fields": {"a": {"secret": ""}}}),
            json!({"view": "v", "fields": {"a": {}}}),
        ] {
            assert!(Asked::read(&odd).is_err(), "{odd}");
        }
    }

    #[test]
    fn entries_are_answered_as_the_protocol_writes_them() {
        let entries = [
            Entry {
                id: "1".into(),
                fields: vec![
                    ("url".into(), FieldValue::Text("https://e.com".into())),
                    ("link".into(), FieldValue::Secret("url:Home".into())),
                ],
                from: From::Here,
                state: Some(("ok".into(), "fine")),
                read: Some(5),
                count: Some(3),
            },
            Entry {
                id: "2".into(),
                fields: vec![],
                from: From::Settings,
                state: None,
                read: None,
                count: None,
            },
        ];
        assert_eq!(
            listed(&entries, &[]),
            json!({"sources": [
                {"id": "1", "fields": {"url": "https://e.com", "link": {"secret": "url:Home"}}, "from": "here",
                 "state": {"text": "ok", "tone": "fine"}, "read": 5, "count": 3},
                {"id": "2", "fields": {}, "from": "settings"}
            ]}),
            "what is not known is left out"
        );
        let proposal = Proposal {
            id: "p1".into(),
            fields: BTreeMap::from([("url".to_owned(), "https://f.com".to_owned())]),
            by: "Claude".into(),
            at: 7,
        };
        assert_eq!(
            listed(&[], std::slice::from_ref(&proposal))["proposals"],
            json!([{"id": "p1", "fields": {"url": "https://f.com"}, "by": "Claude"}]),
            "when it was is the plugin's"
        );
        assert_eq!(
            component(&json!([{"id": "url"}]), &["name"], false),
            json!({"type": "sources", "fields": [{"id": "url"}], "editable": ["name"]})
        );
        assert_eq!(component(&json!([]), &[], true)["proposals"], json!(true));
    }

    #[test]
    fn a_proposal_and_who_proposes_are_read() {
        let asked = Asked::read(&json!({"view": "feeds", "fields": {"url": "https://e.com"},
            "proposal": "p1", "by": " Claude\nCode "}))
        .expect("read");
        assert_eq!(asked.proposal.as_deref(), Some("p1"));
        assert_eq!(asked.by, "Claude Code", "on one line");
        let bare = Asked::read(&json!({"view": "feeds", "proposal": ""})).expect("read");
        assert_eq!((bare.proposal, bare.by.as_str()), (None, ""));
        let fields = BTreeMap::from([
            ("url".to_owned(), FieldValue::Text(" https://e.com ".into())),
            ("link".to_owned(), FieldValue::Secret("s".into())),
        ]);
        assert_eq!(
            texts(&fields),
            BTreeMap::from([("url".to_owned(), "https://e.com".to_owned())]),
            "words trimmed, no secret"
        );
    }

    #[test]
    fn proposals_are_kept_by_view_let_go_and_held_to_a_most() {
        let folder = tempfile::tempdir().expect("a folder");
        let kept = Proposals::at(folder.path().join("proposals.json"));
        assert_eq!(kept.of("feeds"), Vec::<Proposal>::new());
        let field = |url: &str| BTreeMap::from([("url".to_owned(), url.to_owned())]);
        let one = kept
            .add("feeds", field("a"), "x")
            .expect("kept")
            .expect("room");
        let two = kept
            .add("feeds", field("b"), "y")
            .expect("kept")
            .expect("room");
        kept.add("calendars", field("c"), "z")
            .expect("kept")
            .expect("room");
        assert_ne!(one, two);
        assert_eq!(one.len(), 12);
        let feeds: Vec<String> = kept.of("feeds").into_iter().map(|p| p.by).collect();
        assert_eq!(feeds, ["x", "y"], "oldest first, by view");
        assert!(kept.remove("feeds", &one).expect("saved"));
        assert!(!kept.remove("feeds", &one).expect("saved"), "gone already");
        assert!(!kept.remove("nowhere", &two).expect("saved"));
        assert_eq!(kept.of("feeds").len(), 1);
        assert_eq!(kept.of("calendars").len(), 1, "another view's stay");
        for n in 1..PROPOSALS_MOST {
            kept.add("feeds", field(&n.to_string()), "x")
                .expect("kept")
                .expect("room");
        }
        assert_eq!(
            kept.add("feeds", field("more"), "x").expect("read"),
            None,
            "full"
        );
        assert_eq!(kept.of("feeds").len(), PROPOSALS_MOST);
    }

    #[test]
    fn writers_at_once_lose_nothing_and_an_old_lock_is_taken_over() {
        let folder = tempfile::tempdir().expect("a folder");
        let path = folder.path().join("proposals.json");
        let writers: Vec<_> = (0..4)
            .map(|writer| {
                let path = path.clone();
                std::thread::spawn(move || {
                    let kept = Proposals::at(path);
                    for n in 0..10 {
                        let field = BTreeMap::from([("url".to_owned(), format!("{writer}-{n}"))]);
                        kept.add("feeds", field, "x").expect("kept").expect("room");
                    }
                })
            })
            .collect();
        for writer in writers {
            writer.join().expect("joined");
        }
        let kept = Proposals::at(path.clone());
        assert_eq!(kept.of("feeds").len(), 40, "each of 4 × 10 kept");
        assert_eq!(
            names_in(folder.path()),
            ["proposals.json"],
            "no lock or file being written left"
        );

        // A lock left by a run that ended: taken over once old.
        let lock = folder.path().join("proposals.json.lock");
        let held = std::fs::File::create(&lock).expect("a lock");
        held.set_modified(std::time::SystemTime::now() - Duration::from_secs(60))
            .expect("made old");
        drop(held);
        let id = kept
            .add("feeds", BTreeMap::new(), "x")
            .expect("kept")
            .expect("room");
        assert!(kept.remove("feeds", &id).expect("removed"));
        assert!(!lock.exists());
    }

    fn names_in(folder: &std::path::Path) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(folder)
            .expect("listed")
            .map(|entry| {
                entry
                    .expect("entry")
                    .file_name()
                    .to_string_lossy()
                    .into_owned()
            })
            .collect();
        names.sort();
        names
    }

    #[test]
    fn the_watch_tells_each_new_proposal_once_and_not_those_there_before() {
        let folder = tempfile::tempdir().expect("a folder");
        let path = folder.path().join("proposals.json");
        let kept = Proposals::at(path.clone());
        let field = BTreeMap::from([("url".to_owned(), "a".to_owned())]);
        kept.add("feeds", field.clone(), "before").expect("kept");
        let (tell, told) = std::sync::mpsc::channel();
        Proposals::at(path).watch(Duration::from_millis(20), move |view, proposal| {
            let _ = tell.send(format!("{view}:{}", proposal.by));
        });
        std::thread::sleep(Duration::from_millis(60));
        let id = kept
            .add("feeds", field.clone(), "agent")
            .expect("kept")
            .expect("room");
        assert_eq!(
            told.recv_timeout(Duration::from_secs(5)).expect("told"),
            "feeds:agent"
        );
        kept.remove("feeds", &id).expect("removed");
        kept.add("calendars", field, "other")
            .expect("kept")
            .expect("room");
        assert_eq!(
            told.recv_timeout(Duration::from_secs(5)).expect("told"),
            "calendars:other"
        );
        std::thread::sleep(Duration::from_millis(100));
        assert!(
            told.try_recv().is_err(),
            "each once; the one there before never"
        );
    }
}
