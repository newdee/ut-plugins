//! UnifyTerm's files plugin: the person's folders walked with the keys, a file's text beside
//! it, a folder edited as text and synced (as mini.files), copies, moves and the trash for many
//! at once, a terminal or an editor where they are. Agents read the folder the window shows and
//! the paths the person gives them; nothing an agent asks writes.
//!
//! The design: `docs/design-files.md`.

mod edit;
mod git;
mod listing;
mod ops;
mod places;
mod preview;
mod search;
mod tools;
mod words;

use std::collections::{BTreeSet, VecDeque};
use std::ffi::OsStr;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use anyhow::{Context as _, Result, bail};
use base64::Engine as _;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use ut_plugin_kit::command::Program;
use ut_plugin_kit::kept::Kept as KeptFile;
use ut_plugin_kit::rpc::{self, Hello, Peer, Refusal, StartedFor};
use ut_plugin_kit::text::{by_count, one_line, shortened};

use crate::edit::{Change, Listed};
use crate::listing::{Bounds, Entry, Kind};
use crate::places::{Place, Theirs};
use crate::words::Words;

pub const FILES: &str = "files";
pub const PLACES: &str = "places";
pub const FOUND: &str = "found";
const VIEW_FILE: &str = "view.json";
pub const CURRENT_FILE: &str = "current.json";
const RECENT_FILE: &str = "recent.json";
/// Between the parts of a found row's id.
const SEP: char = '\u{1f}';
/// Files the filters Recent and Large show, and the walk under the folder.
const RANKED_MOST: usize = 200;
const RANKED_BOUNDS: Bounds = Bounds {
    looked: 20_000,
    within: Duration::from_secs(5),
};
/// How long a walk's result is kept before it is walked again.
const RANKED_KEPT: Duration = Duration::from_secs(10);
const FOUND_MOST: usize = 500;
/// The room beside a table its details take, where they show a file (UnifyTerm 0.40).
const DETAILS_SHARE: f64 = 0.5;
/// Lines shown above and below a line found.
const FOUND_SIDE: usize = 5;
const RECENT_MOST: usize = 10;
/// Edits kept to read a submitted form against (a form opened before the folder changed).
const EDITS_KEPT: usize = 16;
/// Changes named in the question before a sync.
const ASKED_MOST: usize = 30;
const SAID_MOST: usize = 300;

/// What the files view shows, kept for the next run.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct Shown {
    folder: Option<PathBuf>,
    hidden: Option<bool>,
}

/// What agents read with `files_current`, written by the window's run.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Current {
    pub folder: Option<PathBuf>,
    pub cursor: Option<String>,
    pub filter: Option<String>,
    pub given: Vec<PathBuf>,
    pub written: i64,
}

/// A folder's edit as the form was filled: the header that names it, and the entries it lists.
#[derive(Debug, Clone)]
struct Snapshot {
    token: u64,
    folder: PathBuf,
    header: String,
    /// Why it cannot be edited: too many entries, a name no line can hold, unreadable.
    entries: std::result::Result<Vec<Listed>, String>,
    /// The names it does not list (hidden ones, while hidden): no change may take them.
    unlisted: Vec<String>,
    /// Every name in the folder when it was made: an edit or a sync of a folder changed since
    /// is refused, so every change is checked against the folder it is done in. None: it could
    /// not be read (the form says why).
    every: Option<BTreeSet<String>>,
}

#[derive(Debug, Clone)]
struct Pending {
    folder: PathBuf,
    changes: Vec<Change>,
    every: Option<BTreeSet<String>>,
}

/// Every name in `folder`, hidden ones too, none looked at (cheap enough for each list). The
/// one rule for "the folder changed": the form is made again on it, and an edit or a sync of a
/// form made before is refused on it.
fn every_name(folder: &Path) -> Option<BTreeSet<String>> {
    let names = std::fs::read_dir(folder).ok()?;
    Some(
        names
            .filter_map(Result::ok)
            .map(|found| found.file_name().to_string_lossy().into_owned())
            .collect(),
    )
}

#[derive(Debug, Default)]
struct FoundState {
    words: String,
    by_content: bool,
    folder: PathBuf,
    running: bool,
    found: search::Found,
}

/// A walk kept: the folder, hidden ones in it or not, by size or by time, when, what it found.
type Ranked = (PathBuf, bool, bool, Instant, listing::Walked);

#[derive(Debug, Default, Serialize, Deserialize)]
struct Recent {
    folders: Vec<PathBuf>,
}

pub struct Plugin {
    peer: Peer,
    pub words: &'static Words,
    hello: Hello,
    data: Option<PathBuf>,
    pub home: PathBuf,
    folder: Mutex<PathBuf>,
    hidden: Mutex<bool>,
    /// What marks each entry (the `icons` setting).
    icons: Icons,
    /// Said in the status line: a setting `start` names a folder not there, `git` is set wrong.
    start_problem: Option<String>,
    edits: Mutex<VecDeque<Snapshot>>,
    next_token: Mutex<u64>,
    pending: Mutex<Option<Pending>>,
    found: Arc<Mutex<FoundState>>,
    current: Mutex<Current>,
    recent: Mutex<Recent>,
    /// The places the person added, shared with the other runs.
    theirs: KeptFile<Theirs>,
    ranked: Mutex<Option<Ranked>>,
    git: git::Git,
    /// The settings `editor` and `shell`: none when not set; why not, when set wrong.
    editor: std::result::Result<Option<Program>, String>,
    shell: std::result::Result<Option<Program>, String>,
    clipboard: Mutex<Option<arboard::Clipboard>>,
}

fn guard<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

pub fn when_text(at: i64) -> String {
    chrono::DateTime::from_timestamp_millis(at)
        .map(|at| {
            at.with_timezone(&chrono::Local)
                .format("%Y-%m-%d %H:%M:%S")
                .to_string()
        })
        .unwrap_or_default()
}

fn tag(text: &str, color: Option<&str>) -> Value {
    let mut tag = json!({"text": text});
    if let Some(color) = color {
        tag["color"] = json!(color);
    }
    tag
}

/// What marks each entry (the `icons` setting): emoji, which every system draws (shown as
/// pictures with no variation selector, two columns each), or a Nerd Font's icons, which only a
/// font that has them draws (one column each).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Icons {
    Emoji,
    Nerd,
}

impl Icons {
    /// The `icons` setting: `"auto"` (also when not set): a Nerd Font's icons when UnifyTerm's
    /// window says its font draws them (0.36), else emoji; `"emoji"` or `"nerd"`: those, whatever
    /// the font. Anything else is said, and `"auto"` is used.
    fn of(hello: &Hello) -> std::result::Result<Self, String> {
        let auto = if hello.nerd_font {
            Self::Nerd
        } else {
            Self::Emoji
        };
        match hello.settings.get("icons") {
            None | Some(Value::Null) => Ok(auto),
            Some(Value::String(word)) => match word.trim() {
                "auto" => Ok(auto),
                "emoji" => Ok(Self::Emoji),
                "nerd" => Ok(Self::Nerd),
                _ => Err(Self::refused(&Value::String(word.clone()))),
            },
            Some(other) => Err(Self::refused(other)),
        }
    }

    fn refused(value: &Value) -> String {
        format!(
            "icons: {} (auto, emoji or nerd)",
            preview::safe(&value.to_string())
        )
    }

    /// The emoji or the Nerd Font icon, as set.
    fn pick(self, emoji: &'static str, nerd: &'static str) -> &'static str {
        match self {
            Self::Emoji => emoji,
            Self::Nerd => nerd,
        }
    }
}

/// An entry's icon.
pub fn icon(entry: &Entry, icons: Icons) -> &'static str {
    match entry.kind {
        Kind::Folder if entry.link => icons.pick("🔗", "\u{f0c1}"),
        Kind::Folder => icons.pick("📁", "\u{f07b}"),
        Kind::Broken => icons.pick("⛔", "\u{f127}"),
        Kind::File => match icons {
            Icons::Emoji => file_icon(&entry.name),
            Icons::Nerd => nerd_file_icon(&entry.name),
        },
    }
}

/// The color of a Nerd Font icon, drawn apart from the name's words (UnifyTerm 0.38): by the kind
/// it marks, so a folder of many kinds is read at a glance. An emoji has colors of its own: none.
const NERD_COLORS: &[(&str, &str)] = &[
    ("\u{f07b}", "blue"),    // folder
    ("\u{f015}", "blue"),    // home
    ("\u{f0c1}", "cyan"),    // link
    ("\u{f127}", "red"),     // broken link
    ("\u{f0a0}", "cyan"),    // drive, disk image
    ("\u{e73e}", "blue"),    // readme, markdown
    ("\u{f0219}", "yellow"), // license
    ("\u{f308}", "blue"),    // docker
    ("\u{e702}", "red"),     // git
    ("\u{e615}", "cyan"),    // settings
    ("\u{e73c}", "yellow"),  // python
    ("\u{e628}", "blue"),    // typescript
    ("\u{e74e}", "yellow"),  // javascript
    ("\u{e7a8}", "red"),     // rust
    ("\u{e627}", "cyan"),    // go
    ("\u{e61e}", "blue"),    // c
    ("\u{e61d}", "blue"),    // c++
    ("\u{f489}", "green"),   // shell
    ("\u{e60b}", "yellow"),  // json
    ("\u{e736}", "red"),     // html, xml
    ("\u{e749}", "magenta"), // css
    ("\u{f1c5}", "magenta"), // picture
    ("\u{f1c6}", "red"),     // archive
    ("\u{f1c3}", "green"),   // table
    ("\u{f1c0}", "magenta"), // database
    ("\u{f1c1}", "red"),     // pdf
    ("\u{eae8}", "green"),   // program
    ("\u{e738}", "red"),     // java
    ("\u{f1c9}", "blue"),    // other code
    ("\u{f1c7}", "cyan"),    // audio
    ("\u{f1c8}", "magenta"), // video
];

/// An icon's own color; none (the words' color) for an emoji and the plain kinds (text, a lock,
/// a file of no known kind).
fn icon_color(icon: &str) -> Option<&'static str> {
    NERD_COLORS
        .iter()
        .find(|(glyph, _)| *glyph == icon)
        .map(|(_, color)| *color)
}

