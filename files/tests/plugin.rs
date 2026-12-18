//! The plugin as UnifyTerm runs it: started and spoken to by UnifyTerm's own client
//! (`unifyterm-plugin`), on folders made here. Every name and value here is made up.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use unifyterm_plugin::client::{Client, Refused};
use unifyterm_plugin::host::{Host, Open};
use unifyterm_plugin::types::{
    ActionDone, ActionRunParams, FormValue, HostInfo, InitializeParams, ItemsListParams, Row,
    RowGetParams, StartedFor, StatsGetParams, ToolCallParams,
};
use unifyterm_plugin::wire::{Call, CallTool, GetRow, GetStats, ListRows, Notice, RunAction};

/// `rows/list` read as it came, counts and all (the 0.30 client has no counts).
struct ListRaw;
impl Call for ListRaw {
    const METHOD: &'static str = "rows/list";
    type Params = ItemsListParams;
    type Answer = Value;
}

fn raw(client: &mut Client, filter: &str, query: Option<&str>) -> Value {
    client
        .call::<ListRaw>(&ItemsListParams {
            view: "files".into(),
            filter: Some(filter.into()),
            query: query.map(str::to_owned),
            cursor: None,
        })
        .expect("rows")
}

/// The longest a test waits for what the plugin does in the background.
const WAIT: Duration = Duration::from_secs(30);
const NEW: &str = "0.30.0";
const SEP: char = '\u{1f}';
/// The keys UnifyTerm takes in a table: never an action's.
const TAKEN: &str = "jkgGsS zq?/fFh1234[]";

fn plugin() -> String {
    env!("CARGO_BIN_EXE_unifyterm-files").to_owned()
}

struct Fixture {
    root: tempfile::TempDir,
    data: tempfile::TempDir,
}

impl Fixture {
    /// A folder with docs/guide.md, src/main.rs, notes.txt (with an escape), blob.bin, .env.
    fn new() -> Self {
        let root = tempfile::tempdir().expect("a folder");
        let at = root.path();
        std::fs::create_dir_all(at.join("docs")).expect("made");
        std::fs::create_dir_all(at.join("src")).expect("made");
        std::fs::write(at.join("docs/guide.md"), "# Guide\n\nThe port is 8080.\n").expect("made");
        std::fs::write(at.join("src/main.rs"), "fn main() {\n    serve(8080);\n}\n").expect("made");
        std::fs::write(at.join("notes.txt"), "one\n\ttwo\x1b[31m red\nthree\n").expect("made");
        std::fs::write(at.join("blob.bin"), b"\x89PNG\x00\x01\x02made-up").expect("made");
        std::fs::write(at.join(".env"), "TOKEN=made-up\n").expect("made");
        Self {
            root,
            data: tempfile::tempdir().expect("a data folder"),
        }
    }

    /// `rel` with `/` between its parts, as the system writes it.
    fn path(&self, rel: &str) -> PathBuf {
        rel.split('/')
            .filter(|part| !part.is_empty())
            .fold(self.root.path().to_path_buf(), |path, part| path.join(part))
    }

    fn id(&self, rel: &str) -> String {
        self.path(rel).display().to_string()
    }

    fn settings(&self) -> Value {
        json!({"start": self.root.path().display().to_string()})
    }

    fn params(&self, settings: &Value, started_for: StartedFor) -> InitializeParams {
        InitializeParams {
            protocol: unifyterm_plugin::PROTOCOL,
            host: HostInfo {
                name: "UnifyTerm".into(),
                version: NEW.into(),
                os: std::env::consts::OS.into(),
                nerd_font: None,
                settings: serde_json::Map::new(),
            },
            data_dir: self.data.path().to_path_buf(),
            settings: settings.clone(),
            proxy: None,
            locale: "en".into(),
            started_for,
        }
    }

    fn start(&self, settings: &Value, started_for: StartedFor) -> Client {
        let (client, left_out) = Client::start(
            &[plugin()],
            &self.params(settings, started_for),
            Host::new("files", None),
        )
        .expect("started and greeted");
        assert!(
            left_out.is_empty(),
            "UnifyTerm leaves nothing out: {left_out:?}"
        );
        client
    }

    fn window(&self) -> Client {
        self.start(&self.settings(), StartedFor::Window)
    }

    fn agents(&self) -> Client {
        self.start(&self.settings(), StartedFor::Tools)
    }

    fn names(&self, rel: &str) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(self.path(rel))
            .expect("read")
            .map(|entry| {
                entry
                    .expect("an entry")
                    .file_name()
                    .to_string_lossy()
                    .into_owned()
            })
            .collect();
        names.sort();
        names
    }

    /// Every file of the data folder and its bytes.
    fn kept(&self) -> BTreeMap<String, Vec<u8>> {
        std::fs::read_dir(self.data.path())
            .expect("read")
            .filter_map(Result::ok)
            .filter(|entry| entry.path().is_file())
            .map(|entry| {
                (
                    entry.file_name().to_string_lossy().into_owned(),
                    std::fs::read(entry.path()).expect("read"),
                )
            })
            .collect()
    }
}

fn rows(client: &mut Client, view: &str, filter: Option<&str>) -> Vec<Row> {
    client
        .call::<ListRows>(&ItemsListParams {
            view: view.into(),
            filter: filter.map(str::to_owned),
            query: None,
            cursor: None,
        })
        .expect("rows")
        .rows
}

fn cell(row: &Row, id: &str) -> String {
    match row.cells.get(id) {
        Some(Value::String(text)) => text.clone(),
        Some(Value::Object(tag)) => tag
            .get("text")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned(),
        Some(other) => other.to_string(),
        None => String::new(),
    }
}

fn names_of(rows: &[Row]) -> Vec<String> {
    rows.iter().map(|row| cell(row, "name")).collect()
}

fn until(what: &str, mut done: impl FnMut() -> bool) {
    let deadline = Instant::now() + WAIT;
    while !done() {
        assert!(Instant::now() < deadline, "waited too long: {what}");
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn details(client: &mut Client, view: &str, id: &str) -> (BTreeMap<String, String>, String) {
    let row = client
        .call::<GetRow>(&RowGetParams {
            view: view.into(),
            id: id.into(),
        })
        .expect("details");
    (
        row.fields
            .into_iter()
            .map(|field| (field.label, field.value))
            .collect(),
        row.text,
    )
}

fn run_on(
    client: &mut Client,
    view: &str,
    action: &str,
    item: Option<&str>,
    items: Option<&[String]>,
    form: Option<&[(&str, &str)]>,
) -> anyhow::Result<ActionDone> {
    client.call_waiting::<RunAction>(
        &ActionRunParams {
            action: action.into(),
            view: view.into(),
            item: item.map(str::to_owned),
            message: None,
            compose: None,
            form: form.map(|fields| {
                fields
                    .iter()
                    .map(|(id, value)| ((*id).to_owned(), FormValue::Text((*value).to_owned())))
                    .collect()
            }),
            items: items.map(<[String]>::to_vec),
        },
        Duration::from_mins(1),
    )
}

fn run(
    client: &mut Client,
    action: &str,
    item: Option<&str>,
    form: Option<&[(&str, &str)]>,
) -> anyhow::Result<ActionDone> {
    run_on(client, "files", action, item, None, form)
}

fn reason(error: &anyhow::Error) -> String {
    error
        .downcast_ref::<Refused>()
        .map_or_else(|| format!("{error:#}"), |refused| refused.message.clone())
}

/// The manifest as the client holds it now (every `manifest/changed` taken).
fn manifest(client: &mut Client) -> Value {
    let _ = client.notices(Duration::from_millis(100));
    serde_json::to_value(&client.manifest).expect("a manifest")
}

fn action<'a>(manifest: &'a Value, id: &str) -> &'a Value {
    manifest["actions"]
        .as_array()
        .expect("actions")
        .iter()
        .find(|action| action["id"] == id)
        .unwrap_or_else(|| panic!("no action {id}"))
}

/// The text the edit form is filled with now.
fn edit_text(client: &mut Client) -> String {
    let manifest = manifest(client);
    action(&manifest, "edit")["input"]["form"]["fields"][0]["value"]
        .as_str()
        .expect("a value")
        .to_owned()
}

fn tool(client: &mut Client, name: &str, arguments: Value) -> (bool, String) {
    let done = client
        .call::<CallTool>(&ToolCallParams {
            name: name.into(),
            arguments,
        })
        .expect("answered");
    let text = done
        .content
        .iter()
        .map(|part| part.text.clone())
        .collect::<Vec<_>>()
        .join("\n");
    (done.is_error, text)
}

fn statuses(client: &mut Client, wait: Duration) -> Vec<(String, String)> {
    client
        .notices(wait)
        .into_iter()
        .filter_map(|notice| match notice {
            Notice::Status(status) => Some((status.text, format!("{:?}", status.tone))),
            _ => None,
        })
        .collect()
}

/// Takes out of the system's trash what a test put there (Windows and Linux can; macOS cannot).
#[cfg(any(windows, all(unix, not(target_os = "macos"))))]
fn purge(folder: &std::path::Path, names: &[&str]) {
    let Some(dir) = folder.file_name() else {
        return;
    };
    let ours: Vec<trash::TrashItem> = trash::os_limited::list()
        .unwrap_or_default()
        .into_iter()
        .filter(|item| {
            item.original_parent.ends_with(dir)
                && names
                    .iter()
                    .any(|name| item.name.to_string_lossy() == *name)
        })
        .collect();
    let _ = trash::os_limited::purge_all(ours);
}

#[test]
fn the_manifest_offers_three_views_and_no_key_unifyterm_takes() {
    let fixture = Fixture::new();
    let mut client = fixture.window();
    let manifest = manifest(&mut client);
    let views: Vec<&str> = manifest["views"]
        .as_array()
        .expect("views")
        .iter()
        .filter_map(|view| view["id"].as_str())
        .collect();
    assert_eq!(views, ["files", "places", "found"]);
    let mut by_view: BTreeMap<String, Vec<char>> = BTreeMap::new();
    for action in manifest["actions"].as_array().expect("actions") {
        let key = action["key"]
            .as_str()
            .expect("a key")
            .chars()
            .next()
            .expect("one");
        assert!(!TAKEN.contains(key), "{key} is UnifyTerm's");
        for view in action["views"].as_array().expect("views") {
            let keys = by_view
                .entry(view.as_str().expect("an id").to_owned())
                .or_default();
            assert!(!keys.contains(&key), "{key} twice in {view}");
            keys.push(key);
        }
    }
    let tools: Vec<&str> = manifest["tools"]
        .as_array()
        .expect("tools")
        .iter()
        .filter_map(|tool| tool["name"].as_str())
        .collect();
    assert_eq!(tools, ["current", "list", "search"]);
    let text = edit_text(&mut client);
    let first = text.lines().next().expect("a header");
    assert!(
        first.starts_with("# ") && first.ends_with(&fixture.root.path().display().to_string()),
        "{first}"
    );
    assert_eq!(
        text.lines().skip(1).collect::<Vec<_>>(),
        ["/001 docs/", "/002 src/", "/003 blob.bin", "/004 notes.txt"]
    );
}

#[test]
fn the_window_lists_folders_first_and_shows_hidden_ones_when_asked() {
    let fixture = Fixture::new();
    let mut client = fixture.window();
    let listed = rows(&mut client, "files", None);
    assert_eq!(
        names_of(&listed),
        ["📁 docs/", "📁 src/", "📄 blob.bin", "📄 notes.txt"]
    );
    assert_eq!(listed[0].id, fixture.id("docs"));
    assert_eq!(
        cell(&listed[3], "size"),
        (b"one\n\ttwo\x1b[31m red\nthree\n".len()).to_string()
    );
    assert!(
        !listed[0].cells.contains_key("size"),
        "a folder has no size"
    );
    let done = run(&mut client, "hidden", None, None).expect("shown");
    assert_eq!(done.note.as_deref(), Some("Hidden entries shown"));
    let listed = rows(&mut client, "files", None);
    let env = listed
        .iter()
        .find(|row| row.id == fixture.id(".env"))
        .expect("shown");
    assert!(
        format!("{:?}", env.tone).contains("Faint"),
        "{:?}",
        env.tone
    );
    assert!(
        edit_text(&mut client).contains(" .env\n"),
        "the edit follows"
    );
    run(&mut client, "hidden", None, None).expect("hidden");
    assert!(
        !rows(&mut client, "files", None)
            .iter()
            .any(|row| row.id == fixture.id(".env"))
    );
    // Kept for the next run.
    drop(client);
    let mut again = fixture.window();
    assert_eq!(rows(&mut again, "files", None).len(), 4);
}

#[test]
fn enter_and_up_move_between_folders_and_choose_the_row() {
    let fixture = Fixture::new();
    let mut client = fixture.window();
    let done = run(&mut client, "enter", Some(&fixture.id("docs")), None).expect("entered");
    let open = done.open.expect("opens");
    assert_eq!(
        (open.view.as_str(), open.item),
        ("files", fixture.id("docs/guide.md"))
    );
    assert_eq!(names_of(&rows(&mut client, "files", None)), ["📝 guide.md"]);
    assert!(
        edit_text(&mut client).contains("\n/001 guide.md\n"),
        "the edit follows the folder"
    );
    let done = run(&mut client, "up", None, None).expect("up");
    assert_eq!(
        done.open.expect("opens").item,
        fixture.id("docs"),
        "the cursor on the folder left"
    );
    assert_eq!(rows(&mut client, "files", None).len(), 4);
    let refused =
        run(&mut client, "enter", Some(&fixture.id("notes.txt")), None).expect_err("a file");
    assert!(
        reason(&refused).contains("Not a folder"),
        "{}",
        reason(&refused)
    );
    // Kept for the next run.
    run(&mut client, "enter", Some(&fixture.id("src")), None).expect("entered");
    drop(client);
    let mut again = fixture.window();
    assert_eq!(names_of(&rows(&mut again, "files", None)), ["🦀 main.rs"]);
}

#[test]
fn details_show_text_with_numbers_controls_as_symbols_and_binary_as_hex() {
    let fixture = Fixture::new();
    let mut client = fixture.window();
    let (fields, text) = details(&mut client, "files", &fixture.id("notes.txt"));
    assert_eq!(fields.get("Kind").map(String::as_str), Some("file"));
    assert_eq!(text, "  1  one\n  2      two\u{241b}[31m red\n  3  three\n");
    let (_, text) = details(&mut client, "files", &fixture.id("blob.bin"));
    assert!(
        text.starts_with("Not text: its first bytes\n00000000  89 50 4e 47 00 01"),
        "{text}"
    );
    let (fields, text) = details(&mut client, "files", &fixture.id("docs"));
    assert_eq!(fields.get("Kind").map(String::as_str), Some("folder"));
    assert_eq!(text, "1 entry\n📝 guide.md\n");
    let gone = client
        .call::<GetRow>(&RowGetParams {
            view: "files".into(),
            id: fixture.id("never-there"),
        })
        .expect_err("gone");
    assert!(reason(&gone).contains("not there"), "{}", reason(&gone));
}

#[test]
fn an_edit_is_kept_until_sync_and_then_done_in_order() {
    let fixture = Fixture::new();
    let mut client = fixture.window();
    let text = edit_text(&mut client);
    let edited = text
        .replace("/004 notes.txt", "/004 notes/2026.txt")
        .replace("/003 blob.bin", "/003 picture.bin")
        + "todo.md\narchive/old/\n";
    let done = run(&mut client, "edit", None, Some(&[("text", &edited)])).expect("kept");
    assert_eq!(done.note.as_deref(), Some("Changes kept: = does them (4)"));
    assert_eq!(
        fixture.names(""),
        [".env", "blob.bin", "docs", "notes.txt", "src"],
        "nothing done yet"
    );
    let manifest = manifest(&mut client);
    let asked = action(&manifest, "sync")["confirm"]
        .as_str()
        .expect("a question")
        .to_owned();
    assert_eq!(
        asked,
        "Do these changes? (4)\nrename blob.bin → picture.bin\nrename notes.txt → notes/2026.txt\nnew todo.md\nnew archive/old/"
    );
    let stats = client
        .call::<GetStats>(&StatsGetParams {
            view: "files".into(),
            filter: None,
            item: None,
        })
        .expect("numbers");
    let waiting = stats
        .stats
        .iter()
        .find(|stat| stat.label == "Changes waiting")
        .expect("there");
    assert_eq!(waiting.value, json!(4));
    let done = run(&mut client, "sync", None, None).expect("done");
    assert_eq!(done.note.as_deref(), Some("Changes done (4)"));
    assert_eq!(
        fixture.names(""),
        [
            ".env",
            "archive",
            "docs",
            "notes",
            "picture.bin",
            "src",
            "todo.md"
        ]
    );
    assert_eq!(fixture.names("notes"), ["2026.txt"]);
    assert!(fixture.path("archive/old").is_dir());
    assert!(
        action(&manifest_after(&mut client), "sync")
            .get("confirm")
            .is_none(),
        "nothing waits"
    );
    let refused = run(&mut client, "sync", None, None).expect_err("nothing waits");
    assert!(
        reason(&refused).starts_with("No changes waiting"),
        "{}",
        reason(&refused)
    );
    let text = edit_text(&mut client);
    assert!(text.contains("/003 notes/\n"), "the edit follows: {text}");
}

fn manifest_after(client: &mut Client) -> Value {
    manifest(client)
}

#[test]
fn names_can_swap_and_case_can_change() {
    let fixture = Fixture::new();
    let mut client = fixture.window();
    let edited = edit_text(&mut client)
        .replace("/003 blob.bin", "/003 notes.txt")
        .replace("/004 notes.txt", "/004 blob.bin")
        .replace("/002 src/", "/002 Src/");
    run(&mut client, "edit", None, Some(&[("text", &edited)])).expect("kept");
    run(&mut client, "sync", None, None).expect("done");
    assert!(
        std::fs::read(fixture.path("notes.txt"))
            .expect("read")
            .starts_with(b"\x89PNG"),
        "swapped"
    );
    assert!(
        fixture.names("").contains(&"Src".to_owned()),
        "{:?}",
        fixture.names("")
    );
    assert!(
        !fixture
            .names("")
            .iter()
            .any(|name| name.starts_with(".files-renaming"))
    );
}

#[test]
fn a_wrong_or_stale_edit_is_refused_and_leaving_lets_changes_go() {
    let fixture = Fixture::new();
    let mut client = fixture.window();
    let text = edit_text(&mut client);
    let twice = text.clone() + "/003 again\n";
    let refused = run(&mut client, "edit", None, Some(&[("text", &twice)])).expect_err("twice");
    assert_eq!(reason(&refused), "Line 6: a number written twice");
    let taken = text.clone() + "notes.txt\n";
    let refused = run(&mut client, "edit", None, Some(&[("text", &taken)])).expect_err("taken");
    assert_eq!(
        reason(&refused),
        "Two entries would have the name \"notes.txt\""
    );
    let out = text.replace("/004 notes.txt", "/004 ../notes.txt");
    let refused = run(&mut client, "edit", None, Some(&[("text", &out)])).expect_err("leaves");
    assert_eq!(reason(&refused), "Line 5: a name that leaves the folder");
    // Kept, then the folder left: let go, and the old form is stale.
    let renamed = text.replace("/004 notes.txt", "/004 kept.txt");
    run(&mut client, "edit", None, Some(&[("text", &renamed)])).expect("kept");
    let done = run(&mut client, "enter", Some(&fixture.id("docs")), None).expect("entered");
    assert_eq!(
        done.note.as_deref(),
        Some("The changes waiting were let go (1)")
    );
    run(&mut client, "up", None, None).expect("up");
    let refused = run(&mut client, "edit", None, Some(&[("text", &renamed)])).expect_err("stale");
    assert_eq!(reason(&refused), "The folder changed: press i again");
    assert!(fixture.path("notes.txt").is_file(), "nothing done");
    let refused = run(&mut client, "sync", None, None).expect_err("let go");
    assert!(reason(&refused).starts_with("No changes waiting"));
}

#[test]
fn the_edit_follows_a_folder_changed_outside() {
    let fixture = Fixture::new();
    let mut client = fixture.window();
    let before = edit_text(&mut client);
    std::fs::write(fixture.path("added.md"), "x").expect("made");
    rows(&mut client, "files", None);
    let after = edit_text(&mut client);
    assert_ne!(before.lines().next(), after.lines().next(), "a new header");
    assert!(after.contains(" added.md\n"), "{after}");
}

#[cfg(any(windows, all(unix, not(target_os = "macos"))))]
#[test]
fn trash_takes_the_rows_marked_and_an_edit_trashes_lines_gone() {
    let fixture = Fixture::new();
    let mut client = fixture.window();
    let marked = [fixture.id("notes.txt"), fixture.id("blob.bin")];
    let manifest = manifest(&mut client);
    assert_eq!(action(&manifest, "trash")["many"], true);
    let done = run_on(
        &mut client,
        "files",
        "trash",
        Some(&marked[0]),
        Some(&marked),
        None,
    )
    .expect("trashed");
    assert_eq!(done.note.as_deref(), Some("Moved to the trash (2)"));
    assert_eq!(fixture.names(""), [".env", "docs", "src"]);
    let edited: String = edit_text(&mut client)
        .lines()
        .filter(|line| !line.ends_with(" src/"))
        .fold(String::new(), |text, line| text + line + "\n");
    run(&mut client, "edit", None, Some(&[("text", &edited)])).expect("kept");
    run(&mut client, "sync", None, None).expect("done");
    assert_eq!(fixture.names(""), [".env", "docs"]);
    purge(fixture.root.path(), &["notes.txt", "blob.bin", "src"]);
}