/// Nerd Font icons by whole name (case aside).
const NERD_BY_NAME: &[(&[&str], &str)] = &[
    (&["readme"], "\u{e73e}"),
    (&["license", "licence", "copying"], "\u{f0219}"),
    (&["makefile", "justfile"], "\u{e779}"),
    (&["dockerfile", "containerfile"], "\u{f308}"),
    (&[".gitignore", ".gitattributes", ".gitmodules"], "\u{e702}"),
    (
        &["package-lock.json", "yarn.lock", "pnpm-lock.yaml"],
        "\u{f023}",
    ),
    (&[".env", ".editorconfig"], "\u{e615}"),
];

/// Nerd Font icons by extension (case aside).
const NERD_BY_EXT: &[(&[&str], &str)] = &[
    (&["py", "pyi", "pyw", "ipynb"], "\u{e73c}"),
    (&["ts", "tsx", "mts", "cts"], "\u{e628}"),
    (&["js", "jsx", "mjs", "cjs"], "\u{e74e}"),
    (&["rs"], "\u{e7a8}"),
    (&["go"], "\u{e627}"),
    (&["c", "h"], "\u{e61e}"),
    (&["cpp", "cc", "cxx", "hpp", "hh"], "\u{e61d}"),
    (
        &["sh", "bash", "zsh", "fish", "ps1", "psm1", "bat", "cmd"],
        "\u{f489}",
    ),
    (&["md", "mdx", "markdown"], "\u{e73e}"),
    (&["txt", "log"], "\u{f15c}"),
    (&["json", "jsonc", "json5"], "\u{e60b}"),
    (
        &["toml", "yaml", "yml", "ini", "cfg", "conf", "env"],
        "\u{e615}",
    ),
    (&["html", "htm", "xml", "vue", "svelte"], "\u{e736}"),
    (&["css", "scss", "sass", "less"], "\u{e749}"),
    (
        &["png", "jpg", "jpeg", "gif", "webp", "svg", "ico", "bmp"],
        "\u{f1c5}",
    ),
    (
        &["zip", "tar", "gz", "tgz", "xz", "bz2", "7z", "rar", "zst"],
        "\u{f1c6}",
    ),
    (&["csv", "tsv", "xlsx", "xls"], "\u{f1c3}"),
    (&["db", "sqlite", "sqlite3"], "\u{f1c0}"),
    (&["pdf"], "\u{f1c1}"),
    (&["exe", "dll", "so", "dylib", "wasm", "bin"], "\u{eae8}"),
    (&["lock"], "\u{f023}"),
    // Only here, not in keepane's.
    (&["java", "kt", "scala"], "\u{e738}"),
    (&["cs", "swift", "rb", "php", "lua", "zig"], "\u{f1c9}"),
    (&["rst", "org"], "\u{e73e}"),
    (&["heic", "tiff"], "\u{f1c5}"),
    (&["dmg", "iso", "img"], "\u{f0a0}"),
    (&["mp3", "wav", "flac", "ogg", "m4a", "aac"], "\u{f1c7}"),
    (&["mp4", "mov", "mkv", "avi", "webm"], "\u{f1c8}"),
    (&["msi", "app", "deb", "rpm"], "\u{eae8}"),
];

/// A file's Nerd Font icon: keepane's (its dashboard's Files, so both look the same), then the
/// kinds only this plugin marks. By the whole name (case aside), then the name without its
/// extension (`README.txt` is a readme), then the extension.
fn nerd_file_icon(name: &str) -> &'static str {
    let low = name.to_lowercase();
    let named = |whole: &str| {
        NERD_BY_NAME
            .iter()
            .find(|(names, _)| names.contains(&whole))
            .map(|(_, icon)| *icon)
    };
    let split = low.rsplit_once('.');
    named(&low)
        .or_else(|| split.and_then(|(stem, _)| named(stem)))
        .or_else(|| {
            split.and_then(|(_, ext)| {
                NERD_BY_EXT
                    .iter()
                    .find(|(exts, _)| exts.contains(&ext))
                    .map(|(_, icon)| *icon)
            })
        })
        .unwrap_or("\u{f15b}")
}

fn file_icon(name: &str) -> &'static str {
    let low = name.to_lowercase();
    match low.as_str() {
        "dockerfile" | "containerfile" => return "🐳",
        "makefile" | "justfile" => return "🔧",
        "license" | "licence" | "copying" => return "📜",
        _ => {}
    }
    let ext = low.rsplit_once('.').map_or("", |(_, ext)| ext);
    match ext {
        "rs" => "🦀",
        "py" | "pyi" => "🐍",
        "js" | "mjs" | "cjs" | "jsx" => "🟨",
        "ts" | "tsx" | "mts" => "🟦",
        "go" => "🐹",
        "java" | "kt" | "scala" => "☕",
        "c" | "h" | "cpp" | "cc" | "hpp" | "cs" | "swift" | "rb" | "php" | "lua" | "zig" => "📘",
        "md" | "markdown" | "rst" | "org" => "📝",
        "toml" | "yaml" | "yml" | "json" | "ini" | "conf" | "cfg" | "env" | "xml" => "🔧",
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "svg" | "bmp" | "ico" | "heic" | "tiff" => "🎨",
        "pdf" => "📕",
        "zip" | "tar" | "gz" | "tgz" | "7z" | "rar" | "xz" | "bz2" | "zst" => "📦",
        "dmg" | "iso" | "img" => "💿",
        "mp3" | "wav" | "flac" | "ogg" | "m4a" | "aac" => "🎵",
        "mp4" | "mov" | "mkv" | "avi" | "webm" => "🎬",
        "sh" | "bash" | "zsh" | "fish" | "ps1" | "bat" | "cmd" => "🐚",
        "html" | "htm" | "css" | "scss" => "🌐",
        "lock" => "🔒",
        "exe" | "msi" | "app" | "deb" | "rpm" => "🚀",
        "csv" | "tsv" | "xlsx" | "xls" | "sqlite" | "db" => "📊",
        _ => "📄",
    }
}

/// A path as `~/…` under the home folder, else whole.
pub fn shown(path: &Path, home: &Path) -> String {
    match path.strip_prefix(home) {
        Ok(rest) if rest.as_os_str().is_empty() => "~".to_owned(),
        Ok(rest) => format!("~{}{}", std::path::MAIN_SEPARATOR, rest.display()),
        Err(_) => path.display().to_string(),
    }
}

/// [`shown`], made safe to draw: control characters as symbols.
pub fn shown_safe(path: &Path, home: &Path) -> String {
    preview::safe(&shown(path, home))
}

/// A path in the system's separators. Windows takes `/` as `\`, and a name never holds either, so
/// `C:/Users/a\docs` is `C:\Users\a\docs`: one form, shown and compared, whoever wrote it (a
/// setting, a form, an agent, a file kept by an older version). Elsewhere `/` is the only one.
#[cfg(windows)]
pub fn native(path: &Path) -> PathBuf {
    use std::os::windows::ffi::{OsStrExt as _, OsStringExt as _};
    let wide: Vec<u16> = path
        .as_os_str()
        .encode_wide()
        .map(|unit| {
            if unit == u16::from(b'/') {
                u16::from(b'\\')
            } else {
                unit
            }
        })
        .collect();
    PathBuf::from(std::ffi::OsString::from_wide(&wide))
}

/// A path in the system's separators: elsewhere than Windows, `/` is the only one.
#[cfg(not(windows))]
pub fn native(path: &Path) -> PathBuf {
    path.to_path_buf()
}

/// A path as a person or an agent writes it: `~` is the home folder; a relative one is under
/// `base`. In the system's separators ([`native`]).
pub fn expanded(text: &str, home: &Path, base: &Path) -> PathBuf {
    let text = text.trim();
    if text == "~" {
        return native(home);
    }
    if let Some(rest) = text.strip_prefix("~/").or_else(|| text.strip_prefix("~\\")) {
        return native(&home.join(rest));
    }
    let given = Path::new(text);
    native(&if given.is_absolute() {
        given.to_path_buf()
    } else {
        base.join(given)
    })
}

/// A program setting: none when not set, why not when set wrong.
fn program_setting(hello: &Hello, key: &str) -> std::result::Result<Option<Program>, String> {
    match hello.settings.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(setting) => Program::from_setting(Some(setting), key, key)
            .map(Some)
            .map_err(|error| format!("{key}: {error:#}")),
    }
}