#[test]
fn copies_and_moves_go_where_the_form_says() {
    let fixture = Fixture::new();
    let mut client = fixture.window();
    let notes = [fixture.id("notes.txt")];
    let copy = |client: &mut Client, taken: &str, moving: bool, item: &[String]| {
        run_on(
            client,
            "files",
            if moving { "move" } else { "copy" },
            Some(&item[0]),
            Some(item),
            Some(&[("to", "~"), ("path", "docs"), ("taken", taken)]),
        )
        .expect("started")
    };
    let done = copy(&mut client, "Skip it", false, &notes);
    assert!(done.note.expect("a note").starts_with("Copying (1) → "));
    until("the copy", || fixture.path("docs/notes.txt").is_file());
    copy(&mut client, "Skip it", false, &notes);
    copy(&mut client, "Keep both", false, &notes);
    until("the second copy", || {
        fixture.path("docs/notes 2.txt").is_file()
    });
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(
        fixture.names("docs"),
        ["guide.md", "notes 2.txt", "notes.txt"],
        "the skip made none"
    );
    copy(
        &mut client,
        "Skip it",
        true,
        &[fixture.id("blob.bin"), fixture.id("src")],
    );
    until("the move", || {
        !fixture.path("blob.bin").exists() && !fixture.path("src").exists()
    });
    assert!(
        fixture.path("docs/src/main.rs").is_file(),
        "a folder moved whole"
    );
    let manifest = manifest(&mut client);
    let first = action(&manifest, "copy")["input"]["form"]["fields"][0]["value"].clone();
    assert!(
        first.as_str().is_some_and(|to| to.ends_with("docs")),
        "the folder used comes first: {first}"
    );
    let refused = run_on(
        &mut client,
        "files",
        "copy",
        Some(&notes[0]),
        None,
        Some(&[
            ("to", "~"),
            ("path", "no-such-folder"),
            ("taken", "Skip it"),
        ]),
    )
    .expect_err("no folder");
    assert!(reason(&refused).starts_with("Not a folder"));
}

#[test]
fn find_by_name_and_by_content_then_show_in_its_folder() {
    let fixture = Fixture::new();
    let mut client = fixture.window();
    let done = run(
        &mut client,
        "find",
        None,
        Some(&[("words", "8080"), ("by", "Content")]),
    )
    .expect("finding");
    assert_eq!(done.open.expect("opens").view, "found");
    let mut found = Vec::new();
    until("the search", || {
        found = rows(&mut client, "found", None);
        found.len() == 2
    });
    let mut lines: Vec<(String, String)> = found
        .iter()
        .map(|row| (cell(row, "file"), cell(row, "line")))
        .collect();
    lines.sort();
    let main = format!("🦀 src{}main.rs", std::path::MAIN_SEPARATOR);
    let guide = format!("📝 docs{}guide.md", std::path::MAIN_SEPARATOR);
    assert_eq!(lines, [(guide, "3".to_owned()), (main, "2".to_owned())]);
    let in_main = found
        .iter()
        .find(|row| row.id.contains("main.rs"))
        .expect("found");
    assert_eq!(in_main.id, format!("{}{SEP}2", fixture.id("src/main.rs")));
    let (fields, text) = details(&mut client, "found", &in_main.id);
    assert_eq!(
        fields.get("Words").map(String::as_str),
        Some("8080 (Content)")
    );
    assert!(text.contains("▶  2      serve(8080);"), "{text}");
    let done = run_on(
        &mut client,
        "found",
        "found_open",
        Some(&in_main.id),
        None,
        None,
    )
    .expect("shown");
    assert_eq!(done.open.expect("opens").item, fixture.id("src/main.rs"));
    assert_eq!(names_of(&rows(&mut client, "files", None)), ["🦀 main.rs"]);
    run(&mut client, "up", None, None).expect("up");
    run(
        &mut client,
        "find",
        None,
        Some(&[("words", "*.MD"), ("by", "Name")]),
    )
    .expect("finding");
    until("the name search", || {
        let found = rows(&mut client, "found", None);
        found.len() == 1 && found[0].id == fixture.id("docs/guide.md")
    });
}

#[test]
fn editor_and_terminal_tabs_get_the_path_as_an_argument() {
    let fixture = Fixture::new();
    let mut settings = fixture.settings();
    settings["editor"] = json!(["vi"]);
    settings["shell"] = json!("pwsh");
    let mut client = fixture.start(&settings, StartedFor::Window);
    let done = run(&mut client, "editor", Some(&fixture.id("notes.txt")), None).expect("a tab");
    assert_eq!(
        done.tab.expect("a tab").command,
        ["vi", &fixture.id("notes.txt")]
    );
    let at_line = format!("{}{SEP}2", fixture.id("src/main.rs"));
    let done = run_on(&mut client, "found", "editor", Some(&at_line), None, None).expect("a tab");
    assert_eq!(
        done.tab.expect("a tab").command,
        ["vi", "+2", &fixture.id("src/main.rs")]
    );
    let refused =
        run(&mut client, "editor", Some(&fixture.id("docs")), None).expect_err("a folder");
    assert!(reason(&refused).contains("l opens it"));
    let done = run(&mut client, "terminal", None, None).expect("a tab");
    let command = done.tab.expect("a tab").command;
    assert_eq!(&command[..3], ["pwsh", "-NoExit", "-EncodedCommand"]);
    drop(client);
    settings["editor"] = json!("code");
    let mut client = fixture.start(&settings, StartedFor::Window);
    let done = run_on(&mut client, "found", "editor", Some(&at_line), None, None).expect("a tab");
    assert_eq!(
        done.tab.expect("a tab").command,
        ["code", "-g", &format!("{}:2", fixture.id("src/main.rs"))]
    );
}

#[test]
fn agents_read_what_the_window_shows_and_what_is_given_and_write_nothing() {
    let fixture = Fixture::new();
    let mut window = fixture.window();
    let given = [fixture.id("notes.txt"), fixture.id("src")];
    let done = run_on(
        &mut window,
        "files",
        "give",
        Some(&given[0]),
        Some(&given),
        None,
    )
    .expect("given");
    assert_eq!(done.note.as_deref(), Some("Given to agents (2)"));
    details(&mut window, "files", &fixture.id("blob.bin"));
    let kept = fixture.kept();
    let mut agents = fixture.agents();
    let (failed, text) = tool(&mut agents, "current", json!({}));
    assert!(!failed);
    assert!(
        text.contains(&format!("Folder: {}", fixture.root.path().display())),
        "{text}"
    );
    assert!(
        text.contains(&format!("At the cursor: {}", fixture.id("blob.bin"))),
        "{text}"
    );
    assert!(
        text.contains(&format!(
            "Given to agents (2):\n- {}\n- {}",
            given[0], given[1]
        )),
        "{text}"
    );
    let (failed, text) = tool(&mut agents, "list", json!({}));
    assert!(!failed);
    assert!(text.starts_with("4 entries in "), "{text}");
    assert!(
        text.contains("- docs/ (folder;")
            && text.contains("- notes.txt (")
            && !text.contains(".env"),
        "{text}"
    );
    let (_, text) = tool(&mut agents, "list", json!({"path": "docs", "hidden": true}));
    assert!(
        text.starts_with("1 entry in ") && text.contains("guide.md"),
        "{text}"
    );
    let (_, text) = tool(&mut agents, "search", json!({"text": "8080"}));
    assert!(text.starts_with("2 found under "), "{text}");
    assert!(
        text.contains(&format!(
            "src{}main.rs:2: serve(8080);",
            std::path::MAIN_SEPARATOR
        )),
        "{text}"
    );
    let (failed, text) = tool(&mut agents, "search", json!({"name": "x", "text": "y"}));
    assert!(failed && text.contains("not both"));
    let (failed, text) = tool(&mut agents, "search", json!({"text": "x", "limit": 0}));
    assert!(failed && text.contains("limit"), "{text}");
    let (failed, _) = tool(&mut agents, "list", json!({"path": "no-such-folder"}));
    assert!(failed);
    let refused = agents
        .call::<ListRows>(&ItemsListParams {
            view: "files".into(),
            filter: None,
            query: None,
            cursor: None,
        })
        .expect_err("tools only");
    assert!(reason(&refused).contains("only answers its tools"));
    let refused =
        run(&mut agents, "trash", Some(&fixture.id("notes.txt")), None).expect_err("tools only");
    assert!(reason(&refused).contains("only answers its tools"));
    assert!(fixture.path("notes.txt").is_file());
    drop(agents);
    assert_eq!(fixture.kept(), kept, "a run for agents writes nothing");
    // Given again: taken back.
    let done = run_on(
        &mut window,
        "files",
        "give",
        Some(&given[0]),
        Some(&given),
        None,
    )
    .expect("taken back");
    assert_eq!(done.note.as_deref(), Some("Agents are given nothing now"));
}

#[test]
fn places_list_home_and_drives_and_keep_the_folders_added() {
    let fixture = Fixture::new();
    let mut client = fixture.window();
    let listed = rows(&mut client, "places", None);
    assert!(cell(&listed[0], "name").starts_with("🏠 "), "{listed:?}");
    assert!(
        listed
            .iter()
            .any(|row| cell(row, "name").starts_with("💽 ") && row.cells.contains_key("free"))
    );
    let done = run_on(&mut client, "places", "place_add", None, None, None).expect("added");
    assert!(done.note.expect("a note").starts_with("Place added"));
    assert!(
        rows(&mut client, "places", None)
            .iter()
            .any(|row| row.id == fixture.root.path().display().to_string())
    );
    let refused = run_on(&mut client, "places", "place_add", None, None, None).expect_err("twice");
    assert!(reason(&refused).contains("a place already"));
    let home = listed[0].id.clone();
    let refused = run_on(
        &mut client,
        "places",
        "place_remove",
        Some(&home),
        None,
        None,
    )
    .expect_err("not added");
    assert!(reason(&refused).contains("Only a place you added"));
    drop(client);
    let mut again = fixture.window();
    let root = fixture.root.path().display().to_string();
    assert!(
        rows(&mut again, "places", None)
            .iter()
            .any(|row| row.id == root),
        "kept"
    );
    let done = run_on(
        &mut again,
        "places",
        "place_remove",
        Some(&root),
        None,
        None,
    )
    .expect("removed");
    assert_eq!(done.note.as_deref(), Some("Place removed"));
    let done = run_on(
        &mut again,
        "places",
        "place_open",
        Some(&fixture.id("docs")),
        None,
        None,
    )
    .expect("opened");
    assert_eq!(done.open.expect("opens").item, fixture.id("docs/guide.md"));
}

#[test]
fn recent_and_large_walk_under_the_folder() {
    let fixture = Fixture::new();
    let mut client = fixture.window();
    std::fs::write(fixture.path("docs/big.dat"), vec![b'x'; 50_000]).expect("made");
    let large = rows(&mut client, "files", Some("Large"));
    let sep = std::path::MAIN_SEPARATOR;
    assert_eq!(cell(&large[0], "name"), format!("📄 docs{sep}big.dat"));
    assert_eq!(large.len(), 5, "every file under, hidden ones left out");
    let answer: Value = serde_json::to_value(&large).expect("rows");
    assert!(answer.is_array());
    let recent = rows(&mut client, "files", Some("Recent"));
    assert_eq!(recent.len(), 5);
}

#[test]
fn a_missing_start_folder_is_said_and_damaged_kept_files_are_set_aside() {
    let fixture = Fixture::new();
    std::fs::write(fixture.data.path().join("view.json"), "{not json").expect("made");
    std::fs::write(fixture.data.path().join("places.json"), "[1,").expect("made");
    let mut settings = fixture.settings();
    settings["start"] = json!(fixture.id("no-such-folder"));
    let mut client = fixture.start(&settings, StartedFor::Window);
    let said = statuses(&mut client, Duration::from_secs(5));
    assert!(
        said.iter()
            .any(|(text, tone)| text.contains("The start folder is not there") && tone == "Wrong"),
        "{said:?}"
    );
    assert_ne!(rows(&mut client, "places", None).len(), 0);
}

#[cfg(unix)]
#[test]
fn a_name_with_control_characters_is_shown_as_symbols() {
    let fixture = Fixture::new();
    std::fs::write(fixture.path("bad\x1b[2Jname"), "x").expect("made");
    let mut client = fixture.window();
    let (_, text) = details(&mut client, "files", &fixture.id("docs"));
    assert!(!text.contains('\u{1b}'));
    let bad = fixture.id("bad\x1b[2Jname");
    let title_of = |client: &mut Client, view: &str, id: &str| {
        client
            .call::<GetRow>(&RowGetParams {
                view: view.into(),
                id: id.into(),
            })
            .expect("details")
            .title
    };
    let title = title_of(&mut client, "files", &bad);
    assert!(title.ends_with("bad\u{241b}[2Jname"), "{title:?}");
    drop(client);
    let mut settings = fixture.settings();
    settings["editor"] = json!(["vi"]);
    let mut client = fixture.start(&settings, StartedFor::Window);
    let tab = run(&mut client, "editor", Some(&bad), None)
        .expect("a tab")
        .tab
        .expect("a tab");
    assert_eq!(
        tab.title, "bad\u{241b}[2Jname",
        "a tab's title is a terminal's title"
    );
    assert_eq!(tab.command, ["vi", &bad], "the path itself as the argument");
    run(
        &mut client,
        "find",
        None,
        Some(&[("words", "bad*"), ("by", "Name")]),
    )
    .expect("finding");
    until("found", || !rows(&mut client, "found", None).is_empty());
    // A name found has the file's details (its icon first).
    let title = title_of(&mut client, "found", &bad);
    assert!(title.ends_with(" bad\u{241b}[2Jname"), "{title:?}");
    // A folder whose name holds a line break: the edit still starts with one line naming it.
    std::fs::create_dir(fixture.path("two\nlines")).expect("made");
    run(&mut client, "enter", Some(&fixture.id("two\nlines")), None).expect("entered");
    let text = edit_text(&mut client) + "made.txt\n";
    assert!(
        text.lines()
            .next()
            .expect("a header")
            .ends_with("two\u{240a}lines"),
        "{text:?}"
    );
    run(&mut client, "edit", None, Some(&[("text", &text)])).expect("kept");
    run(&mut client, "sync", None, None).expect("done");
    assert_eq!(fixture.names("two\nlines"), ["made.txt"]);
    let mut agents = fixture.agents();
    let (_, text) = tool(&mut agents, "list", json!({}));
    assert!(!text.contains('\u{1b}'), "{text:?}");
}

#[test]
fn each_filter_counts_the_rows_it_shows_under_the_query() {
    let fixture = Fixture::new();
    let mut client = fixture.window();
    for (filter, query) in [
        ("Here", None),
        ("Here", Some("not")),
        ("Large", None),
        ("Large", Some("MAIN")),
        ("Recent", Some("zzz")),
    ] {
        let answer = raw(&mut client, filter, query);
        let shown = answer["rows"].as_array().expect("rows").len();
        assert_eq!(
            answer["counts"][filter],
            json!(shown),
            "{filter} {query:?}: {answer}"
        );
    }
    let answer = raw(&mut client, "Here", Some("o"));
    assert_eq!(
        answer["counts"]["Recent"],
        json!(3),
        "the walk kept (the last), counted under the query: {answer}"
    );
    assert!(
        answer["counts"].get("Large").is_none(),
        "one walk kept: {answer}"
    );
}

#[test]
fn agents_see_each_entry_s_git_state() {
    let Ok(git) = which_git() else {
        return;
    };
    let fixture = Fixture::new();
    let ran = std::process::Command::new(git)
        .args([
            "-C",
            &fixture.root.path().display().to_string(),
            "init",
            "-q",
        ])
        .status()
        .expect("git ran");
    assert!(ran.success());
    let mut window = fixture.window();
    let listed = rows(&mut window, "files", None);
    assert_eq!(cell(&listed[0], "git"), "?", "{listed:?}");
    drop(window);
    let mut agents = fixture.agents();
    let (_, text) = tool(&mut agents, "list", json!({}));
    assert!(
        text.contains("- notes.txt (") && text.contains("; git untracked)"),
        "{text}"
    );
}

fn which_git() -> Result<PathBuf, ()> {
    let path = std::env::var_os("PATH").ok_or(())?;
    std::env::split_paths(&path)
        .flat_map(|folder| [folder.join("git"), folder.join("git.exe")])
        .find(|candidate| candidate.is_file())
        .ok_or(())
}

#[test]
fn a_folder_with_a_name_no_line_can_hold_is_not_edited_as_text() {
    let fixture = Fixture::new();
    std::fs::write(fixture.path(" lead.txt"), "x").expect("made");
    let mut client = fixture.window();
    let text = edit_text(&mut client);
    assert!(
        text.contains("Not editable as text") && text.contains("\" lead.txt\""),
        "{text}"
    );
    let refused =
        run(&mut client, "edit", None, Some(&[("text", &text)])).expect_err("not editable");
    assert!(
        reason(&refused).starts_with("Not editable as text"),
        "{}",
        reason(&refused)
    );
    assert!(fixture.path(" lead.txt").is_file());
}

#[test]
fn program_settings_set_wrong_are_said() {
    let fixture = Fixture::new();
    let mut settings = fixture.settings();
    settings["editor"] = json!(5);
    settings["shell"] = json!([]);
    settings["git"] = json!("");
    let mut client = fixture.start(&settings, StartedFor::Window);
    let said = statuses(&mut client, Duration::from_secs(5));
    assert!(
        said.iter()
            .any(|(text, tone)| text.contains("git: git is empty") && tone == "Wrong"),
        "{said:?}"
    );
    let refused =
        run(&mut client, "editor", Some(&fixture.id("notes.txt")), None).expect_err("set wrong");
    assert!(
        reason(&refused).starts_with("editor: "),
        "{}",
        reason(&refused)
    );
    let refused = run(&mut client, "terminal", None, None).expect_err("set wrong");
    assert!(
        reason(&refused).starts_with("shell: shell is an empty list"),
        "{}",
        reason(&refused)
    );
}

#[test]
fn an_empty_folder_lists_nothing_and_its_edit_makes_entries() {
    let fixture = Fixture::new();
    std::fs::create_dir(fixture.path("empty")).expect("made");
    let mut client = fixture.window();
    let done = run(&mut client, "enter", Some(&fixture.id("empty")), None).expect("entered");
    assert_eq!(done.open.expect("opens").item, "", "no row to choose");
    assert_eq!(rows(&mut client, "files", None).len(), 0);
    let text = edit_text(&mut client);
    assert_eq!(text.lines().count(), 1, "the header only: {text}");
    let edited = text.replace('\n', "\r\n") + "first.txt\r\n";
    run(&mut client, "edit", None, Some(&[("text", &edited)]))
        .expect("kept (line breaks as Windows writes them)");
    run(&mut client, "sync", None, None).expect("done");
    assert_eq!(fixture.names("empty"), ["first.txt"]);
    let refused = run(
        &mut client,
        "find",
        None,
        Some(&[("words", "   "), ("by", "Name")]),
    )
    .expect_err("nothing to find");
    assert_eq!(reason(&refused), "Write what to find");
}

#[test]
fn a_huge_folder_shows_5000_rows_and_is_not_edited_as_text() {
    let fixture = Fixture::new();
    let big = fixture.path("big");
    std::fs::create_dir(&big).expect("made");
    for n in 0..5003 {
        std::fs::write(big.join(format!("f{n:05}")), "").expect("made");
    }
    let mut client = fixture.window();
    run(&mut client, "enter", Some(&fixture.id("big")), None).expect("entered");
    let answer = raw(&mut client, "Here", None);
    assert_eq!(answer["rows"].as_array().expect("rows").len(), 5000);
    assert_eq!(answer["counts"]["Here"], json!(5003), "every entry counted");
    let said = statuses(&mut client, Duration::from_secs(2));
    assert!(
        said.iter().any(|(text, _)| text.contains("5003 entries")),
        "{said:?}"
    );
    let text = edit_text(&mut client);
    assert!(
        text.contains("Too many entries to edit as text (5003)"),
        "{text}"
    );
    let refused = run(&mut client, "edit", None, Some(&[("text", &text)])).expect_err("too many");
    assert!(reason(&refused).starts_with("Too many entries"));
}