impl Plugin {
    fn greeted(hello: &Hello, peer: Peer) -> Self {
        let words = Words::of(hello.chinese());
        let home = native(&places::home());
        let data = hello.data_dir.clone();
        let window = hello.started_for == StartedFor::Window;
        // The web page's run starts where the window's last was (it writes no view of its own).
        let kept: Shown = data
            .as_ref()
            .filter(|_| hello.person_acts())
            .map(|dir| ut_plugin_kit::state::load(&dir.join(VIEW_FILE)))
            .unwrap_or_default();
        let named = hello
            .settings
            .get("start")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|start| !start.is_empty())
            .map(|start| expanded(start, &home, &home));
        let mut start_problem = None;
        let folder = match (&kept.folder, &named) {
            (Some(folder), _) if folder.is_dir() => native(folder),
            (_, Some(named)) if named.is_dir() => named.clone(),
            (_, Some(named)) => {
                start_problem = Some(format!(
                    "{}: {}",
                    words.start_missing,
                    preview::safe(&named.display().to_string())
                ));
                home.clone()
            }
            _ => home.clone(),
        };
        // git not on PATH: no git column, and nothing to say; git set wrong: said.
        let git = match program_setting(hello, "git") {
            Ok(Some(program)) => Some(program),
            Ok(None) => Program::from_setting(None, "git", "git").ok(),
            Err(why) => {
                let said = start_problem
                    .take()
                    .map_or(why.clone(), |before| format!("{before} · {why}"));
                start_problem = Some(said);
                None
            }
        };
        let icons = Icons::of(hello).unwrap_or_else(|why| {
            let said = start_problem
                .take()
                .map_or(why.clone(), |before| format!("{before} · {why}"));
            start_problem = Some(said);
            if hello.nerd_font {
                Icons::Nerd
            } else {
                Icons::Emoji
            }
        });
        let hidden = kept.hidden.unwrap_or_else(|| hello.flag("hidden", false));
        let load = |file: &str| data.as_ref().map(|dir| dir.join(file));
        let theirs = KeptFile::new(load(places::PLACES_FILE));
        let recent: Recent = load(RECENT_FILE)
            .map(|path| ut_plugin_kit::state::load(&path))
            .unwrap_or_default();
        let current: Current = if window {
            Current::default()
        } else {
            load(CURRENT_FILE)
                .map(|path| ut_plugin_kit::state::load(&path))
                .unwrap_or_default()
        };
        Self {
            peer,
            words,
            data,
            folder: Mutex::new(folder),
            hidden: Mutex::new(hidden),
            icons,
            start_problem,
            edits: Mutex::new(VecDeque::new()),
            next_token: Mutex::new(1),
            pending: Mutex::new(None),
            found: Arc::new(Mutex::new(FoundState::default())),
            current: Mutex::new(current),
            recent: Mutex::new(recent),
            theirs,
            ranked: Mutex::new(None),
            git: git::Git::new(git),
            editor: program_setting(hello, "editor"),
            shell: program_setting(hello, "shell"),
            clipboard: Mutex::new(None),
            home,
            hello: hello.clone(),
        }
    }

    pub fn for_tools(&self) -> bool {
        self.hello.started_for == StartedFor::Tools
    }

    /// The window's run tells the window; every other run (agents, the web page) tells nothing.
    fn watches(&self) -> bool {
        !self.hello.reads_when_asked()
    }

    fn tell_changed(&self, view: &str) {
        if self.watches() {
            self.peer.changed(view, None);
        }
    }

    /// The places the person added, as the newest file has them (any run's), each in the form
    /// rows are named and removed by (an older version kept them as typed).
    fn theirs(&self) -> Theirs {
        let mut theirs = self.theirs.get();
        theirs.places = theirs.places.iter().map(|place| native(place)).collect();
        theirs
    }

    fn folder(&self) -> PathBuf {
        guard(&self.folder).clone()
    }

    fn hidden(&self) -> bool {
        *guard(&self.hidden)
    }

    pub fn git_states(&self, folder: &Path) -> git::States {
        self.git.states(folder)
    }

    pub fn data(&self) -> Option<&PathBuf> {
        self.data.as_ref()
    }

    fn save<T: Serialize>(&self, file: &str, value: &T) -> Result<()> {
        if self.for_tools() {
            bail!("a run for agents writes nothing");
        }
        match &self.data {
            Some(dir) => ut_plugin_kit::state::save(&dir.join(file), value),
            None => Ok(()),
        }
    }

    /// Writes what agents read: the folder, the cursor, the filter, what is given. The window's
    /// run only: what agents read is what the person sees there.
    fn write_current(&self) {
        if !self.hello.owns_window() {
            return;
        }
        let mut current = guard(&self.current);
        current.folder = Some(self.folder());
        current.written = now_ms();
        let _ = self.save(CURRENT_FILE, &*current);
    }

    /// Keeps the folder shown and the hidden switch for the window's next start (the window's
    /// run only).
    fn keep_view(&self) {
        if !self.hello.owns_window() {
            return;
        }
        let shown = Shown {
            folder: Some(self.folder()),
            hidden: Some(self.hidden()),
        };
        let _ = self.save(VIEW_FILE, &shown);
    }

    // ---- The manifest ----

    fn manifest_of(&self) -> Value {
        let words = self.words;
        let mut files = json!({
            "id": FILES, "kind": "table", "title": words.files, "filters": words.filters,
            // The details are the file itself (a picture, a page): half the room (UnifyTerm 0.40;
            // an older one does not read it). The person moves the line with < and >.
            "details": true, "detailsShare": DETAILS_SHARE, "refresh": 3,
            "columns": [
                {"id": "name", "title": words.name, "kind": "text", "grow": true},
                {"id": "size", "title": words.size, "kind": "bytes"},
                {"id": "changed", "title": words.changed, "kind": "time"},
                {"id": "git", "title": "git", "kind": "tag"}
            ]
        });
        if self.hello.host_at_least(0, 25) {
            files["components"] = json!([{"type": "stats"}, {"type": "table"}, {"type": "detail"}]);
        }
        let places = json!({
            "id": PLACES, "kind": "table", "title": words.places, "details": true, "refresh": 30,
            "columns": [
                {"id": "name", "title": words.name, "kind": "text", "grow": true},
                {"id": "path", "title": words.path, "kind": "text"},
                {"id": "used", "title": words.used, "kind": "share"},
                {"id": "free", "title": words.free, "kind": "bytes"}
            ]
        });
        let found = json!({
            "id": FOUND, "kind": "table", "title": words.found, "details": true, "detailsShare": DETAILS_SHARE,
            "columns": [
                {"id": "file", "title": words.file, "kind": "text", "grow": true},
                {"id": "line", "title": words.line, "kind": "number"},
                {"id": "text", "title": words.text, "kind": "text"}
            ]
        });
        let edit_text = if self.hello.person_acts() {
            self.snapshot_text()
        } else {
            String::new()
        };
        let destinations = self.destinations();
        let enter = if self.hello.host_at_least(0, 40) {
            words.enter_preview
        } else {
            words.enter
        };
        let mut sync =
            json!({"id": "sync", "title": words.sync, "key": "=", "on": "view", "views": [FILES]});
        if let Some(asked) = self.sync_question() {
            sync["confirm"] = json!(asked);
        }
        let mut manifest = json!({
            "protocol": rpc::PROTOCOL,
            "name": "files",
            "title": words.title,
            "version": env!("CARGO_PKG_VERSION"),
            "icon": "FS",
            "accent": "yellow",
            "views": [files, places, found],
            "actions": [
                {"id": "enter", "title": enter, "key": "l", "on": "item", "views": [FILES]},
                {"id": "up", "title": words.up, "key": "-", "on": "view", "views": [FILES]},
                {"id": "hidden", "title": words.hidden_action, "key": ".", "on": "view", "views": [FILES]},
                {"id": "edit", "title": words.edit, "key": "i", "on": "view", "views": [FILES],
                 "input": {"form": {"title": words.edit_title, "submit": words.edit_submit, "fields": [
                     {"id": "text", "label": words.edit_label, "kind": "multiline", "required": true,
                      "value": edit_text, "hint": words.edit_hint}
                 ]}}},
                sync,
                {"id": "open", "title": words.open, "key": "x", "on": "item", "views": [FILES]},
                {"id": "editor", "title": words.editor, "key": "e", "on": "item", "views": [FILES, FOUND]},
                {"id": "terminal", "title": words.terminal, "key": "T", "on": "view", "views": [FILES]},
                {"id": "copy", "title": words.copy, "key": "c", "on": "item", "many": true, "views": [FILES],
                 "input": {"form": self.move_form(words.copy_title, words.copy_submit, &destinations)}},
                {"id": "move", "title": words.move_to, "key": "m", "on": "item", "many": true, "views": [FILES],
                 "input": {"form": self.move_form(words.move_title, words.move_submit, &destinations)}},
                {"id": "trash", "title": words.trash, "key": "d", "on": "item", "many": true, "views": [FILES],
                 "confirm": words.trash_confirm},
                {"id": "path", "title": words.copy_path, "key": "p", "on": "item", "many": true, "views": [FILES]},
                {"id": "give", "title": words.give, "key": "y", "on": "item", "many": true, "views": [FILES]},
                {"id": "find", "title": words.find, "key": "w", "on": "view", "views": [FILES, FOUND],
                 "input": {"form": {"title": words.find_title, "submit": words.find_submit, "fields": [
                     {"id": "words", "label": words.find_words, "kind": "text", "required": true, "hint": words.find_hint},
                     {"id": "by", "label": words.find_by, "kind": "choice", "required": true,
                      "value": words.by_name, "choices": [words.by_name, words.by_content]}
                 ]}}},
                {"id": "place_open", "title": words.place_open, "key": "l", "on": "item", "views": [PLACES]},
                {"id": "place_add", "title": words.place_add, "key": "a", "on": "view", "views": [PLACES]},
                {"id": "place_remove", "title": words.place_remove, "key": "x", "on": "item", "views": [PLACES]},
                {"id": "found_open", "title": words.found_open, "key": "l", "on": "item", "views": [FOUND]}
            ],
            "tools": tools::offered()
        });
        // UnifyTerm 0.36 gives h to a plugin in a table's rows (nothing is left of them); older
        // ones keep it ("to the list") and warn of the action, so it is offered from 0.36 only.
        // On the view, not an item: an empty folder has no row, and h still goes up from it. On
        // the row of views h stays UnifyTerm's (the view before), which its `?` notes.
        // The web page draws no keys: `h` would be a second "Up a folder" button (UnifyTerm's
        // #649).
        if self.hello.host_at_least(0, 36)
            && self.hello.started_for != StartedFor::Web
            && let Some(actions) = manifest["actions"].as_array_mut()
        {
            let up = json!({"id": "up_h", "title": words.up, "key": "h", "on": "view", "views": [FILES]});
            actions.insert(2, up);
        }
        manifest
    }

    fn move_form(&self, title: &str, submit: &str, destinations: &[String]) -> Value {
        let words = self.words;
        json!({"title": title, "submit": submit, "fields": [
            {"id": "to", "label": words.move_to_place, "kind": "choice", "required": true,
             "value": destinations.first().cloned().unwrap_or_default(), "choices": destinations},
            {"id": "path", "label": words.move_to_path, "kind": "text", "hint": words.move_path_hint},
            {"id": "taken", "label": words.when_taken, "kind": "choice", "required": true,
             "value": words.taken_skip, "choices": [words.taken_skip, words.taken_both, words.taken_replace]}
        ]})
    }

    /// Where a copy or a move may go: the recent folders, then the places (no drive roots).
    fn destinations(&self) -> Vec<String> {
        let mut paths: Vec<PathBuf> = guard(&self.recent).folders.clone();
        paths.push(self.home.clone());
        for folder in ["Desktop", "Documents", "Downloads"] {
            let path = self.home.join(folder);
            if path.is_dir() {
                paths.push(path);
            }
        }
        paths.extend(self.theirs().places);
        let mut shown: Vec<String> = Vec::new();
        for path in paths {
            let text = shown_path(&path, &self.home);
            if !shown.contains(&text) {
                shown.push(text);
            }
        }
        shown
    }

    /// Sends the manifest again: the edit's text, the sync's question, the destinations follow.
    fn manifest_again(&self) {
        if !self.watches() {
            return;
        }
        self.peer.manifest_changed(&self.manifest_of());
    }

    /// The edit of the folder as it is now: kept (with a new token) and its text.
    fn snapshot_text(&self) -> String {
        let folder = self.folder();
        let token = {
            let mut next = guard(&self.next_token);
            let token = *next;
            *next += 1;
            token
        };
        // One line, whatever the folder's name holds: the edit's first line names it.
        let header = format!("{token} {}", preview::safe(&folder.display().to_string()));
        let words = self.words;
        let shows_hidden = self.hidden();
        let mut unlisted = Vec::new();
        let every_seen = every_name(&folder);
        // Every name is read, hidden ones too: those not listed are still taken.
        let entries: std::result::Result<Vec<Listed>, String> = match listing::read(&folder, true) {
            Ok((_, all)) if all > listing::ROWS_MOST => {
                Err(format!("{} ({all})", words.edit_too_many))
            }
            Ok((every, _)) => {
                let (entries, hidden): (Vec<Entry>, Vec<Entry>) = every
                    .into_iter()
                    .partition(|entry| shows_hidden || !entry.hidden);
                unlisted = hidden.into_iter().map(|entry| entry.name).collect();
                let odd: Vec<String> = entries
                    .iter()
                    // A name that is not Unicode (read with a stand-in) is no line either.
                    .filter(|entry| {
                        !edit::writable(&entry.name)
                            || entry.path.file_name().and_then(OsStr::to_str).is_none()
                    })
                    .map(|entry| format!("{:?}", preview::safe(&entry.name)))
                    .collect();
                if entries.len() > edit::EDIT_MOST {
                    Err(format!("{} ({})", words.edit_too_many, entries.len()))
                } else if odd.is_empty() {
                    Ok(entries
                        .iter()
                        .map(|entry| Listed {
                            name: entry.name.clone(),
                            folder: entry.folder(),
                        })
                        .collect())
                } else {
                    Err(format!("{}: {}", words.edit_odd_names, odd.join(", ")))
                }
            }
            Err(error) => Err(error.to_string()),
        };
        let text = match &entries {
            Ok(listed) => edit::text_of(&header, listed),
            Err(why) => format!("# {header}\n# {}\n", one_line(why)),
        };
        let mut edits = guard(&self.edits);
        edits.push_back(Snapshot {
            token,
            folder,
            header,
            entries,
            unlisted,
            every: every_seen,
        });
        while edits.len() > EDITS_KEPT {
            edits.pop_front();
        }
        text
    }

    /// The newest form was made of `folder` as it is no more (by [`every_name`]).
    fn form_stale(&self, folder: &Path) -> bool {
        let edits = guard(&self.edits);
        edits
            .back()
            .is_some_and(|last| last.folder == folder && every_name(folder) != last.every)
    }

    fn sync_question(&self) -> Option<String> {
        let pending = guard(&self.pending);
        let pending = pending.as_ref()?;
        let words = self.words;
        let lines = edit::listed(&pending.changes, (words.renamed, words.made, words.trashed));
        let mut asked = format!("{} ({})", words.sync_question, pending.changes.len());
        for line in lines.iter().take(ASKED_MOST) {
            let _ = write!(asked, "\n{line}");
        }
        if lines.len() > ASKED_MOST {
            let _ = write!(asked, "\n… {}", lines.len() - ASKED_MOST);
        }
        Some(asked)
    }

    /// The line at the top: the folder, its entries, the changes waiting, a walk cut short.
    fn say(&self, entries: Option<usize>, cut: bool) {
        if !self.watches() {
            return;
        }
        let words = self.words;
        let mut text = shown_safe(&self.folder(), &self.home);
        if let Some(count) = entries {
            let _ = write!(text, " · {count} {}", words.entries);
        }
        if cut {
            let _ = write!(text, " · {}", words.walk_cut);
        }
        let waiting = guard(&self.pending).as_ref().map_or(0, |p| p.changes.len());
        if waiting > 0 {
            let _ = write!(text, " · {waiting} {}", words.waiting_line);
            self.peer.status(&text, "waiting");
            return;
        }
        if let Some(problem) = &self.start_problem {
            let _ = write!(text, " · {problem}");
            self.peer.status(&text, "wrong");
            return;
        }
        self.peer.status(&text, "fine");
    }

    /// Shows `folder` in the files view: changes waiting for another folder are let go.
    fn go(&self, folder: &Path) -> Result<Option<String>> {
        let words = self.words;
        let folder = native(folder);
        if !folder.is_dir() {
            bail!(
                "{}: {}",
                words.not_a_folder,
                preview::safe(&folder.display().to_string())
            );
        }
        let dropped = {
            let mut pending = guard(&self.pending);
            match pending.as_ref() {
                Some(waiting) if waiting.folder != folder => {
                    pending.take().map(|p| p.changes.len())
                }
                _ => None,
            }
        };
        let moved = *guard(&self.folder) != folder;
        if moved {
            // A form filled before is of a visit that ended: never read against this one.
            guard(&self.edits).clear();
        }
        *guard(&self.folder) = folder;
        self.keep_view();
        self.write_current();
        self.manifest_again();
        self.tell_changed(FILES);
        Ok(dropped.map(|count| format!("{} ({count})", words.changes_dropped)))
    }

    // ---- The tables ----

    fn rows(&self, params: &Value) -> Result<Value> {
        match rpc::text(params, "view")? {
            FILES => self.file_rows(params),
            PLACES => Ok(self.place_rows()),
            FOUND => Ok(self.found_rows()),
            view => bail!("no table {view:?}"),
        }
    }

    fn filter_of(&self, params: &Value) -> usize {
        params
            .get("filter")
            .and_then(Value::as_str)
            .and_then(|filter| self.words.filters.iter().position(|name| *name == filter))
            .unwrap_or(0)
    }

    fn file_rows(&self, params: &Value) -> Result<Value> {
        let words = self.words;
        let filter = self.filter_of(params);
        let query = params
            .get("query")
            .and_then(Value::as_str)
            .map(|query| query.trim().to_lowercase())
            .filter(|query| !query.is_empty());
        let folder = self.folder();
        let hidden = self.hidden();
        if self.hello.owns_window() {
            let mut current = guard(&self.current);
            let name = words.filters[filter].to_owned();
            if current.filter.as_deref() != Some(&name) {
                current.filter = Some(name);
                drop(current);
                self.write_current();
            }
        }
        let (entries, all) = listing::read(&folder, hidden)
            .with_context(|| preview::safe(&folder.display().to_string()))?;
        // The folder changed under the edit: the edit's text follows it.
        if self.watches() && self.form_stale(&folder) {
            self.manifest_again();
        }
        let matches = |text: &str| {
            query
                .as_ref()
                .is_none_or(|query| text.to_lowercase().contains(query))
        };
        let rel_of = |entry: &Entry| {
            entry
                .path
                .strip_prefix(&folder)
                .ok()
                .map(|rel| rel.display().to_string())
        };
        let mut counts = serde_json::Map::new();
        let here = if query.is_some() {
            entries.iter().filter(|entry| matches(&entry.name)).count()
        } else {
            all
        };
        counts.insert(words.filters[0].to_owned(), json!(here));
        let mut cut = false;
        let rows: Vec<Value> = match filter {
            0 => {
                let states = self.git.states(&folder);
                entries
                    .iter()
                    .filter(|entry| matches(&entry.name))
                    .map(|entry| self.entry_row(entry, git::of(&states, &entry.name), None))
                    .collect()
            }
            by => {
                let walked = self.ranked(&folder, hidden, by == 2);
                cut = walked.cut;
                walked
                    .files
                    .iter()
                    .filter_map(|entry| {
                        let rel = rel_of(entry)?;
                        matches(&rel).then(|| self.entry_row(entry, None, Some(&rel)))
                    })
                    .collect()
            }
        };
        if filter > 0 {
            counts.insert(words.filters[filter].to_owned(), json!(rows.len()));
        }
        // The other walk, when one is kept: its count as the query has it.
        if let Some(kept) = guard(&self.ranked).as_ref()
            && kept.0 == folder
            && kept.1 == hidden
        {
            let other = if kept.2 { 2 } else { 1 };
            let count = kept
                .4
                .files
                .iter()
                .filter(|entry| rel_of(entry).is_some_and(|rel| matches(&rel)))
                .count();
            counts
                .entry(words.filters[other].to_owned())
                .or_insert(json!(count));
        }
        self.say(Some(all), cut);
        Ok(json!({"rows": rows, "counts": counts}))
    }

    fn ranked(&self, folder: &Path, hidden: bool, by_size: bool) -> listing::Walked {
        let mut kept = guard(&self.ranked);
        if let Some((of, was_hidden, was_size, at, walked)) = kept.as_ref()
            && of == folder
            && *was_hidden == hidden
            && *was_size == by_size
            && at.elapsed() < RANKED_KEPT
        {
            return listing::Walked {
                files: walked.files.clone(),
                cut: walked.cut,
            };
        }
        let walked = listing::ranked(folder, hidden, by_size, RANKED_MOST, RANKED_BOUNDS);
        let copy = listing::Walked {
            files: walked.files.clone(),
            cut: walked.cut,
        };
        *kept = Some((
            folder.to_path_buf(),
            hidden,
            by_size,
            Instant::now(),
            walked,
        ));
        copy
    }

    /// A name with its icon. UnifyTerm 0.38 and later: a text cell whose icon is drawn in a color
    /// of its own, and sorting and the search read the name alone. Before: one string (an older
    /// UnifyTerm draws an object cell as nothing).
    fn named(&self, icon: &'static str, name: &str) -> Value {
        if !self.hello.host_at_least(0, 38) {
            return json!(format!("{icon} {name}"));
        }
        let mut cell = json!({"text": name, "icon": icon});
        if let Some(color) = icon_color(icon) {
            cell["iconColor"] = json!(color);
        }
        cell
    }

    fn entry_row(&self, entry: &Entry, state: Option<git::State>, rel: Option<&str>) -> Value {
        let name = preview::safe(rel.unwrap_or(&entry.name));
        let mut cells = json!({
            "name": self.named(
                icon(entry, self.icons),
                &format!("{name}{}", if entry.folder() { "/" } else { "" }),
            ),
            "changed": entry.changed,
        });
        if entry.kind == Kind::File {
            cells["size"] = json!(entry.size);
        }
        if let Some(state) = state {
            cells["git"] = tag(state.letter(), state.color());
        }
        let mut row = json!({"id": entry.path.display().to_string(), "cells": cells});
        if entry.hidden || state == Some(git::State::Ignored) {
            row["tone"] = json!("faint");
        }
        row
    }

    fn all_places(&self) -> Vec<Place> {
        let words = self.words;
        places::all(
            &self.home,
            &self.theirs(),
            [words.home, words.desktop, words.documents, words.downloads],
        )
    }

    fn place_rows(&self) -> Value {
        let rows: Vec<Value> = self
            .all_places()
            .iter()
            .map(|place| {
                let icons = self.icons;
                let icon = match place.from {
                    places::From::Usual if place.path == self.home => icons.pick("🏠", "\u{f015}"),
                    places::From::Usual | places::From::Theirs => icons.pick("📁", "\u{f07b}"),
                    places::From::Drive => icons.pick("💽", "\u{f0a0}"),
                };
                let mut cells = json!({
                    "name": self.named(icon, &preview::safe(&place.name)),
                    "path": shown_safe(&place.path, &self.home),
                });
                if let Some((free, whole)) = place.space
                    && whole > 0
                {
                    #[allow(clippy::cast_precision_loss)]
                    let used = 1.0 - free as f64 / whole as f64;
                    cells["used"] = json!(used);
                    cells["free"] = json!(free);
                }
                json!({"id": place.path.display().to_string(), "cells": cells})
            })
            .collect();
        json!({"rows": rows})
    }

    fn found_rows(&self) -> Value {
        let state = guard(&self.found);
        let rows: Vec<Value> = state
            .found
            .hits
            .iter()
            .map(|hit| {
                let rel = hit.path.strip_prefix(&state.folder).map_or_else(
                    |_| hit.path.display().to_string(),
                    |rel| rel.display().to_string(),
                );
                let entry = listing::entry_of(&hit.path, &rel);
                let shown_icon = entry
                    .as_ref()
                    .map_or(self.icons.pick("📄", "\u{f15b}"), |entry| {
                        icon(entry, self.icons)
                    });
                let mut cells = json!({"file": self.named(shown_icon, &preview::safe(&rel))});
                let id = match &hit.line {
                    Some((line, text)) => {
                        cells["line"] = json!(line);
                        cells["text"] = json!(text);
                        format!("{}{SEP}{line}", hit.path.display())
                    }
                    None => hit.path.display().to_string(),
                };
                json!({"id": id, "cells": cells})
            })
            .collect();
        json!({"rows": rows})
    }

    fn stats(&self, params: &Value) -> Result<Value> {
        let words = self.words;
        if rpc::text(params, "view")? != FILES {
            bail!("no numbers for this view");
        }
        let (entries, all) = listing::read(&self.folder(), self.hidden()).unwrap_or_default();
        let size: u64 = entries.iter().map(|entry| entry.size).sum();
        let waiting = guard(&self.pending).as_ref().map_or(0, |p| p.changes.len());
        let given = guard(&self.current).given.len();
        let mut waiting_stat = json!({"label": words.waiting, "value": waiting, "kind": "number"});
        if waiting > 0 {
            waiting_stat["tone"] = json!("yellow");
        }
        Ok(json!({"stats": [
            {"label": words.entries_count, "value": all, "kind": "number"},
            {"label": words.size_here, "value": size, "kind": "bytes"},
            waiting_stat,
            {"label": words.given_count, "value": given, "kind": "number"}
        ]}))
    }

    // ---- Details ----

    fn row(&self, params: &Value) -> Result<Value> {
        let view = rpc::text(params, "view")?;
        let id = rpc::text(params, "id")?;
        match view {
            FILES => {
                if self.hello.owns_window() {
                    guard(&self.current).cursor = Some(id.to_owned());
                    self.write_current();
                }
                self.entry_details(Path::new(id))
            }
            PLACES => {
                let path = PathBuf::from(id);
                let place = self
                    .all_places()
                    .into_iter()
                    .find(|place| place.path == path)
                    .context(self.words.gone)?;
                Ok(self.place_details(&place))
            }
            FOUND => self.found_details(id),
            view => bail!("no table {view:?}"),
        }
    }

    fn entry_details(&self, path: &Path) -> Result<Value> {
        let words = self.words;
        let name = path.file_name().map_or_else(
            || path.display().to_string(),
            |name| name.to_string_lossy().into_owned(),
        );
        let entry = listing::entry_of(path, &name).context(words.gone)?;
        let mut fields = vec![(words.path, preview::safe(&path.display().to_string()))];
        let kind = match entry.kind {
            Kind::Folder => words.kind_folder,
            Kind::File => words.kind_file,
            Kind::Broken => words.kind_broken,
        };
        fields.push((words.kind, kind.to_owned()));
        if entry.kind == Kind::File {
            fields.push((words.size, size_text(entry.size)));
        }
        if let Some(changed) = entry.changed {
            fields.push((words.changed, when_text(changed)));
        }
        fields.push((words.permissions, permissions(path)));
        if entry.link
            && let Ok(target) = std::fs::read_link(path)
        {
            fields.push((
                words.points_to,
                preview::safe(&target.display().to_string()),
            ));
        }
        if let Some(parent) = path.parent() {
            let states = self.git.states(parent);
            if let Some(state) = git::of(&states, &name) {
                fields.push(("git", state.letter().to_owned()));
            }
        }
        let fields: Vec<Value> = fields
            .into_iter()
            .map(|(label, value)| json!({"label": label, "value": value}))
            .collect();
        let mut text = String::new();
        if let Some(asked) = self.sync_question() {
            let _ = write!(text, "{asked}\n{}\n\n", words.sync_hint);
        }
        let (mut format, mut file) = (None, None);
        match entry.kind {
            Kind::Folder => {
                let (inside, all) = listing::read(path, self.hidden()).unwrap_or_default();
                let _ = writeln!(text, "{all} {}", by_count(all, words.entry, words.entries));
                for one in inside.iter().take(200) {
                    let _ = writeln!(
                        text,
                        "{} {}{}",
                        icon(one, self.icons),
                        preview::safe(&one.name),
                        if one.folder() { "/" } else { "" }
                    );
                }
                if all > 200 {
                    let _ = writeln!(text, "… {}", all - 200);
                }
            }
            Kind::Broken => {}
            Kind::File => {
                // UnifyTerm 0.38 shows a picture or a PDF itself and draws Markdown and JSON;
                // not while a sync question is said, which the picture would hide.
                let rich = text.is_empty().then(|| preview::Rich::of(path)).flatten();
                // The whole text in place of the numbered one: only for a host that draws it.
                let whole = rich
                    .and_then(preview::Rich::format)
                    .filter(|_| self.hello.host_at_least(0, 38))
                    .and_then(|_| preview::whole_text(path));
                if let Some(whole) = whole {
                    format = rich.and_then(preview::Rich::format);
                    text = whole;
                } else {
                    // An older host does not read `file`, and shows the text under it as before;
                    // a video's first frame only from 0.40 (an older one takes it for a picture).
                    let drawn = match rich {
                        Some(preview::Rich::File) => true,
                        Some(preview::Rich::Video) => self.hello.host_at_least(0, 40),
                        _ => false,
                    };
                    if drawn && path.is_absolute() {
                        file = Some(path.display().to_string());
                    }
                    self.numbered(path, &mut text);
                }
            }
        }
        let mut details = json!({"title": format!("{} {}", icon(&entry, self.icons), preview::safe(&name)), "fields": fields, "text": text});
        if let Some(format) = format {
            details["format"] = json!(format);
        }
        if let Some(file) = file {
            details["file"] = json!(file);
        }
        Ok(details)
    }

    /// A file's text with line numbers, or its first bytes in hex, put after `text`.
    fn numbered(&self, path: &Path, text: &mut String) {
        let words = self.words;
        match preview::of_file(path) {
            Ok(preview::Shown::Text {
                text: shown_text,
                cut,
            }) => {
                text.push_str(&shown_text);
                if cut {
                    let _ = write!(text, "\n{}", words.preview_cut);
                }
            }
            Ok(preview::Shown::Binary { hex }) => {
                let _ = write!(text, "{}\n{hex}", words.binary);
            }
            Err(error) => {
                let _ = write!(text, "{}: {error}", words.unreadable);
            }
        }
    }

    fn place_details(&self, place: &Place) -> Value {
        let words = self.words;
        let mut fields = vec![
            json!({"label": words.path, "value": preview::safe(&place.path.display().to_string())}),
        ];
        if let Some((free, whole)) = place.space {
            fields.push(json!({"label": words.free, "value": format!("{} / {}", size_text(free), size_text(whole))}));
        }
        let (inside, all) = listing::read(&place.path, false).unwrap_or_default();
        let mut text = format!("{all} {}\n", by_count(all, words.entry, words.entries));
        for one in inside.iter().take(50) {
            let _ = writeln!(
                text,
                "{} {}{}",
                icon(one, self.icons),
                preview::safe(&one.name),
                if one.folder() { "/" } else { "" }
            );
        }
        json!({"title": preview::safe(&place.name), "fields": fields, "text": text})
    }

    fn found_details(&self, id: &str) -> Result<Value> {
        let words = self.words;
        let (path, line) = match id.rsplit_once(SEP) {
            Some((path, line)) => (PathBuf::from(path), line.parse::<usize>().ok()),
            None => (PathBuf::from(id), None),
        };
        let (searched, by_content) = {
            let state = guard(&self.found);
            (state.words.clone(), state.by_content)
        };
        let searched = format!(
            "{} ({})",
            preview::safe(&searched),
            if by_content {
                words.by_content
            } else {
                words.by_name
            }
        );
        let Some(line) = line else {
            let mut details = self.entry_details(&path)?;
            if let Some(fields) = details["fields"].as_array_mut() {
                fields.insert(0, json!({"label": words.find_words, "value": searched}));
            }
            return Ok(details);
        };
        let mut text = String::new();
        let around = search::around(&path, line, FOUND_SIDE);
        // Numbered as a file's details number its lines.
        let width = around
            .last()
            .map_or(0, |(at, _)| at.to_string().len())
            .max(3);
        for (at, one) in around {
            let mark = if at == line { "▶" } else { " " };
            let _ = writeln!(text, "{mark}{at:>width$}  {one}");
        }
        Ok(json!({"title": file_name(&path),
            "fields": [{"label": words.find_words, "value": searched}, {"label": words.path, "value": preview::safe(&path.display().to_string())}, {"label": words.line, "value": line.to_string()}],
            "text": text}))
    }

    // ---- Actions ----

    /// The rows an action is on: those marked, else the one at the cursor.
    fn items(params: &Value) -> Result<Vec<String>> {
        let mut ids: Vec<String> = params
            .get("items")
            .and_then(Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .filter_map(Value::as_str)
                    .map(str::to_owned)
                    .collect()
            })
            .unwrap_or_default();
        if ids.is_empty() {
            ids.push(rpc::text(params, "item")?.to_owned());
        }
        Ok(ids)
    }

    fn form_text<'a>(params: &'a Value, field: &str) -> &'a str {
        params
            .pointer(&format!("/form/{field}"))
            .and_then(Value::as_str)
            .unwrap_or_default()
    }

    fn first_row(&self) -> String {
        listing::read(&self.folder(), self.hidden())
            .ok()
            .and_then(|(entries, _)| {
                entries
                    .first()
                    .map(|entry| entry.path.display().to_string())
            })
            .unwrap_or_default()
    }

    #[allow(clippy::too_many_lines)]
    fn act(self: &Arc<Self>, params: &Value) -> Result<Value> {
        let words = self.words;
        match rpc::text(params, "action")? {
            "enter" => {
                let path = PathBuf::from(rpc::text(params, "item")?);
                if !path.is_dir() {
                    // UnifyTerm 0.40 shows a file whole in place of the view (pages turned, a
                    // video played), and `h` comes back; an older one is told what keys do.
                    if self.hello.host_at_least(0, 40) && path.is_absolute() && path.is_file() {
                        return Ok(json!({"preview": path.display().to_string()}));
                    }
                    bail!("{}", words.not_a_folder_keys);
                }
                let dropped = self.go(&path)?;
                Ok(Self::opened(dropped, &self.first_row()))
            }
            "up" | "up_h" => {
                let folder = self.folder();
                let Some(parent) = folder
                    .parent()
                    .filter(|parent| !parent.as_os_str().is_empty())
                else {
                    bail!("{}", words.at_top);
                };
                let dropped = self.go(parent)?;
                Ok(Self::opened(dropped, &folder.display().to_string()))
            }
            "hidden" => {
                let now = {
                    let mut hidden = guard(&self.hidden);
                    *hidden = !*hidden;
                    *hidden
                };
                self.keep_view();
                self.manifest_again();
                self.tell_changed(FILES);
                Ok(json!({"note": if now { words.hidden_shown } else { words.hidden_hidden }}))
            }
            "edit" => self.edited(Self::form_text(params, "text")),
            "sync" => self.synced(),
            "open" => {
                let path = rpc::text(params, "item")?;
                if Path::new(path).symlink_metadata().is_err() {
                    bail!("{}: {}", words.gone, file_name(Path::new(path)));
                }
                if self.hello.host_at_least(0, 35) && rpc::host_opens(Path::new(path)) {
                    // UnifyTerm starts it: it stays when this plugin stops. A path it does not
                    // take (a control character in a name) is opened here, as before 0.35.
                    self.peer.open_path(Path::new(path), rpc::ASKED_WITHIN)?;
                } else {
                    // Its own words for a failure are only "IO error": the cause is said too.
                    opener::open(path).map_err(anyhow::Error::from)?;
                }
                Ok(json!({"note": format!("{}: {}", words.opened, file_name(Path::new(path)))}))
            }
            "editor" => {
                let item = rpc::text(params, "item")?;
                let (path, line) = match item.rsplit_once(SEP) {
                    Some((path, line)) => (path, line.parse::<usize>().ok()),
                    None => (item, None),
                };
                if Path::new(path).is_dir() {
                    bail!("{}", words.editor_folder);
                }
                let command = self.editor_command(Path::new(path), line)?;
                Ok(json!({"tab": {"title": file_name(Path::new(path)), "command": command}}))
            }
            "terminal" => {
                let folder = self.folder();
                let command = self.terminal_command(&folder)?;
                Ok(json!({"tab": {"title": shown_safe(&folder, &self.home), "command": command}}))
            }
            action @ ("copy" | "move") => self.copied(params, action == "move"),
            "trash" => {
                let paths: Vec<PathBuf> = Self::items(params)?
                    .into_iter()
                    .map(PathBuf::from)
                    .collect();
                if let Some(missing) = paths.iter().find(|path| path.symlink_metadata().is_err()) {
                    bail!("{}: {}", words.gone, file_name(missing));
                }
                let trashed = ops::to_trash(&paths);
                // Some may have gone before a failure: the view is read again either way.
                self.git.forget();
                self.manifest_again();
                self.tell_changed(FILES);
                trashed?;
                Ok(json!({"note": format!("{} ({})", words.trashed_note, paths.len())}))
            }
            "path" => {
                let paths = Self::items(params)?;
                let text = paths.join("\n");
                // The web page's: the host puts it on the clipboard of the phone the page is on
                // (`copy`, UnifyTerm 0.41), not this computer's.
                if self.hello.started_for == StartedFor::Web {
                    return Ok(json!({"copy": text}));
                }
                let mut clipboard = guard(&self.clipboard);
                if clipboard.is_none() {
                    *clipboard = Some(
                        arboard::Clipboard::new()
                            .map_err(|error| anyhow::anyhow!("{}: {error}", words.no_clipboard))?,
                    );
                }
                clipboard
                    .as_mut()
                    .context(words.no_clipboard)?
                    .set_text(text)
                    .map_err(|error| anyhow::anyhow!("{}: {error}", words.no_clipboard))?;
                Ok(json!({"note": format!("{} ({})", words.path_copied, paths.len())}))
            }
            // What agents are given is what the window's run writes (`current.json`).
            "give" if !self.hello.owns_window() => Ok(json!({"note": words.give_in_window})),
            "give" => {
                let paths: Vec<PathBuf> = Self::items(params)?
                    .into_iter()
                    .map(PathBuf::from)
                    .collect();
                let note = {
                    let mut current = guard(&self.current);
                    if current.given == paths {
                        current.given.clear();
                        words.given_cleared.to_owned()
                    } else {
                        let count = paths.len();
                        current.given = paths;
                        format!("{} ({count})", words.given_note)
                    }
                };
                self.write_current();
                Ok(json!({"note": note}))
            }
            "find" => self.find(params),
            "place_open" => {
                let path = PathBuf::from(rpc::text(params, "item")?);
                let dropped = self.go(&path)?;
                Ok(Self::opened(dropped, &self.first_row()))
            }
            "place_add" => {
                let folder = self.folder();
                // On the newest file: a place another run added meanwhile stays.
                self.theirs.change(|theirs| {
                    if theirs.places.iter().any(|place| native(place) == folder) {
                        bail!("{}", words.place_there);
                    }
                    theirs.places.push(folder.clone());
                    Ok(())
                })??;
                self.manifest_again();
                self.tell_changed(PLACES);
                Ok(
                    json!({"note": format!("{}: {}", words.place_added, shown_safe(&folder, &self.home))}),
                )
            }
            "place_remove" => {
                let path = PathBuf::from(rpc::text(params, "item")?);
                self.theirs.change(|theirs| {
                    let before = theirs.places.len();
                    theirs.places.retain(|place| native(place) != path);
                    if theirs.places.len() == before {
                        bail!("{}", words.place_not_theirs);
                    }
                    Ok(())
                })??;
                self.manifest_again();
                self.tell_changed(PLACES);
                Ok(json!({"note": words.place_removed}))
            }
            "found_open" => {
                let item = rpc::text(params, "item")?;
                let path = PathBuf::from(item.rsplit_once(SEP).map_or(item, |(path, _)| path));
                let folder = path.parent().context(words.gone)?.to_path_buf();
                let dropped = self.go(&folder)?;
                Ok(Self::opened(dropped, &path.display().to_string()))
            }
            other => bail!("no action {other:?}"),
        }
    }

    /// The answer of an action that showed a folder: the files view, the cursor on `item`.
    fn opened(dropped: Option<String>, item: &str) -> Value {
        let mut answer = json!({"open": {"view": FILES, "item": item}});
        if let Some(note) = dropped {
            answer["note"] = json!(note);
        }
        answer
    }

    fn edited(&self, text: &str) -> Result<Value> {
        let words = self.words;
        let token = text
            .lines()
            .next()
            .and_then(|first| first.trim().strip_prefix("# "))
            .and_then(|rest| rest.split_once(' '))
            .and_then(|(token, _)| token.parse::<u64>().ok());
        let snapshot = token
            .and_then(|token| {
                guard(&self.edits)
                    .iter()
                    .find(|kept| kept.token == token)
                    .cloned()
            })
            .context(words.edit_stale)?;
        // Another folder, or this one changed since the form was made: its checks were of a
        // folder that is not there any more.
        if snapshot.folder != self.folder() {
            bail!("{}", words.edit_stale);
        }
        if every_name(&snapshot.folder) != snapshot.every {
            // The form made again, so `i` gives the folder as it is now.
            self.manifest_again();
            bail!("{}", words.edit_stale);
        }
        let entries = snapshot
            .entries
            .as_ref()
            .map_err(|why| anyhow::anyhow!("{why}"))?;
        let changes = edit::plan(
            text,
            &snapshot.header,
            entries,
            &snapshot.unlisted,
            edit::Rules::here(),
        )
        .map_err(|refusal| anyhow::anyhow!("{}", self.refusal_text(&refusal)))?;
        if changes.is_empty() {
            *guard(&self.pending) = None;
            self.manifest_again();
            self.say(None, false);
            return Ok(json!({"note": words.edit_nothing}));
        }
        let count = changes.len();
        *guard(&self.pending) = Some(Pending {
            folder: snapshot.folder,
            changes,
            every: snapshot.every,
        });
        self.manifest_again();
        self.say(None, false);
        self.tell_changed(FILES);
        Ok(json!({"note": format!("{} ({count})", words.edit_kept)}))
    }

    fn refusal_text(&self, refusal: &edit::Refusal) -> String {
        let words = self.words;
        let at = |line: &usize| format!("{}{line}{}", words.line_at.0, words.line_at.1);
        match refusal {
            edit::Refusal::OtherFolder => words.edit_stale.to_owned(),
            edit::Refusal::NumberTwice { line } => format!("{}: {}", at(line), words.number_twice),
            edit::Refusal::NumberUnknown { line } => {
                format!("{}: {}", at(line), words.number_unknown)
            }
            edit::Refusal::EmptyName { line } => format!("{}: {}", at(line), words.empty_name),
            edit::Refusal::Leaves { line } => format!("{}: {}", at(line), words.leaves),
            edit::Refusal::BadName { line, name } => {
                format!("{}: {} {:?}", at(line), words.bad_name, one_line(name))
            }
            edit::Refusal::Twice { name } => format!("{} {:?}", words.name_twice, one_line(name)),
            edit::Refusal::IntoChanged { line, name } => {
                format!("{}: {} {:?}", at(line), words.into_changed, one_line(name))
            }
            edit::Refusal::UnderFile { line, file } => {
                format!("{}: {} {:?}", at(line), words.under_file, one_line(file))
            }
        }
    }

    fn synced(&self) -> Result<Value> {
        let words = self.words;
        let Some(pending) = guard(&self.pending).take() else {
            bail!("{}", words.nothing_waiting);
        };
        if pending.folder != self.folder() {
            bail!("{}", words.nothing_waiting);
        }
        // Changed since the edit (outside, or by `d`, `c`, `m` here): the changes were checked
        // against a folder that is not there any more. Let go, and said.
        if every_name(&pending.folder) != pending.every {
            self.manifest_again();
            self.say(None, false);
            bail!("{}", words.edit_stale);
        }
        let done = ops::apply(&pending.folder, &pending.changes, ops::to_trash);
        self.git.forget();
        self.manifest_again();
        self.tell_changed(FILES);
        self.say(None, false);
        match done.failed {
            None => Ok(json!({"note": format!("{} ({})", words.synced, done.done)})),
            Some((_, why)) => bail!(
                "{} {}/{}; {}: {}",
                words.synced_part,
                done.done,
                pending.changes.len(),
                words.stopped_at,
                shortened(&one_line(&why), SAID_MOST)
            ),
        }
    }

    fn copied(self: &Arc<Self>, params: &Value, moving: bool) -> Result<Value> {
        let words = self.words;
        let sources: Vec<PathBuf> = Self::items(params)?
            .into_iter()
            .map(PathBuf::from)
            .collect();
        let typed = Self::form_text(params, "path").trim();
        let chosen = Self::form_text(params, "to").trim();
        let folder = self.folder();
        let into = if typed.is_empty() {
            expanded(chosen, &self.home, &folder)
        } else {
            expanded(typed, &self.home, &folder)
        };
        if !into.is_dir() {
            bail!(
                "{}: {}",
                words.not_a_folder,
                preview::safe(&into.display().to_string())
            );
        }
        let taken = match Self::form_text(params, "taken") {
            text if text == words.taken_both => ops::Taken::Both,
            text if text == words.taken_replace => ops::Taken::Replace,
            _ => ops::Taken::Skip,
        };
        {
            let mut recent = guard(&self.recent);
            recent.folders.retain(|kept| *kept != into);
            recent.folders.insert(0, into.clone());
            recent.folders.truncate(RECENT_MOST);
            // The window's list: the web page's run keeps its own in memory.
            if self.hello.owns_window() {
                let _ = self.save(RECENT_FILE, &*recent);
            }
        }
        let count = sources.len();
        let plugin = Arc::clone(self);
        let target = into.clone();
        let (said, ended) = std::sync::mpsc::channel();
        // Big trees take longer than UnifyTerm waits for an action: done on a thread, said after.
        std::thread::spawn(move || {
            let moved = ops::copy_or_move(&sources, &target, taken, moving, ops::to_trash);
            let words = plugin.words;
            let mut text = format!(
                "{}: {} → {}",
                if moving { words.moved } else { words.copied },
                moved.done.len(),
                shown_safe(&target, &plugin.home)
            );
            if !moved.skipped.is_empty() {
                let _ = write!(text, " · {} {}", moved.skipped.len(), words.skipped);
            }
            let tone = if let Some(why) = &moved.failed {
                let _ = write!(text, " · {}", shortened(&one_line(why), SAID_MOST));
                "wrong"
            } else {
                "fine"
            };
            plugin.git.forget();
            plugin.manifest_again();
            if plugin.watches() {
                plugin.peer.changed(FILES, None);
                plugin.peer.status(&text, tone);
            }
            let _ = said.send((text, moved.failed.is_some()));
        });
        // The web page's run tells nothing later: its answer says how it went, when that comes
        // within the action's time (a longer one says it began, as in the window).
        if !self.watches()
            && let Ok((text, failed)) = ended.recv_timeout(self.hello.action_within())
        {
            if failed {
                bail!("{text}");
            }
            return Ok(json!({"note": text}));
        }
        Ok(
            json!({"note": format!("{} ({count}) → {}", if moving { words.moving } else { words.copying }, shown_safe(&into, &self.home))}),
        )
    }

    fn find(&self, params: &Value) -> Result<Value> {
        let words = self.words;
        let typed = one_line(Self::form_text(params, "words")).trim().to_owned();
        if typed.is_empty() {
            bail!("{}", words.find_empty);
        }
        let by_content = Self::form_text(params, "by") == words.by_content;
        let folder = self.folder();
        let hidden = self.hidden();
        {
            let mut state = guard(&self.found);
            if state.running {
                bail!("{}", words.find_running);
            }
            *state = FoundState {
                words: typed.clone(),
                by_content,
                folder: folder.clone(),
                running: true,
                found: search::Found::default(),
            };
        }
        self.tell_changed(FOUND);
        let found = Arc::clone(&self.found);
        let peer = self.peer.clone();
        let watches = self.watches();
        let home = self.home.clone();
        std::thread::spawn(move || {
            let by = if by_content {
                search::By::Content
            } else {
                search::By::Name
            };
            let result = search::find(&folder, &typed, by, hidden, FOUND_MOST);
            let text = format!(
                "{} {:?} · {} · {}{}",
                words.found_line,
                typed,
                shown_safe(&folder, &home),
                result.hits.len(),
                if result.cut { words.found_cut } else { "" }
            );
            {
                let mut state = guard(&found);
                state.found = result;
                state.running = false;
            }
            if watches {
                peer.changed(FOUND, None);
                peer.status(&text, "fine");
            }
        });
        Ok(json!({"note": words.finding, "open": {"view": FOUND, "item": ""}}))
    }

    /// What a tab runs to edit `path`: the setting `editor`, `VISUAL`, `EDITOR`, else `notepad`
    /// (Windows) or `vi`. At a line where the editor is known to take one.
    fn editor_command(&self, path: &Path, line: Option<usize>) -> Result<Vec<String>> {
        let set = self
            .editor
            .clone()
            .map_err(|why| anyhow::anyhow!("{why}"))?;
        let mut words: Vec<String> = match &set {
            Some(program) => {
                let mut words = vec![program.program.display().to_string()];
                words.extend(program.before.iter().cloned());
                words
            }
            None => ["VISUAL", "EDITOR"]
                .iter()
                .find_map(|name| {
                    std::env::var(name)
                        .ok()
                        .filter(|value| !value.trim().is_empty())
                })
                .map_or_else(
                    || vec![if cfg!(windows) { "notepad" } else { "vi" }.to_owned()],
                    |value| value.split_whitespace().map(str::to_owned).collect(),
                ),
        };
        let stem = Path::new(&words[0])
            .file_stem()
            .map(|stem| stem.to_string_lossy().to_lowercase())
            .unwrap_or_default();
        let path = path.display().to_string();
        match line {
            Some(line)
                if [
                    "vi", "vim", "nvim", "nano", "emacs", "kak", "micro", "hx", "helix",
                ]
                .contains(&stem.as_str()) =>
            {
                words.push(format!("+{line}"));
                words.push(path);
            }
            Some(line)
                if ["code", "codium", "cursor", "code-insiders"].contains(&stem.as_str()) =>
            {
                words.push("-g".to_owned());
                words.push(format!("{path}:{line}"));
            }
            _ => words.push(path),
        }
        Ok(words)
    }

    /// What a tab runs for a terminal in `folder`, the folder given as an argument, never in
    /// shell text.
    fn terminal_command(&self, folder: &Path) -> Result<Vec<String>> {
        let words = self.words;
        let set = self.shell.clone().map_err(|why| anyhow::anyhow!("{why}"))?;
        let program = match set {
            Some(program) => program,
            None if cfg!(windows) => Program::from_setting(None, "shell", "pwsh")
                .or_else(|_| Program::from_setting(None, "shell", "powershell"))
                .context(words.no_shell)?,
            None => {
                let shell = std::env::var("SHELL")
                    .ok()
                    .filter(|shell| !shell.trim().is_empty());
                Program {
                    program: PathBuf::from(shell.unwrap_or_else(|| "/bin/sh".to_owned())),
                    before: Vec::new(),
                }
            }
        };
        terminal_words(&program, folder).with_context(|| words.no_shell)
    }
}