#[test]
fn a_folder_removed_while_shown_says_so_and_up_still_works() {
    let fixture = Fixture::new();
    let mut client = fixture.window();
    run(&mut client, "enter", Some(&fixture.id("docs")), None).expect("entered");
    std::fs::remove_dir_all(fixture.path("docs")).expect("removed");
    let refused = client
        .call::<ListRows>(&ItemsListParams {
            view: "files".into(),
            filter: None,
            query: None,
            cursor: None,
        })
        .expect_err("gone");
    assert!(reason(&refused).contains("docs"), "{}", reason(&refused));
    let done = run(&mut client, "up", None, None).expect("up");
    assert_eq!(done.open.expect("opens").item, fixture.id("docs"));
    assert_eq!(rows(&mut client, "files", None).len(), 3);
    drop(client);
    let mut again = fixture.window();
    assert_eq!(
        rows(&mut again, "files", None).len(),
        3,
        "starts where it was"
    );
}

#[test]
fn names_in_any_script_rename_and_a_hidden_name_counts_as_taken() {
    let fixture = Fixture::new();
    std::fs::write(fixture.path("报告.txt"), "x").expect("made");
    let mut client = fixture.window();
    let text = edit_text(&mut client);
    let edited = text.replace(" 报告.txt", " 报告-2026 🎉.txt");
    run(&mut client, "edit", None, Some(&[("text", &edited)])).expect("kept");
    run(&mut client, "sync", None, None).expect("done");
    assert!(fixture.path("报告-2026 🎉.txt").is_file());
    let taken = edit_text(&mut client) + ".env\n";
    let refused = run(&mut client, "edit", None, Some(&[("text", &taken)]))
        .expect_err("a hidden entry has it");
    assert_eq!(reason(&refused), "Two entries would have the name \".env\"");
    let renamed = edit_text(&mut client).replace(" notes.txt", " .ENV");
    if cfg!(any(windows, target_os = "macos")) {
        let refused = run(&mut client, "edit", None, Some(&[("text", &renamed)]))
            .expect_err("taken, case left out");
        assert!(
            reason(&refused).starts_with("Two entries would have the name"),
            "{}",
            reason(&refused)
        );
    }
    assert_eq!(
        std::fs::read_to_string(fixture.path(".env")).expect("read"),
        "TOKEN=made-up\n"
    );
}

#[test]
fn up_at_the_top_is_refused() {
    let fixture = Fixture::new();
    let top = fixture
        .root
        .path()
        .ancestors()
        .last()
        .expect("a top")
        .display()
        .to_string();
    let mut settings = fixture.settings();
    settings["start"] = json!(top);
    let mut client = fixture.start(&settings, StartedFor::Window);
    let refused = run(&mut client, "up", None, None).expect_err("the top");
    assert_eq!(reason(&refused), "At the top already");
}

#[test]
fn the_settings_hidden_and_locale_change_what_is_shown() {
    let fixture = Fixture::new();
    let mut settings = fixture.settings();
    settings["hidden"] = json!(true);
    settings["locale"] = json!("zh-CN");
    let mut client = fixture.start(&settings, StartedFor::Window);
    let listed = rows(&mut client, "files", None);
    assert!(
        listed.iter().any(|row| row.id == fixture.id(".env")),
        "hidden shown from the start"
    );
    let manifest = manifest(&mut client);
    assert_eq!(
        manifest["views"][0]["filters"],
        json!(["此处", "最近", "最大"])
    );
    let done = run(&mut client, "hidden", None, None).expect("hidden");
    assert_eq!(done.note.as_deref(), Some("已隐藏隐藏项"));
    let refused = run(&mut client, "edit", None, Some(&[("text", "# 0 x\n")])).expect_err("stale");
    assert_eq!(reason(&refused), "文件夹已变化：请重新按 i");
}

#[test]
fn the_same_folder_gives_the_same_answers() {
    let fixture = Fixture::new();
    let mut client = fixture.window();
    // The first answers walk and keep; a count beside another filter shows once its walk is kept.
    raw(&mut client, "Here", None);
    raw(&mut client, "Large", None);
    let first = (
        raw(&mut client, "Here", None),
        raw(&mut client, "Large", None),
    );
    let second = (
        raw(&mut client, "Here", None),
        raw(&mut client, "Large", None),
    );
    assert_eq!(first, second);
    let mut agents = fixture.agents();
    let one = tool(&mut agents, "search", json!({"text": "8080"}));
    let two = tool(&mut agents, "search", json!({"text": "8080"}));
    assert_eq!(one, two);
}

#[test]
fn a_line_found_far_down_a_file_has_its_lines_around_it() {
    let fixture = Fixture::new();
    let long: String = (1..=2500)
        .map(|n| {
            if n == 2400 {
                "\tneedle here\n".to_owned()
            } else {
                format!("line {n}\n")
            }
        })
        .collect();
    std::fs::write(fixture.path("long.txt"), &long).expect("made");
    let mut client = fixture.window();
    run(
        &mut client,
        "find",
        None,
        Some(&[("words", "needle"), ("by", "Content")]),
    )
    .expect("finding");
    let mut found = Vec::new();
    until("found", || {
        found = rows(&mut client, "found", None);
        !found.is_empty()
    });
    let (_, text) = details(&mut client, "found", &found[0].id);
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines.len(), 11, "{text}");
    assert_eq!(lines[0], " 2395  line 2395");
    assert_eq!(
        lines[5], "▶2400      needle here",
        "the tab as spaces, the indent kept"
    );
    assert_eq!(lines[10], " 2405  line 2405");
}

#[test]
fn kept_files_of_the_wrong_shape_or_naming_folders_gone_are_survived() {
    let fixture = Fixture::new();
    let gone = fixture.id("gone-folder");
    let data = fixture.data.path();
    std::fs::write(
        data.join("view.json"),
        json!({"folder": gone, "hidden": true}).to_string(),
    )
    .expect("made");
    std::fs::write(
        data.join("recent.json"),
        json!({"folders": [gone, fixture.id("docs")]}).to_string(),
    )
    .expect("made");
    std::fs::write(
        data.join("places.json"),
        json!({"places": "not a list"}).to_string(),
    )
    .expect("made");
    std::fs::write(data.join("current.json"), "\u{0}\u{1}garbage").expect("made");
    let mut client = fixture.window();
    // The folder kept is gone: the start folder instead (hidden as kept).
    let listed = rows(&mut client, "files", None);
    assert!(
        listed.iter().any(|row| row.id == fixture.id(".env")),
        "{listed:?}"
    );
    assert_eq!(listed.len(), 5, "docs, src, notes.txt, blob.bin, .env");
    // A recent folder gone is offered; chosen, it is refused by name and nothing moves.
    let refused = run(
        &mut client,
        "copy",
        Some(&fixture.id("notes.txt")),
        Some(&[("to", &gone), ("path", ""), ("taken", "Skip")]),
    )
    .expect_err("gone");
    assert!(
        reason(&refused).contains("gone-folder"),
        "{}",
        reason(&refused)
    );
    assert!(fixture.path("notes.txt").is_file());
    // Places: the usual ones and drives, theirs set aside.
    assert_ne!(
        rows(&mut client, "places", None).len(),
        0,
        "the usual places and drives"
    );
    // Agents: the window's run wrote current.json again, readable.
    let mut agents = fixture.agents();
    let (_, text) = tool(&mut agents, "current", json!({}));
    assert!(
        text.contains(&fixture.root.path().display().to_string()),
        "{text}"
    );
}

#[test]
fn settings_of_the_wrong_type_are_said_or_left_to_their_defaults() {
    let fixture = Fixture::new();
    let mut settings = fixture.settings();
    settings["hidden"] = json!("yes");
    settings["editor"] = json!([]);
    settings["shell"] = json!(7);
    let mut client = fixture.start(&settings, StartedFor::Window);
    assert_eq!(
        rows(&mut client, "files", None).len(),
        4,
        "hidden left to its default"
    );
    let refused =
        run(&mut client, "editor", Some(&fixture.id("notes.txt")), None).expect_err("set wrong");
    assert!(reason(&refused).contains("editor"), "{}", reason(&refused));
    let refused = run(&mut client, "terminal", None, None).expect_err("set wrong");
    assert!(reason(&refused).contains("shell"), "{}", reason(&refused));
    drop(client);
    let mut settings = fixture.settings();
    settings["start"] = json!(5);
    let mut client = fixture.start(&settings, StartedFor::Window);
    assert!(
        !rows(&mut client, "files", None).is_empty(),
        "a start that is no path: home"
    );
}

#[test]
fn the_git_column_and_the_numbers_follow_what_changes() {
    let fixture = Fixture::new();
    let mut client = fixture.window();
    let given = |client: &mut Client| {
        client
            .call::<GetStats>(&StatsGetParams {
                view: "files".into(),
                filter: None,
                item: None,
            })
            .expect("numbers")
            .stats
            .into_iter()
            .find(|stat| stat.label == "Given to agents")
            .expect("there")
            .value
    };
    assert_eq!(given(&mut client), json!(0));
    run(&mut client, "give", Some(&fixture.id("notes.txt")), None).expect("given");
    assert_eq!(given(&mut client), json!(1));
    run(&mut client, "give", Some(&fixture.id("notes.txt")), None).expect("taken back");
    assert_eq!(given(&mut client), json!(0));
    let Ok(git) = which_git() else {
        return;
    };
    let root = fixture.root.path().display().to_string();
    let git_run = |args: &[&str]| {
        let ran = std::process::Command::new(&git)
            .args([
                "-C",
                &root,
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@example.invalid",
            ])
            .args(args)
            .status()
            .expect("git ran");
        assert!(ran.success(), "{args:?}");
    };
    git_run(&["init", "-q"]);
    git_run(&["add", "-A"]);
    git_run(&["commit", "-q", "-m", "first"]);
    let state_of = |client: &mut Client, name: &str| {
        let listed = rows(client, "files", None);
        cell(
            listed
                .iter()
                .find(|row| row.id == fixture.id(name))
                .expect("listed"),
            "git",
        )
        .clone()
    };
    assert_eq!(
        state_of(&mut client, "docs"),
        "",
        "committed: nothing to say"
    );
    std::fs::write(
        fixture.path("docs/guide.md"),
        "# Guide\n\nThe port is 9090.\n",
    )
    .expect("changed");
    // A sync forgets what git said: the next list reads it again.
    let text = edit_text(&mut client) + "new.txt\n";
    run(&mut client, "edit", None, Some(&[("text", &text)])).expect("kept");
    run(&mut client, "sync", None, None).expect("done");
    assert_eq!(
        state_of(&mut client, "docs"),
        "M",
        "a file changed under it"
    );
    assert_eq!(state_of(&mut client, "new.txt"), "?");
}

#[test]
fn a_sync_after_its_folder_is_removed_does_nothing_anywhere() {
    let fixture = Fixture::new();
    let mut client = fixture.window();
    run(&mut client, "enter", Some(&fixture.id("docs")), None).expect("entered");
    let text = edit_text(&mut client) + "made.txt\n../escaped.txt\n";
    let refused = run(&mut client, "edit", None, Some(&[("text", &text)])).expect_err("leaves");
    assert_eq!(reason(&refused), "Line 4: a name that leaves the folder");
    let text = edit_text(&mut client) + "made.txt\n";
    run(&mut client, "edit", None, Some(&[("text", &text)])).expect("kept");
    std::fs::remove_dir_all(fixture.path("docs")).expect("removed");
    let refused = run(&mut client, "sync", None, None).expect_err("the folder is gone");
    assert_eq!(reason(&refused), "The folder changed: press i again");
    assert!(!fixture.path("docs").exists(), "not made again");
    assert!(!fixture.path("made.txt").exists(), "nothing made elsewhere");
}

/// macOS names a file the same in either Unicode form (APFS): an edit must too.
#[cfg(target_os = "macos")]
#[test]
fn a_name_in_the_other_unicode_form_is_the_same_name_on_macos() {
    let fixture = Fixture::new();
    std::fs::write(fixture.path("cafe\u{301}.txt"), "x").expect("made");
    let mut client = fixture.window();
    let unchanged = edit_text(&mut client);
    let done = run(&mut client, "edit", None, Some(&[("text", &unchanged)])).expect("kept");
    assert_eq!(done.note.as_deref(), Some("Nothing changed"));
    let text = edit_text(&mut client) + "caf\u{e9}.txt\n";
    let refused =
        run(&mut client, "edit", None, Some(&[("text", &text)])).expect_err("the same name");
    assert!(
        reason(&refused).starts_with("Two entries would have the name"),
        "{}",
        reason(&refused)
    );
}

#[test]
fn an_agent_reading_while_the_window_moves_never_sees_half_a_file() {
    let fixture = Fixture::new();
    let mut window = fixture.window();
    let docs = fixture.id("docs");
    let root = fixture.root.path().display().to_string();
    let reader = {
        let mut agents = fixture.agents();
        std::thread::spawn(move || {
            let mut seen = Vec::new();
            for _ in 0..60 {
                let (failed, text) = tool(&mut agents, "current", json!({}));
                seen.push((failed, text.lines().next().unwrap_or_default().to_owned()));
            }
            seen
        })
    };
    for _ in 0..30 {
        run(&mut window, "enter", Some(&docs), None).expect("entered");
        run(&mut window, "up", None, None).expect("up");
    }
    let seen = reader.join().expect("the reader");
    for (failed, first) in &seen {
        assert!(!failed, "{first}");
        assert!(
            *first == format!("Folder: {docs}") || *first == format!("Folder: {root}"),
            "{first}"
        );
    }
    let names: Vec<String> = fixture.kept().into_keys().collect();
    assert_eq!(
        names,
        ["current.json", "view.json"],
        "nothing set aside, nothing left beside"
    );
}

/// A name that is not Unicode: a line could hold only a stand-in for it.
#[cfg(windows)]
#[test]
fn a_folder_with_a_name_that_is_not_unicode_is_not_edited_as_text() {
    use std::os::windows::ffi::OsStringExt as _;
    let fixture = Fixture::new();
    let odd = std::ffi::OsString::from_wide(&[0xd800, u16::from(b'x')]);
    std::fs::write(fixture.root.path().join(&odd), "x").expect("made");
    let mut client = fixture.window();
    let text = edit_text(&mut client);
    assert!(text.contains("Not editable as text"), "{text}");
    let refused = run(&mut client, "edit", None, Some(&[("text", &text)])).expect_err("odd");
    assert!(
        reason(&refused).starts_with("Not editable as text"),
        "{}",
        reason(&refused)
    );
    assert_eq!(rows(&mut client, "files", None).len(), 5, "still listed");
}

/// The same on Linux, where a name is bytes.
#[cfg(target_os = "linux")]
#[test]
fn a_folder_with_a_name_of_bytes_that_are_not_utf8_is_not_edited_as_text() {
    use std::os::unix::ffi::OsStrExt as _;
    let fixture = Fixture::new();
    let odd = std::ffi::OsStr::from_bytes(b"x\xff");
    std::fs::write(fixture.root.path().join(odd), "x").expect("made");
    let mut client = fixture.window();
    let text = edit_text(&mut client);
    assert!(text.contains("Not editable as text"), "{text}");
}

#[test]
fn a_new_path_under_a_file_is_refused_before_anything_is_done() {
    let fixture = Fixture::new();
    let mut client = fixture.window();
    let text =
        edit_text(&mut client).replace(" blob.bin\n", " blob2.bin\n") + "notes.txt/inside.md\n";
    let refused =
        run(&mut client, "edit", None, Some(&[("text", &text)])).expect_err("under a file");
    assert!(
        reason(&refused).ends_with(": under a name that is a file: \"notes.txt\""),
        "{}",
        reason(&refused)
    );
    assert!(fixture.path("blob.bin").is_file(), "nothing done");
}

#[test]
fn an_edit_or_a_sync_of_a_folder_changed_since_is_refused() {
    let fixture = Fixture::new();
    let mut client = fixture.window();
    // A form made, then the folder changed outside: the form is refused.
    let form = edit_text(&mut client).replace(" notes.txt\n", " made-outside.txt\n");
    std::fs::write(fixture.path("made-outside.txt"), "theirs").expect("made");
    let refused = run(&mut client, "edit", None, Some(&[("text", &form)])).expect_err("changed");
    assert_eq!(reason(&refused), "The folder changed: press i again");
    // Changes kept, then the folder changed outside (a hidden name too): the sync is refused,
    // nothing is done, and the changes are let go.
    let kept = edit_text(&mut client).replace(" notes.txt\n", " renamed.txt\n");
    run(&mut client, "edit", None, Some(&[("text", &kept)])).expect("kept");
    std::fs::write(fixture.path(".hidden-new"), "x").expect("made");
    let refused = run(&mut client, "sync", None, None).expect_err("changed");
    assert_eq!(reason(&refused), "The folder changed: press i again");
    assert!(fixture.path("notes.txt").is_file() && !fixture.path("renamed.txt").exists());
    let again = run(&mut client, "sync", None, None).expect_err("let go");
    assert_eq!(reason(&again), "No changes waiting: i edits the folder");
    assert_eq!(
        std::fs::read_to_string(fixture.path("made-outside.txt")).expect("read"),
        "theirs"
    );
}

/// A folder that cannot be read: the edit is refused with the form's own reason, every time
/// (not "the folder changed").
#[cfg(unix)]
#[test]
fn an_unreadable_folder_is_refused_for_its_own_reason() {
    use std::os::unix::fs::PermissionsExt as _;
    let fixture = Fixture::new();
    let mut client = fixture.window();
    let docs = fixture.path("docs");
    std::fs::set_permissions(&docs, std::fs::Permissions::from_mode(0o300)).expect("closed");
    if std::fs::read_dir(&docs).is_ok() {
        // Run as root: nothing is refused it.
        std::fs::set_permissions(&docs, std::fs::Permissions::from_mode(0o755)).expect("opened");
        return;
    }
    run(&mut client, "enter", Some(&fixture.id("docs")), None).expect("entered");
    let mut reasons = Vec::new();
    for _ in 0..2 {
        let text = edit_text(&mut client) + "made.txt\n";
        let refused = run(&mut client, "edit", None, Some(&[("text", &text)]));
        reasons.push(
            refused
                .map(|_| String::new())
                .map_err(|error| reason(&error)),
        );
    }
    std::fs::set_permissions(&docs, std::fs::Permissions::from_mode(0o755)).expect("opened");
    for refused in &reasons {
        let why = refused.as_ref().expect_err("refused");
        assert!(!why.contains("The folder changed"), "{why}");
        assert!(why.to_lowercase().contains("permission denied"), "{why}");
    }
    assert!(!docs.join("made.txt").exists());
}

#[test]
fn a_hidden_name_added_makes_the_form_again_and_one_listed_shows_in_it() {
    let fixture = Fixture::new();
    let mut client = fixture.window();
    let first = edit_text(&mut client);
    rows(&mut client, "files", None);
    assert_eq!(
        edit_text(&mut client),
        first,
        "nothing changed: the same form"
    );
    std::fs::write(fixture.path(".hidden-new"), "x").expect("made");
    rows(&mut client, "files", None);
    let second = edit_text(&mut client);
    assert_ne!(second.lines().next(), first.lines().next(), "a new form");
    assert!(!second.contains(".hidden-new"), "hidden: not listed");
    let kept = second.replace(" notes.txt\n", " renamed.txt\n");
    run(&mut client, "edit", None, Some(&[("text", &kept)])).expect("the new form is taken");
    run(&mut client, "sync", None, None).expect("done");
    assert!(fixture.path("renamed.txt").is_file());
}

#[test]
fn icons_are_emoji_unless_the_settings_ask_for_a_nerd_font_s() {
    let fixture = Fixture::new();
    let mut nerd = json!({"icons": "nerd"});
    nerd["start"] = fixture.settings()["start"].clone();
    let mut client = fixture.start(&nerd, StartedFor::Window);
    assert_eq!(
        names_of(&rows(&mut client, "files", None)),
        [
            "\u{f07b} docs/",
            "\u{f07b} src/",
            "\u{eae8} blob.bin",
            "\u{f15c} notes.txt"
        ]
    );
    let places = names_of(&rows(&mut client, "places", None));
    assert!(places[0].starts_with("\u{f015} "), "{places:?}");
    let row = client
        .call::<GetRow>(&RowGetParams {
            view: "files".into(),
            id: fixture.id("src/main.rs"),
        })
        .expect("details");
    assert_eq!(row.title, "\u{e7a8} main.rs");
    run(
        &mut client,
        "find",
        None,
        Some(&[("words", "8080"), ("by", "Content")]),
    )
    .expect("finding");
    let mut found = Vec::new();
    until("the search", || {
        found = rows(&mut client, "found", None);
        found.len() == 2
    });
    let mut files: Vec<String> = found.iter().map(|row| cell(row, "file")).collect();
    files.sort();
    let sep = std::path::MAIN_SEPARATOR;
    assert_eq!(
        files,
        [
            format!("\u{e73e} docs{sep}guide.md"),
            format!("\u{e7a8} src{sep}main.rs")
        ]
    );
    drop(client);
    // Set wrong: said, and read as "auto": emoji, since this host tells nothing of its font.
    let mut wrong = json!({"icons": "fancy"});
    wrong["start"] = fixture.settings()["start"].clone();
    let mut client = fixture.start(&wrong, StartedFor::Window);
    assert_eq!(
        names_of(&rows(&mut client, "files", None)),
        ["📁 docs/", "📁 src/", "📄 blob.bin", "📄 notes.txt"]
    );
    let said = statuses(&mut client, Duration::from_secs(2));
    assert!(
        said.iter()
            .any(|(text, _)| text.contains("icons: \"fancy\" (auto, emoji or nerd)")),
        "{said:?}"
    );
    drop(client);
    // Not a word, or not in its case: "auto" (emoji here); spaces around "nerd" do not count.
    for (value, first) in [
        (json!(true), "📁 docs/"),
        (json!(5), "📁 docs/"),
        (json!("NERD"), "📁 docs/"),
        (json!(" nerd "), "\u{f07b} docs/"),
    ] {
        let mut settings = json!({"icons": value});
        settings["start"] = fixture.settings()["start"].clone();
        let mut client = fixture.start(&settings, StartedFor::Window);
        assert_eq!(
            names_of(&rows(&mut client, "files", None))[0],
            first,
            "{value}"
        );
    }
}