/// The words of a tab that starts `program` in `folder`.
fn terminal_words(program: &Program, folder: &Path) -> Result<Vec<String>> {
    let stem = program
        .program
        .file_stem()
        .map(|stem| stem.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    let shown_program = program.program.display().to_string();
    let folder_text = folder.display().to_string();
    let mut words = vec![shown_program.clone()];
    words.extend(program.before.iter().cloned());
    if stem == "pwsh" || stem == "powershell" {
        // The folder inside a PowerShell string, its quotes doubled, the whole encoded: nothing of
        // it is read as a command.
        let script = format!(
            "Set-Location -LiteralPath '{}'",
            folder_text.replace('\'', "''")
        );
        let utf16: Vec<u8> = script.encode_utf16().flat_map(u16::to_le_bytes).collect();
        words.extend([
            "-NoExit".to_owned(),
            "-EncodedCommand".to_owned(),
            base64::engine::general_purpose::STANDARD.encode(utf16),
        ]);
        return Ok(words);
    }
    if stem == "cmd" {
        if folder_text.contains(['&', '|', '<', '>', '^', '%', '!', '"']) {
            bail!("cmd cannot be given this folder safely: set shell to pwsh");
        }
        words.extend([
            "/K".to_owned(),
            "cd".to_owned(),
            "/D".to_owned(),
            folder_text,
        ]);
        return Ok(words);
    }
    if cfg!(windows) && !["bash", "sh", "zsh", "dash", "ksh"].contains(&stem.as_str()) {
        bail!("{shown_program}: not a shell the plugin knows how to start in a folder");
    }
    // A POSIX shell (itself on Windows, `/bin/sh` elsewhere) changes to the folder, its first
    // argument, then becomes the person's shell.
    let runner = if cfg!(windows) {
        shown_program.clone()
    } else {
        "/bin/sh".to_owned()
    };
    let mut all = vec![
        runner,
        "-c".to_owned(),
        "cd -- \"$1\" || exit; shift; exec \"$0\" \"$@\"".to_owned(),
        shown_program,
        folder_text,
    ];
    all.extend(program.before.iter().cloned());
    Ok(all)
}

/// The name of `path` to show (a note, a title): control characters as symbols.
fn file_name(path: &Path) -> String {
    preview::safe(&path.file_name().map_or_else(
        || path.display().to_string(),
        |name| name.to_string_lossy().into_owned(),
    ))
}

/// A destination's words in the move form: `~/…` under the home folder, `/` between parts.
fn shown_path(path: &Path, home: &Path) -> String {
    shown(path, home)
}

pub fn size_text(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KiB", "MiB", "GiB", "TiB"];
    #[allow(clippy::cast_precision_loss)]
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} B")
    } else {
        format!("{value:.1} {}", UNITS[unit])
    }
}