#[test]
fn x_on_unifyterm_0_35_has_unifyterm_open_the_entry() {
    let fixture = Fixture::new();
    let host = Host::new("files", None);
    let mut params = fixture.params(&fixture.settings(), StartedFor::Window);
    params.host.version = "0.35.0".into();
    let (mut client, _) = Client::start(&[plugin()], &params, host.clone()).expect("started");
    rows(&mut client, "files", None);
    host.acted();
    let done = run(&mut client, "open", Some(&fixture.id("notes.txt")), None).expect("opened");
    assert_eq!(done.note.as_deref(), Some("Opened: notes.txt"));
    assert_eq!(host.opens(), [Open::Path(fixture.path("notes.txt"))]);
    // Gone since it was listed: the plugin refuses it, and UnifyTerm is not asked.
    std::fs::remove_file(fixture.path("blob.bin")).expect("removed");
    host.acted();
    let refused = run(&mut client, "open", Some(&fixture.id("blob.bin")), None).expect_err("gone");
    assert!(
        reason(&refused).contains("not there"),
        "{}",
        reason(&refused)
    );
    assert_eq!(host.opens(), []);
}

#[test]
fn h_goes_up_a_folder_on_unifyterm_0_36_and_is_not_offered_before() {
    let fixture = Fixture::new();
    let keys_of = |manifest: &Value, view: &str| -> Vec<(String, String)> {
        manifest["actions"]
            .as_array()
            .expect("actions")
            .iter()
            .filter(|action| {
                action["views"]
                    .as_array()
                    .is_some_and(|views| views.contains(&json!(view)))
            })
            .map(|action| {
                (
                    action["key"].as_str().unwrap_or_default().to_owned(),
                    action["id"].as_str().unwrap_or_default().to_owned(),
                )
            })
            .collect()
    };
    for older in ["0.30.0", "0.35.1"] {
        let mut params = fixture.params(&fixture.settings(), StartedFor::Window);
        params.host.version = older.into();
        let (mut client, _) =
            Client::start(&[plugin()], &params, Host::new("files", None)).expect("started");
        let manifest = manifest(&mut client);
        assert!(
            !keys_of(&manifest, "files")
                .iter()
                .any(|(key, _)| key == "h"),
            "{older}: h is UnifyTerm's"
        );
    }
    let mut params = fixture.params(&fixture.settings(), StartedFor::Window);
    params.host.version = "0.36.0".into();
    let (mut client, _) =
        Client::start(&[plugin()], &params, Host::new("files", None)).expect("started");
    let manifest = manifest(&mut client);
    // UnifyTerm 0.36's own check: h is the plugin's on the list. Only on the row of views is it
    // UnifyTerm's (the view before), as it should be; `on: view` keeps h going up from an empty
    // folder, which has no row for `on: item`.
    let clashes: Vec<String> = ut_testkit::taken_in(&client.manifest)
        .iter()
        .map(ToString::to_string)
        .collect();
    assert_eq!(
        clashes,
        ["action up_h: h is taken in view files (table), in the list of views: view before"]
    );
    let files = keys_of(&manifest, "files");
    assert!(
        files.contains(&("h".to_owned(), "up_h".to_owned())),
        "{files:?}"
    );
    assert!(
        files.contains(&("-".to_owned(), "up".to_owned())),
        "- stays: {files:?}"
    );
    for view in ["places", "found"] {
        assert!(
            !keys_of(&manifest, view).iter().any(|(key, _)| key == "h"),
            "not in {view}"
        );
    }
    assert_eq!(
        action(&manifest, "up_h")["on"],
        "view",
        "an empty folder has no row, and h still goes up"
    );
    run(&mut client, "enter", Some(&fixture.id("docs")), None).expect("entered");
    let done = run(&mut client, "up_h", None, None).expect("up");
    assert_eq!(done.open.expect("opens").item, fixture.id("docs"));
    assert_eq!(rows(&mut client, "files", None).len(), 4);
    // From an empty folder, which has no row: h still goes up.
    std::fs::create_dir(fixture.path("empty")).expect("made");
    run(&mut client, "enter", Some(&fixture.id("empty")), None).expect("entered");
    assert_eq!(rows(&mut client, "files", None).len(), 0, "no row");
    let done = run(&mut client, "up_h", None, None).expect("up from an empty folder");
    assert_eq!(done.open.expect("opens").item, fixture.id("empty"));
    // At the top of the disk: said, as `-` says it.
    let top = fixture.root.path().ancestors().last().expect("a top");
    let top = top.display().to_string();
    run(&mut client, "enter", Some(&top), None).expect("the top");
    let refused = run(&mut client, "up_h", None, None).expect_err("nothing above");
    assert!(
        reason(&refused).contains("At the top already"),
        "{}",
        reason(&refused)
    );
}

#[test]
fn icons_follow_unifyterm_s_font_unless_the_settings_say_which() {
    let fixture = Fixture::new();
    let first = |icons: Option<&str>, nerd_font: Option<bool>| -> String {
        let mut settings = fixture.settings();
        if let Some(icons) = icons {
            settings["icons"] = json!(icons);
        }
        let mut params = fixture.params(&settings, StartedFor::Window);
        params.host.version = "0.36.0".into();
        params.host.nerd_font = nerd_font;
        let (mut client, _) =
            Client::start(&[plugin()], &params, Host::new("files", None)).expect("started");
        names_of(&rows(&mut client, "files", None))[0].clone()
    };
    let (nerd, emoji) = ("\u{f07b} docs/", "📁 docs/");
    for (icons, nerd_font, shown) in [
        // Not set, or "auto": as the window's font draws.
        (None, Some(true), nerd),
        (None, Some(false), emoji),
        (None, None, emoji),
        (Some("auto"), Some(true), nerd),
        (Some(" auto "), Some(true), nerd),
        (Some("auto"), None, emoji),
        // Set: whatever the font.
        (Some("emoji"), Some(true), emoji),
        (Some("nerd"), Some(false), nerd),
        (Some("nerd"), None, nerd),
        // Set wrong: as "auto".
        (Some("fancy"), Some(true), nerd),
        (Some("fancy"), Some(false), emoji),
    ] {
        assert_eq!(
            first(icons, nerd_font),
            shown,
            "icons {icons:?}, nerdFont {nerd_font:?}"
        );
    }
}

#[test]
fn unifyterm_0_38_draws_icons_in_their_colors_and_shows_pictures_markdown_and_json() {
    use unifyterm_plugin::types::{Color, TextCell};
    let fixture = Fixture::new();
    std::fs::write(fixture.path("data.json"), "{\"b\": 1,\n\t\"a\": [2]}\n").expect("made");
    std::fs::write(fixture.path("pic.PNG"), b"\x89PNG\r\n\x1a\n\x00made-up").expect("made");
    std::fs::write(fixture.path("paper.pdf"), b"%PDF-1.7 made-up").expect("made");
    let big = format!("[{}0]", "1,".repeat(140_000));
    std::fs::write(fixture.path("big.json"), &big).expect("made");
    let start = |version: &str| {
        let mut params = fixture.params(&fixture.settings(), StartedFor::Window);
        params.host.version = version.into();
        params.host.nerd_font = Some(true);
        Client::start(&[plugin()], &params, Host::new("files", None))
            .expect("started")
            .0
    };
    let details = |client: &mut Client, rel: &str| {
        client
            .call::<GetRow>(&RowGetParams {
                view: "files".into(),
                id: fixture.id(rel),
            })
            .expect("details")
    };
    let mut client = start("0.38.0");
    let listed = rows(&mut client, "files", None);
    let cells: Vec<TextCell> = listed
        .iter()
        .map(|row| serde_json::from_value(row.cells["name"].clone()).expect("a text cell"))
        .collect();
    let named = |text: &str| {
        cells
            .iter()
            .find(|cell| cell.text == text)
            .unwrap_or_else(|| panic!("{text} in {cells:?}"))
    };
    // The name alone is the text: sorting and the search read no icon.
    let docs = named("docs/");
    assert_eq!(
        (docs.icon.as_deref(), docs.icon_color),
        (Some("\u{f07b}"), Some(Color::Blue))
    );
    let pdf = named("paper.pdf");
    assert_eq!(
        (pdf.icon.as_deref(), pdf.icon_color),
        (Some("\u{f1c1}"), Some(Color::Red))
    );
    let notes = named("notes.txt");
    assert_eq!(
        (notes.icon.as_deref(), notes.icon_color),
        (Some("\u{f15c}"), None),
        "plain text: the words' color"
    );
    let place: TextCell =
        serde_json::from_value(rows(&mut client, "places", None)[0].cells["name"].clone())
            .expect("a text cell");
    assert_eq!(place.icon.as_deref(), Some("\u{f015}"));

    // Markdown and JSON: their whole text, to be drawn; no line numbers.
    let guide = details(&mut client, "docs/guide.md");
    assert_eq!(guide.format.as_deref(), Some("markdown"));
    assert_eq!(guide.text, "# Guide\n\nThe port is 8080.\n");
    assert_eq!(guide.file, None);
    let data = details(&mut client, "data.json");
    assert_eq!(data.format.as_deref(), Some("json"));
    assert_eq!(data.text, "{\"b\": 1,\n    \"a\": [2]}\n", "tabs as spaces");
    // Cut by what is read: numbered, as before, and said.
    let cut = details(&mut client, "big.json");
    assert_eq!(cut.format, None);
    assert!(cut.text.starts_with("  1  [1,1,"), "{}", &cut.text[..20]);
    // A picture and a PDF: UnifyTerm reads them by their full path; the text stays under it.
    for (rel, fallback) in [
        ("pic.PNG", "00000000  89 50 4e 47"),
        ("paper.pdf", "  1  %PDF-1.7"),
    ] {
        let shown = details(&mut client, rel);
        assert_eq!(shown.file, Some(fixture.id(rel)), "{rel}");
        assert_eq!(shown.format, None);
        assert!(shown.text.contains(fallback), "{rel}: {}", shown.text);
    }
    let plain = details(&mut client, "notes.txt");
    assert_eq!((plain.format, plain.file), (None, None));
    assert!(plain.text.starts_with("  1  one\n"), "{}", plain.text);
    // A sync question waiting: said in the text, which a picture would hide and JSON would break.
    let edited = edit_text(&mut client).replace(" notes.txt\n", " renamed.txt\n");
    run(&mut client, "edit", None, Some(&[("text", &edited)])).expect("the form is taken");
    for rel in ["pic.PNG", "data.json"] {
        let shown = details(&mut client, rel);
        assert_eq!((&shown.format, &shown.file), (&None, &None), "{rel}");
        assert!(shown.text.contains("= does them"), "{rel}: {}", shown.text);
    }
    drop(client);

    // Before 0.38: one string per name, numbered text; `file` is sent, and not read there.
    let mut client = start("0.37.0");
    let older = names_of(&rows(&mut client, "files", None));
    assert!(older.contains(&"\u{f07b} docs/".to_owned()), "{older:?}");
    let guide = details(&mut client, "docs/guide.md");
    assert_eq!(guide.format, None);
    assert!(guide.text.starts_with("  1  # Guide\n"), "{}", guide.text);
    assert_eq!(
        details(&mut client, "pic.PNG").file,
        Some(fixture.id("pic.PNG"))
    );
}

#[test]
fn unifyterm_0_40_previews_a_file_whole_on_l_draws_a_video_s_frame_and_widens_the_details() {
    let fixture = Fixture::new();
    std::fs::write(fixture.path("clip.MP4"), b"\x00\x00\x00\x18ftypmp42made-up").expect("made");
    std::fs::write(fixture.path("paper.pdf"), b"%PDF-1.7 made-up").expect("made");
    let start = |version: &str| {
        let mut params = fixture.params(&fixture.settings(), StartedFor::Window);
        params.host.version = version.into();
        Client::start(&[plugin()], &params, Host::new("files", None))
            .expect("started")
            .0
    };
    let video = |client: &mut Client| {
        client
            .call::<GetRow>(&RowGetParams {
                view: "files".into(),
                id: fixture.id("clip.MP4"),
            })
            .expect("details")
    };
    let mut client = start("0.40.0");
    let shown = manifest(&mut client);
    for view in shown["views"].as_array().expect("views") {
        let share = if ["files", "found"].contains(&view["id"].as_str().expect("an id")) {
            json!(0.5)
        } else {
            Value::Null
        };
        assert_eq!(view["detailsShare"], share, "{}", view["id"]);
    }
    assert_eq!(
        action(&shown, "enter")["title"],
        "Open folder or preview file"
    );
    // l on a file: UnifyTerm shows it whole, by its full path; on a folder, it is entered.
    let before = names_of(&rows(&mut client, "files", None));
    for rel in ["paper.pdf", "clip.MP4", "notes.txt"] {
        let done = run(&mut client, "enter", Some(&fixture.id(rel)), None).expect("previewed");
        assert_eq!(done.preview, Some(fixture.id(rel)), "{rel}");
        assert_eq!((done.open, done.note), (None, None), "{rel}");
    }
    assert_eq!(
        names_of(&rows(&mut client, "files", None)),
        before,
        "the folder stays"
    );
    let gone = fixture.id("gone.txt");
    let refused = run(&mut client, "enter", Some(&gone), None).expect_err("no file");
    assert!(
        reason(&refused).contains("Not a folder"),
        "{}",
        reason(&refused)
    );
    let done = run(&mut client, "enter", Some(&fixture.id("docs")), None).expect("entered");
    assert_eq!(done.preview, None);
    assert!(done.open.is_some());
    // A video's first frame, drawn by UnifyTerm; its first bytes stay under it.
    let clip = video(&mut client);
    assert_eq!(clip.file, Some(fixture.id("clip.MP4")));
    assert!(clip.text.contains("00000000  00 00 00 18"), "{}", clip.text);
    drop(client);

    // 0.39: as before. No preview, no video given (it would be read as a picture); the share is
    // sent, and an older UnifyTerm does not read it.
    let mut client = start("0.39.0");
    assert_eq!(
        action(&manifest(&mut client), "enter")["title"],
        "Open folder"
    );
    let refused =
        run(&mut client, "enter", Some(&fixture.id("paper.pdf")), None).expect_err("a file");
    assert!(
        reason(&refused).contains("Not a folder"),
        "{}",
        reason(&refused)
    );
    let clip = video(&mut client);
    assert_eq!(clip.file, None);
    assert!(clip.text.contains("00000000  00 00 00 18"), "{}", clip.text);
}

#[test]
fn a_start_written_with_slashes_is_shown_in_the_system_s_separators() {
    let fixture = Fixture::new();
    let root = fixture.root.path().display().to_string().replace('\\', "/");
    let mut client = fixture.start(&json!({"start": root}), StartedFor::Window);
    let other = if cfg!(windows) { '/' } else { '\\' };
    let listed = rows(&mut client, "files", None);
    assert!(
        listed.iter().any(|row| row.id == fixture.id("docs")),
        "{listed:?}"
    );
    for row in &listed {
        assert!(!row.id.contains(other), "{}", row.id);
    }
    let details = client
        .call::<GetRow>(&RowGetParams {
            view: "files".into(),
            id: fixture.id("docs/guide.md"),
        })
        .expect("details");
    let path = &details.fields[0].value;
    assert_eq!(path, &fixture.id("docs/guide.md"));
    assert!(!path.contains(other), "{path}");
    // A folder typed in the copy form, with slashes: copied there, in the system's form.
    let into = format!("{root}/src");
    run(
        &mut client,
        "copy",
        Some(&fixture.id("notes.txt")),
        Some(&[("path", &into)]),
    )
    .expect("copied");
    // Done on a thread, as big trees are.
    until("the copy", || fixture.path("src/notes.txt").is_file());
}

/// Started for the web page beside the window: it says so; it starts in the window's folder
/// and browses on its own (the window's view and what agents read stay); it offers no second
/// "up" for `h`; a path copied is answered for the phone's clipboard; giving to agents is the
/// window's; a place added on either side is the other's at once; nothing is told.
#[test]
fn a_run_for_the_web_page_browses_on_its_own_and_shares_the_places() {
    use ut_testkit::web::{WebRun, methods};
    let fixture = Fixture::new();
    let mut window = fixture.window();
    run(&mut window, "enter", Some(&fixture.id("docs")), None).expect("into docs");
    // The window's own listing writes its filter for agents: before what is compared.
    rows(&mut window, "files", None);
    let kept_before = fixture.kept();
    let mut web = WebRun::start(
        std::path::Path::new(&plugin()),
        fixture.data.path(),
        &fixture.settings(),
    );
    assert_eq!(web.manifest["startedFor"], "web");
    let has = |manifest: &Value, id: &str| {
        manifest["actions"]
            .as_array()
            .expect("actions")
            .iter()
            .any(|action| action["id"] == id)
    };
    assert!(
        !has(&web.manifest, "up_h"),
        "no second \"up\" on the web page"
    );
    let web_names = |web: &mut WebRun, view: &str| -> Vec<String> {
        let answer = web.call("rows/list", &json!({"view": view})).expect("rows");
        let rows: Vec<Row> = serde_json::from_value(answer["rows"].clone()).expect("rows");
        rows.iter().map(|row| row.id.clone()).collect()
    };
    assert_eq!(web_names(&mut web, "files"), [fixture.id("docs/guide.md")]);

    web.call("action/run", &json!({"action": "up", "view": "files"}))
        .expect("up on the web page");
    assert!(web_names(&mut web, "files").contains(&fixture.id("notes.txt")));
    assert_eq!(
        rows(&mut window, "files", None)
            .iter()
            .map(|row| row.id.clone())
            .collect::<Vec<_>>(),
        [fixture.id("docs/guide.md")]
    );
    let copied = web
        .call(
            "action/run",
            &json!({"action": "path", "view": "files", "item": fixture.id("notes.txt"),
                    "items": [fixture.id("notes.txt"), fixture.id("blob.bin")]}),
        )
        .expect("a path copied");
    assert_eq!(
        copied,
        json!({"copy": format!("{}\n{}", fixture.id("notes.txt"), fixture.id("blob.bin"))})
    );
    let given = web
        .call(
            "action/run",
            &json!({"action": "give", "view": "files", "item": fixture.id("notes.txt"),
                    "items": [fixture.id("notes.txt")]}),
        )
        .expect("answered with a note");
    assert_eq!(
        given["note"],
        "Agents are given files in UnifyTerm's window on the computer: give them there"
    );
    assert_eq!(
        fixture.kept(),
        kept_before,
        "the window's view and what agents read stay as the window wrote them"
    );

    web.call(
        "action/run",
        &json!({"action": "place_add", "view": "places"}),
    )
    .expect("a place added on the web page");
    let root = fixture.id("");
    assert!(
        rows(&mut window, "places", None)
            .iter()
            .any(|row| row.id == root),
        "the web page's place in the window"
    );
    run_on(
        &mut window,
        "places",
        "place_remove",
        Some(&root),
        None,
        None,
    )
    .expect("removed in the window");
    assert!(!web_names(&mut web, "places").contains(&root));
    assert_eq!(
        methods(&web.notices(Duration::from_secs(1))),
        Vec::<String>::new()
    );
    window.shutdown();
}

/// The web page's run tells nothing later: a copy is answered when done; a file that is not
/// there is said to be gone, for opening it as for the trash.
#[test]
fn a_run_for_the_web_page_answers_what_it_did_when_done() {
    use ut_testkit::web::WebRun;
    let fixture = Fixture::new();
    let mut web = WebRun::start(
        std::path::Path::new(&plugin()),
        fixture.data.path(),
        &fixture.settings(),
    );
    let into = fixture.id("src");
    let done = web
        .call(
            "action/run",
            &json!({"action": "copy", "view": "files", "item": fixture.id("notes.txt"),
                    "items": [fixture.id("notes.txt")], "form": {"path": into}}),
        )
        .expect("copied on the web page");
    assert!(
        fixture.path("src/notes.txt").is_file(),
        "copied before the answer"
    );
    assert!(
        done["note"]
            .as_str()
            .is_some_and(|note| note.starts_with("Copied: 1 → ")),
        "{done}"
    );
    let gone = fixture.id("no-such.txt");
    for action in ["open", "trash"] {
        let refused = web
            .call(
                "action/run",
                &json!({"action": action, "view": "files", "item": gone, "items": [gone]}),
            )
            .expect_err("nothing there");
        assert_eq!(
            refused["message"], "It is not there any more: no-such.txt",
            "{action}"
        );
    }
}