#[cfg(unix)]
fn permissions(path: &Path) -> String {
    use std::os::unix::fs::PermissionsExt as _;
    let Ok(meta) = std::fs::symlink_metadata(path) else {
        return String::new();
    };
    let mode = meta.permissions().mode();
    let mut text = String::new();
    for shift in [6, 3, 0] {
        let bits = (mode >> shift) & 0o7;
        text.push(if bits & 4 != 0 { 'r' } else { '-' });
        text.push(if bits & 2 != 0 { 'w' } else { '-' });
        text.push(if bits & 1 != 0 { 'x' } else { '-' });
    }
    text
}

#[cfg(not(unix))]
fn permissions(path: &Path) -> String {
    match std::fs::symlink_metadata(path) {
        Ok(meta) if meta.permissions().readonly() => "read-only".to_owned(),
        Ok(_) => "read-write".to_owned(),
        Err(_) => String::new(),
    }
}

/// The plugin as the protocol's loop holds it: shared with the threads that copy and find.
struct Shared(Arc<Plugin>);

impl rpc::Plugin for Shared {
    fn manifest(&self) -> Value {
        self.0.manifest_of()
    }

    fn answer(&self, method: &str, params: &Value) -> std::result::Result<Value, Refusal> {
        let plugin = &self.0;
        // A run for agents changes nothing and shows nothing. Held here, not left to what
        // UnifyTerm asks of it.
        if plugin.for_tools() && method != "tool/call" {
            return Err(anyhow::anyhow!("a run for agents only answers its tools").into());
        }
        match method {
            "rows/list" => Ok(plugin.rows(params)?),
            "row/get" => Ok(plugin.row(params)?),
            "stats/get" if plugin.hello.host_at_least(0, 25) => Ok(plugin.stats(params)?),
            "action/run" => Ok(plugin.act(params)?),
            "tool/call" => Ok(tools::call(plugin, params)),
            other => Err(Refusal::no_method(other)),
        }
    }

    /// For the web page: it browses on its own (starting where the window was), writes none of
    /// the window's files, shares the places, and tells nothing.
    fn knows_web(&self) -> bool {
        true
    }

    fn start(self: Arc<Self>) {
        let plugin = &self.0;
        if plugin.hello.started_for == StartedFor::Window {
            plugin.write_current();
            plugin.say(None, false);
        }
    }

    fn stop(&self) {}
}

fn main() {
    rpc::serve("files", |hello, peer| {
        Shared(Arc::new(Plugin::greeted(hello, peer)))
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_are_shown_under_home_and_expanded_back() {
        let home = Path::new("/home/a");
        assert_eq!(shown(Path::new("/home/a"), home), "~");
        assert_eq!(
            shown(Path::new("/home/a/p"), home),
            format!("~{}p", std::path::MAIN_SEPARATOR)
        );
        assert_eq!(shown(Path::new("/srv"), home), "/srv");
        assert_eq!(
            expanded("~/p", home, Path::new("/x")),
            PathBuf::from("/home/a/p")
        );
        assert_eq!(
            expanded("sub", home, Path::new("/x")),
            PathBuf::from("/x/sub")
        );
        assert_eq!(
            expanded("~", home, Path::new("/x")),
            PathBuf::from("/home/a")
        );
    }

    #[test]
    fn paths_are_in_the_system_s_separators_whoever_wrote_them() {
        let as_text = |path: PathBuf| path.display().to_string();
        if cfg!(windows) {
            assert_eq!(
                as_text(native(Path::new(r"C:/Users/a\docs/x.md"))),
                r"C:\Users\a\docs\x.md"
            );
            assert_eq!(
                as_text(native(Path::new("//srv/share/a"))),
                r"\\srv\share\a"
            );
            let home = Path::new(r"C:\Users\a");
            assert_eq!(
                as_text(expanded("~/projects/one", home, home)),
                r"C:\Users\a\projects\one"
            );
            assert_eq!(as_text(expanded("C:/srv/data", home, home)), r"C:\srv\data");
            assert_eq!(
                as_text(expanded("sub/dir", home, Path::new("D:/x"))),
                r"D:\x\sub\dir"
            );
            assert_eq!(
                as_text(expanded("~", Path::new("C:/Users/a"), home)),
                r"C:\Users\a"
            );
        } else {
            assert_eq!(
                as_text(native(Path::new(r"/srv/a\b"))),
                r"/srv/a\b",
                "a name may hold \\ here"
            );
        }
    }

    #[test]
    fn a_terminal_is_given_the_folder_as_an_argument() {
        let folder = Path::new("/tmp/it's & $(x)");
        let pwsh = Program {
            program: PathBuf::from("pwsh"),
            before: Vec::new(),
        };
        let words = terminal_words(&pwsh, folder).expect("words");
        assert_eq!(&words[..3], ["pwsh", "-NoExit", "-EncodedCommand"]);
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(&words[3])
            .expect("base64");
        let units: Vec<u16> = bytes
            .chunks(2)
            .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
            .collect();
        assert_eq!(
            String::from_utf16(&units).expect("utf-16"),
            "Set-Location -LiteralPath '/tmp/it''s & $(x)'"
        );
        let cmd = Program {
            program: PathBuf::from("cmd"),
            before: Vec::new(),
        };
        assert!(
            terminal_words(&cmd, folder).is_err(),
            "cmd would read the &"
        );
        if !cfg!(windows) {
            let zsh = Program {
                program: PathBuf::from("/bin/zsh"),
                before: Vec::new(),
            };
            let words = terminal_words(&zsh, folder).expect("words");
            assert_eq!(words[0], "/bin/sh");
            assert_eq!(words[3], "/bin/zsh");
            assert_eq!(
                words[4], "/tmp/it's & $(x)",
                "an argument, never in the script"
            );
        }
    }

    #[test]
    fn sizes_and_icons() {
        assert_eq!(size_text(512), "512 B");
        assert_eq!(size_text(1536), "1.5 KiB");
        assert_eq!(file_icon("main.RS"), "🦀");
        assert_eq!(file_icon("Dockerfile"), "🐳");
        assert_eq!(file_icon("noext"), "📄");
    }

    #[test]
    fn icons_follow_the_window_s_font_unless_set() {
        let hello = |settings: Value, nerd: Option<bool>| {
            let mut host = json!({"version": "0.36.0"});
            if let Some(nerd) = nerd {
                host["nerdFont"] = json!(nerd);
            }
            Hello::read(&json!({"host": host, "settings": settings}))
        };
        let of = |settings: Value, nerd: Option<bool>| Icons::of(&hello(settings, nerd));
        assert_eq!(of(json!({}), Some(true)), Ok(Icons::Nerd), "not set: auto");
        assert_eq!(of(json!({}), Some(false)), Ok(Icons::Emoji));
        assert_eq!(
            of(json!({}), None),
            Ok(Icons::Emoji),
            "an older host: emoji, as 0.1.1"
        );
        assert_eq!(of(json!({"icons": " auto "}), Some(true)), Ok(Icons::Nerd));
        assert_eq!(of(json!({"icons": "auto"}), None), Ok(Icons::Emoji));
        assert_eq!(
            of(json!({"icons": "emoji"}), Some(true)),
            Ok(Icons::Emoji),
            "set: whatever the font"
        );
        assert_eq!(of(json!({"icons": "nerd"}), Some(false)), Ok(Icons::Nerd));
        assert_eq!(of(json!({"icons": "nerd"}), None), Ok(Icons::Nerd));
        for odd in [json!("NERD"), json!(true), json!(5)] {
            let said = of(json!({"icons": odd}), Some(true)).expect_err("odd");
            assert!(said.contains("(auto, emoji or nerd)"), "{said}");
        }
    }

    #[test]
    fn nerd_icons_are_keepane_s_and_each_one_private_use_character() {
        assert_eq!(nerd_file_icon("main.RS"), "\u{e7a8}");
        assert_eq!(nerd_file_icon("Dockerfile"), "\u{f308}");
        assert_eq!(
            nerd_file_icon("README.txt"),
            "\u{e73e}",
            "a readme by its stem"
        );
        assert_eq!(nerd_file_icon(".gitignore"), "\u{e702}");
        assert_eq!(nerd_file_icon("LICENSE"), "\u{f0219}");
        assert_eq!(nerd_file_icon("song.MP3"), "\u{f1c7}", "only here");
        assert_eq!(nerd_file_icon("noext"), "\u{f15b}");
        assert_eq!(nerd_file_icon("x.unknown"), "\u{f15b}");
        let private = |c: char| {
            ('\u{e000}'..='\u{f8ff}').contains(&c) || ('\u{f0000}'..='\u{ffffd}').contains(&c)
        };
        let every = NERD_BY_NAME
            .iter()
            .chain(NERD_BY_EXT)
            .map(|(_, icon)| *icon);
        for icon in every.chain([
            "\u{f0c1}", "\u{f07b}", "\u{f127}", "\u{f15b}", "\u{f015}", "\u{f0a0}",
        ]) {
            let chars: Vec<char> = icon.chars().collect();
            assert!(chars.len() == 1 && private(chars[0]), "{icon:?}");
        }
        // Each color is one UnifyTerm knows, of an icon this plugin shows; an emoji has none.
        let shown: std::collections::BTreeSet<&str> = NERD_BY_NAME
            .iter()
            .chain(NERD_BY_EXT)
            .map(|(_, icon)| *icon)
            .chain(["\u{f0c1}", "\u{f07b}", "\u{f127}", "\u{f015}", "\u{f0a0}"])
            .collect();
        let usual = ["red", "green", "yellow", "blue", "magenta", "cyan"];
        let mut colored = std::collections::BTreeSet::new();
        for (icon, color) in NERD_COLORS {
            assert!(shown.contains(icon), "{icon:?} is shown");
            assert!(usual.contains(color), "{color}");
            assert!(colored.insert(*icon), "{icon:?} twice");
        }
        assert_eq!(icon_color("\u{f07b}"), Some("blue"));
        assert_eq!(icon_color("\u{e7a8}"), Some("red"));
        assert_eq!(icon_color("\u{f15b}"), None, "a file of no known kind");
        assert_eq!(icon_color("📁"), None);
        // An extension in two kinds would make the second never used.
        let mut seen = std::collections::BTreeSet::new();
        for (exts, _) in NERD_BY_EXT {
            for ext in *exts {
                assert!(seen.insert(*ext), "{ext} twice");
            }
        }
    }
}
