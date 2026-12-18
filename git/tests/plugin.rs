//! The plugin as UnifyTerm runs it: started and spoken to by UnifyTerm's own client
//! (`unifyterm-plugin`), over real repositories made with git in a folder of the test's own.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use unifyterm_plugin::client::Client;
use unifyterm_plugin::host::Host;
use unifyterm_plugin::types::{
    ActionRunParams, HostInfo, InitializeParams, ItemsListParams, Row, RowGetParams, StartedFor,
    StatsGetParams, ThreadGetParams,
};
use unifyterm_plugin::wire::{GetRow, GetStats, GetThread, ListItems, ListRows, RunAction};

/// Runs real git in `dir`, as a person named for the tests would.
fn git(dir: &Path, args: &[&str]) -> String {
    let output = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args([
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.com",
            "-c",
            "init.defaultBranch=main",
            "-c",
            "commit.gpgsign=false",
            "-c",
            "core.autocrlf=false",
        ])
        .args(args)
        .env("GIT_TERMINAL_PROMPT", "0")
        .output()
        .expect("git runs");
    assert!(
        output.status.success(),
        "git {args:?} in {}: {}",
        dir.display(),
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn write(path: &Path, text: &str) {
    std::fs::create_dir_all(path.parent().expect("a folder")).expect("made");
    std::fs::write(path, text).expect("written");
}

fn commit(dir: &Path, file: &str, text: &str, message: &str) {
    write(&dir.join(file), text);
    git(dir, &["add", file]);
    git(dir, &["commit", "-q", "-m", message]);
}

/// The repositories: under `root`, each in its own state; their remote under `remotes`.
struct World {
    folder: tempfile::TempDir,
}

impl World {
    fn root(&self) -> PathBuf {
        self.folder.path().join("root")
    }

    fn remote(&self) -> PathBuf {
        self.folder.path().join("remotes").join("app.git")
    }

    /// Another clone of the remote, outside the root: what someone else pushes from.
    fn elsewhere(&self) -> PathBuf {
        self.folder.path().join("elsewhere")
    }

    fn clone_to(&self, name: &str) -> PathBuf {
        let to = self.root().join(name);
        std::fs::create_dir_all(to.parent().expect("a folder")).expect("made");
        git(
            self.folder.path(),
            &[
                "clone",
                "-q",
                &self.remote().to_string_lossy(),
                &to.to_string_lossy(),
            ],
        );
        to
    }

    /// Someone else pushes a commit.
    fn push_elsewhere(&self, message: &str) {
        let elsewhere = self.elsewhere();
        git(&elsewhere, &["pull", "-q", "--ff-only"]);
        commit(&elsewhere, "news.txt", message, message);
        git(&elsewhere, &["push", "-q"]);
    }

    fn new() -> Self {
        let world = Self {
            folder: tempfile::tempdir().expect("a folder"),
        };
        let remote = world.remote();
        std::fs::create_dir_all(&remote).expect("made");
        git(&remote, &["init", "-q", "--bare", "-b", "main"]);
        let elsewhere = world.elsewhere();
        git(
            world.folder.path(),
            &[
                "clone",
                "-q",
                &remote.to_string_lossy(),
                &elsewhere.to_string_lossy(),
            ],
        );
        commit(&elsewhere, "app.txt", "one\ntwo\n", "First");
        git(&elsewhere, &["push", "-q", "-u", "origin", "main"]);
        git(&elsewhere, &["push", "-q", "origin", "main:old"]);

        // In step with its upstream.
        world.clone_to("clean");
        // Files changed: one staged, one not, one new.
        let changed = world.clone_to("work/changed");
        write(&changed.join("app.txt"), "one\ntwo\nunstaged line\n");
        commit(&changed, "staged.txt", "x\n", "Staged file");
        git(&changed, &["reset", "-q", "--soft", "HEAD~1"]);
        write(&changed.join("notes.txt"), "new\n");
        // Two commits not pushed.
        let ahead = world.clone_to("ahead");
        commit(&ahead, "a1.txt", "1\n", "Ahead one");
        commit(&ahead, "a2.txt", "2\n", "Ahead two");
        // A stash, and nothing else.
        let stashed = world.clone_to("stashed");
        write(&stashed.join("app.txt"), "stashed\n");
        git(&stashed, &["stash", "-q"]);
        // Other branches: one with a commit not pushed, one whose upstream is gone.
        let branches = world.clone_to("branches");
        git(&branches, &["checkout", "-q", "-b", "feature"]);
        git(&branches, &["push", "-q", "-u", "origin", "feature"]);
        commit(&branches, "f.txt", "f\n", "Feature work");
        git(&branches, &["checkout", "-q", "-b", "old", "origin/old"]);
        git(&branches, &["checkout", "-q", "main"]);
        // A merge left with a conflict.
        let merging = world.clone_to("merging");
        git(&merging, &["checkout", "-q", "-b", "side"]);
        commit(&merging, "app.txt", "side\n", "Side");
        git(&merging, &["checkout", "-q", "main"]);
        commit(&merging, "app.txt", "main\n", "Main");
        let merged = Command::new("git")
            .arg("-C")
            .arg(&merging)
            .args([
                "-c",
                "user.name=Test",
                "-c",
                "user.email=test@example.com",
                "merge",
                "-q",
                "side",
            ])
            .output()
            .expect("git runs");
        assert!(!merged.status.success(), "the merge stops at its conflict");
        // No remote at all.
        let local = world.root().join("local");
        std::fs::create_dir_all(&local).expect("made");
        git(&local, &["init", "-q", "-b", "main"]);
        commit(&local, "l.txt", "l\n", "Local");
        // No commit yet.
        let empty = world.root().join("empty");
        std::fs::create_dir_all(&empty).expect("made");
        git(&empty, &["init", "-q", "-b", "main"]);
        // Behind: someone else pushed, and it was fetched.
        let behind = world.clone_to("behind");
        world.push_elsewhere("Pushed elsewhere");
        git(&behind, &["fetch", "-q"]);
        // The upstream of `old` deleted, and pruned in `branches`.
        git(&elsewhere, &["push", "-q", "origin", "--delete", "old"]);
        git(&branches, &["fetch", "-q", "--prune"]);
        // Never looked into.
        let skipped = world.root().join("node_modules").join("dep");
        std::fs::create_dir_all(&skipped).expect("made");
        git(&skipped, &["init", "-q"]);
        world
    }

    fn start(&self, version: &str, started_for: StartedFor, settings: &Value) -> (Client, Host) {
        let mut all = json!({"roots": [self.root().to_string_lossy()], "depth": 3});
        for (key, value) in settings.as_object().expect("settings") {
            all[key] = value.clone();
        }
        let params = InitializeParams {
            protocol: unifyterm_plugin::PROTOCOL,
            host: HostInfo {
                name: "UnifyTerm".into(),
                version: version.into(),
                os: std::env::consts::OS.into(),
            },
            data_dir: self.folder.path().join("data"),
            settings: all,
            proxy: None,
            locale: "en".into(),
            started_for,
        };
        let host = Host::new("git", None);
        let (mut client, left_out) = Client::start(
            &[env!("CARGO_BIN_EXE_unifyterm-git").to_owned()],
            &params,
            host.clone(),
        )
        .expect("started");
        assert!(
            left_out.is_empty(),
            "UnifyTerm leaves nothing out: {left_out:?}"
        );
        if started_for == StartedFor::Window {
            first_read(&mut client);
        }
        (client, host)
    }

    fn id(&self, name: &str) -> String {
        name.split('/')
            .fold(self.root(), |path, part| path.join(part))
            .to_string_lossy()
            .into_owned()
    }
}

fn rows(client: &mut Client, filter: Option<&str>, query: Option<&str>) -> Vec<Row> {
    client
        .call::<ListRows>(&ItemsListParams {
            view: "repos".into(),
            filter: filter.map(str::to_owned),
            query: query.map(str::to_owned),
            cursor: None,
        })
        .expect("listed")
        .rows
}

/// `rows/list` as the plugin answers it, the filters' counts too (UnifyTerm 0.32's; the client
/// here is older and leaves them out).
struct RowsAsSent;

impl unifyterm_plugin::wire::Call for RowsAsSent {
    const METHOD: &'static str = "rows/list";
    type Params = ItemsListParams;
    type Answer = Value;
}

/// Each filter's count, with `query`, is the number of repositories that filter shows with it
/// (rows with no parent: a branch's row is under its repository's).
fn assert_counts_are_repositories(client: &mut Client, query: Option<&str>) {
    let filters = ["Unfinished", "All", "Not pushed", "Behind"];
    let counts = client
        .call::<RowsAsSent>(&ItemsListParams {
            view: "repos".into(),
            filter: None,
            query: query.map(str::to_owned),
            cursor: None,
        })
        .expect("listed")["counts"]
        .clone();
    assert_eq!(
        counts.as_object().map(serde_json::Map::len),
        Some(filters.len()),
        "one for each filter: {counts}"
    );
    for filter in filters {
        let repositories = rows(client, Some(filter), query)
            .iter()
            .filter(|row| row.parent.is_none())
            .count();
        assert_eq!(counts[filter], repositories, "{filter} {query:?}: {counts}");
    }
}

/// Waits until a window's run has read once, as a person sees the rows before pressing a key:
/// on a busy machine the first round may take longer than one answer waits.
fn first_read(client: &mut Client) {
    let until = Instant::now() + Duration::from_mins(1);
    loop {
        let asked = client.call::<ListRows>(&ItemsListParams {
            view: "repos".into(),
            ..ItemsListParams::default()
        });
        match asked {
            Err(error)
                if format!("{error:#}").contains("Reading the repositories")
                    && Instant::now() < until => {}
            _ => return,
        }
    }
}

/// Each row as `name state` (a branch's row indented under its repository's).
fn shown(rows: &[Row]) -> Vec<String> {
    rows.iter()
        .map(|row| {
            let state = row.cells["state"]
                .get("text")
                .unwrap_or(&row.cells["state"])
                .as_str()
                .unwrap_or_default()
                .to_owned();
            let name = row.cells["name"].as_str().unwrap_or_default();
            if row.parent.is_some() {
                format!("  {name} {state}")
            } else {
                format!("{name} {state}")
            }
        })
        .collect()
}

fn act(client: &mut Client, action: &str, view: &str, items: &[String]) -> anyhow::Result<Value> {
    client
        .call::<RunAction>(&ActionRunParams {
            action: action.into(),
            view: view.into(),
            item: items.first().cloned(),
            items: (items.len() > 1).then(|| items.to_vec()),
            ..ActionRunParams::default()
        })
        .map(|done| serde_json::to_value(done).expect("JSON"))
}

/// Started for the web page: it says so, reads the repositories when asked, keeps what it
/// read within its refresh, reads again on refresh (no rounds to wake), and tells nothing.
#[test]
fn a_run_for_the_web_page_reads_when_asked_and_on_refresh() {
    use ut_testkit::web::{WebRun, methods};
    let world = World::new();
    let settings = json!({"roots": [world.root().to_string_lossy()], "depth": 3,
                          "refresh_seconds": 600});
    let program = PathBuf::from(env!("CARGO_BIN_EXE_unifyterm-git"));
    let mut web = WebRun::start(&program, &world.folder.path().join("data"), &settings);
    assert_eq!(web.manifest["startedFor"], "web");
    let clean = world.id("clean");
    let state_of = |web: &mut WebRun| -> String {
        let answer = web
            .call("rows/list", &json!({"view": "repos", "filter": "All"}))
            .expect("listed");
        let row = answer["rows"]
            .as_array()
            .expect("rows")
            .iter()
            .find(|row| row["id"] == clean.as_str())
            .cloned()
            .expect("the clean repository shown");
        let state = &row["cells"]["state"];
        state.get("text").unwrap_or(state).to_string()
    };
    let before = state_of(&mut web);
    write(&world.root().join("clean").join("later.txt"), "later\n");
    assert_eq!(state_of(&mut web), before, "kept within the refresh");
    web.call("action/run", &json!({"action": "refresh", "view": "repos"}))
        .expect("refreshed");
    assert_ne!(state_of(&mut web), before, "read again on refresh");
    assert_eq!(
        methods(&web.notices(Duration::from_secs(2))),
        Vec::<String>::new()
    );
}

#[test]
#[allow(clippy::too_many_lines)]
fn unifyterm_0_26_shows_the_repositories_with_work_left_first() {
    use unifyterm_plugin::manifest::{Component, Tree};
    let _turn = beside_others();
    let world = World::new();
    let (mut client, host) = world.start("0.26.0", StartedFor::Window, &json!({}));
    let clashes: Vec<String> = ut_testkit::taken_in(&client.manifest)
        .iter()
        .map(ToString::to_string)
        .collect();
    assert_eq!(clashes, Vec::<String>::new());
    let view = &client.manifest.views[0];
    assert_eq!(
        view.components,
        [
            Component::Stats {
                follows: unifyterm_plugin::manifest::Follows::View
            },
            Component::Table { tree: Tree::Shown },
            Component::Detail
        ]
    );

    // Work left first: changes, commits not pushed (a branch's too), a stash, a merge half done.
    assert_eq!(
        shown(&rows(&mut client, None, None)),
        [
            "ahead not pushed",
            "branches not pushed",
            "  feature not pushed",
            "merging merging",
            "stashed stashed",
            "work/changed changes"
        ]
    );
    let all = rows(&mut client, Some("All"), None);
    assert_eq!(
        shown(&all),
        [
            "ahead not pushed",
            "behind behind",
            "branches not pushed",
            "  feature not pushed",
            "  old upstream gone",
            "clean clean",
            "empty clean",
            "local clean",
            "merging merging",
            "  side local only",
            "stashed stashed",
            "work/changed changes"
        ],
        "node_modules is never looked into"
    );
    let changed = all
        .iter()
        .find(|row| row.id == world.id("work/changed"))
        .expect("changed");
    assert_eq!(changed.cells["branch"], "main");
    assert_eq!(changed.cells["files"], 3, "one staged, one not, one new");
    assert_eq!(changed.cells["ahead"], Value::Null, "nothing ahead: empty");
    let ahead = all
        .iter()
        .find(|row| row.id == world.id("ahead"))
        .expect("ahead");
    assert_eq!(ahead.cells["ahead"], 2);
    let empty = all
        .iter()
        .find(|row| row.id == world.id("empty"))
        .expect("empty");
    assert_eq!(empty.cells["branch"], "main (no commits yet)");
    let feature = all
        .iter()
        .find(|row| row.cells["name"] == "feature")
        .expect("feature");
    assert_eq!(
        feature.parent.as_deref(),
        Some(world.id("branches").as_str())
    );
    assert_eq!(feature.cells["branch"], "origin/feature");
    assert_eq!(feature.cells["ahead"], 1);
    assert_eq!(
        shown(&rows(&mut client, Some("Not pushed"), None)),
        [
            "ahead not pushed",
            "branches not pushed",
            "  feature not pushed",
            "merging merging"
        ],
        "the merge's own commit is not pushed either"
    );
    assert_eq!(
        shown(&rows(&mut client, Some("Behind"), None)),
        ["behind behind", "branches not pushed"],
        "branches fetched after the push: its main is behind"
    );
    assert_eq!(
        shown(&rows(&mut client, Some("All"), Some("FEAT"))),
        ["branches not pushed", "  feature not pushed"],
        "a branch found is given under its repository"
    );
    // The counts beside the filters: repositories, not the branches under them.
    for query in [None, Some("FEAT"), Some("behind"), Some("found by nothing")] {
        assert_counts_are_repositories(&mut client, query);
    }

    let stats = client
        .call::<GetStats>(&StatsGetParams {
            view: "repos".into(),
            ..StatsGetParams::default()
        })
        .expect("numbers");
    let numbers: Vec<(String, Value)> = stats
        .stats
        .iter()
        .map(|stat| (stat.label.clone(), stat.value.clone()))
        .collect();
    assert_eq!(
        numbers,
        [
            ("Repositories".to_owned(), json!(9)),
            ("Changes".to_owned(), json!(2)),
            ("Not pushed".to_owned(), json!(3)),
            ("Behind".to_owned(), json!(2)),
            ("Stashes".to_owned(), json!(1))
        ]
    );

    // Details: a repository's files and commits; a branch's commits not pushed.
    let details = client
        .call::<GetRow>(&RowGetParams {
            view: "repos".into(),
            id: world.id("work/changed"),
        })
        .expect("details");
    let field = |label: &str| {
        details
            .fields
            .iter()
            .find(|field| field.label == label)
            .map(|field| field.value.clone())
            .unwrap_or_default()
    };
    assert_eq!(
        (field("Staged"), field("Not staged"), field("Untracked")),
        ("1".into(), "1".into(), "1".into())
    );
    assert_eq!(field("Upstream"), "origin/main (↑0 ↓0)");
    assert!(details.text.contains(" M app.txt"), "{}", details.text);
    assert!(details.text.contains("A  staged.txt"), "{}", details.text);
    assert!(details.text.contains("?? notes.txt"), "{}", details.text);
    assert!(
        details.text.contains("First"),
        "recent commits: {}",
        details.text
    );
    let branch = client
        .call::<GetRow>(&RowGetParams {
            view: "repos".into(),
            id: feature.id.clone(),
        })
        .expect("details");
    assert!(
        branch.text.starts_with("Commits not pushed\n"),
        "{}",
        branch.text
    );
    assert!(branch.text.contains("Feature work"), "{}", branch.text);
    let merging = client
        .call::<GetRow>(&RowGetParams {
            view: "repos".into(),
            id: world.id("merging"),
        })
        .expect("details");
    assert!(
        merging
            .fields
            .iter()
            .any(|field| field.label == "In progress" && field.value == "merging")
    );

    // The changes: the repositories with files changed, each one's diff.
    let items = client
        .call::<ListItems>(&ItemsListParams {
            view: "changes".into(),
            ..ItemsListParams::default()
        })
        .expect("listed")
        .items;
    let titles: Vec<&str> = items.iter().map(|item| item.title.as_str()).collect();
    assert_eq!(titles, ["merging", "work/changed"]);
    let thread = client
        .call::<GetThread>(&ThreadGetParams {
            view: "changes".into(),
            id: world.id("work/changed"),
        })
        .expect("the changes");
    let authors: Vec<&str> = thread
        .messages
        .iter()
        .map(|message| message.author.as_str())
        .collect();
    assert_eq!(authors, ["git", "Staged changes", "Changes not staged"]);
    assert!(thread.messages[0].text.contains("?? notes.txt"));
    assert_eq!(thread.messages[1].format.as_deref(), Some("diff"));
    assert!(
        thread.messages[1].text.contains("+++ b/staged.txt"),
        "{}",
        thread.messages[1].text
    );
    assert!(
        thread.messages[2].text.contains("+unstaged line"),
        "{}",
        thread.messages[2].text
    );

    // Actions.
    let note = act(&mut client, "changes", "repos", &[world.id("clean")]).expect("ran");
    assert_eq!(note["note"], "This repository has no changes");
    let open = act(&mut client, "changes", "repos", &[world.id("work/changed")]).expect("ran");
    assert_eq!(
        open["open"],
        json!({"view": "changes", "item": world.id("work/changed")})
    );
    let no_page = act(&mut client, "web", "repos", &[world.id("clean")]).expect("ran");
    assert_eq!(
        no_page["note"], "This repository has no web address",
        "a folder's remote has no page"
    );
    // `origin` over another remote, though another comes first.
    git(
        &world.root().join("local"),
        &["remote", "add", "fork", "git@github.com:me/local.git"],
    );
    git(
        &world.root().join("local"),
        &["remote", "add", "origin", "git@github.com:acme/local.git"],
    );
    host.acted();
    act(&mut client, "web", "repos", &[world.id("local")]).expect("ran");
    assert_eq!(host.opens(), ["https://github.com/acme/local/tree/main"]);
    // A remote whose name looks like an option (a repository's config is anyone's) is a name.
    let local = world.root().join("local");
    git(&local, &["remote", "remove", "origin"]);
    git(&local, &["remote", "remove", "fork"]);
    git(
        &local,
        &[
            "config",
            "remote.--push.url",
            "git@github.com:acme/dash.git",
        ],
    );
    host.acted();
    act(&mut client, "web", "repos", &[world.id("local")]).expect("ran");
    assert_eq!(host.opens(), ["https://github.com/acme/dash/tree/main"]);

    // Fetch: what someone else pushed (twice since `clean` was made) is seen as behind.
    world.push_elsewhere("Pushed again");
    let fetched = act(
        &mut client,
        "fetch",
        "repos",
        &[world.id("clean"), world.id("ahead")],
    )
    .expect("ran");
    assert_eq!(fetched["note"], "Fetched 2");
    let behind = rows(&mut client, Some("Behind"), None);
    assert_eq!(
        shown(&behind),
        [
            "ahead not pushed",
            "behind behind",
            "branches not pushed",
            "clean behind"
        ]
    );
    assert_eq!(
        behind
            .iter()
            .find(|row| row.id == world.id("clean"))
            .expect("clean")
            .cells["behind"],
        2
    );

    // Read again: a repository made since is found.
    let made = world.root().join("made");
    std::fs::create_dir_all(&made).expect("made");
    git(&made, &["init", "-q", "-b", "main"]);
    write(&made.join("x.txt"), "x\n");
    let read = act(&mut client, "refresh", "repos", &[]).expect("ran");
    assert_eq!(read["note"], "Read again");
    assert!(shown(&rows(&mut client, None, None)).contains(&"made changes".to_owned()));
    client.shutdown();
}

#[test]
fn unifyterm_0_24_gets_a_flat_table_and_plain_changes() {
    let _turn = beside_others();
    let world = World::new();
    let (mut client, _) = world.start("0.24.0", StartedFor::Window, &json!({}));
    let view = &client.manifest.views[0];
    assert_eq!(
        view.agents,
        unifyterm_plugin::manifest::ViewAgents::Read,
        "0.22 makes the tool"
    );
    assert_eq!(
        view.components,
        Vec::new(),
        "no components: UnifyTerm 0.24 draws the table as before"
    );
    let all = rows(&mut client, Some("All"), None);
    assert!(
        all.iter().all(|row| row.parent.is_none()),
        "no branch rows where no tree is drawn"
    );
    assert_eq!(all.len(), 9);
    let stats = client.call::<GetStats>(&StatsGetParams {
        view: "repos".into(),
        ..StatsGetParams::default()
    });
    assert!(stats.is_err(), "no numbers for 0.24");
    let thread = client
        .call::<GetThread>(&ThreadGetParams {
            view: "changes".into(),
            id: world.id("work/changed"),
        })
        .expect("the changes");
    assert!(
        thread
            .messages
            .iter()
            .all(|message| message.format.is_none()),
        "plain text for 0.24"
    );
    client.shutdown();
}

#[test]
fn a_run_for_tools_reads_when_asked() {
    let _turn = beside_others();
    let world = World::new();
    let (old, _) = world.start("0.21.0", StartedFor::Window, &json!({}));
    assert_eq!(
        old.manifest.views[0].agents,
        unifyterm_plugin::manifest::ViewAgents::None,
        "before 0.22 no agents field"
    );
    old.shutdown();
    let (mut client, _) = world.start("0.26.0", StartedFor::Tools, &json!({}));
    assert_eq!(rows(&mut client, None, None).len(), 6);
    client.shutdown();
}

#[test]
fn no_git_and_no_repositories_are_said() {
    let _turn = beside_others();
    let world = World::new();
    let (mut client, _) = world.start(
        "0.26.0",
        StartedFor::Window,
        &json!({"git": "/no/such/git"}),
    );
    let refused = client
        .call::<ListRows>(&ItemsListParams {
            view: "repos".into(),
            ..ItemsListParams::default()
        })
        .expect_err("no git");
    assert!(
        format!("{refused:#}").contains("starting /no/such/git"),
        "{refused:#}"
    );
    client.shutdown();
    let nothing = world.folder.path().join("nothing");
    std::fs::create_dir_all(&nothing).expect("made");
    let (mut client, _) = world.start(
        "0.26.0",
        StartedFor::Window,
        &json!({"roots": [nothing.to_string_lossy()]}),
    );
    let refused = client
        .call::<ListRows>(&ItemsListParams {
            view: "repos".into(),
            ..ItemsListParams::default()
        })
        .expect_err("none");
    assert!(
        format!("{refused:#}").contains("No Git repositories under these folders"),
        "{refused:#}"
    );
    client.shutdown();
}

#[test]
fn a_big_diff_is_cut_at_a_file_s_start_and_said() {
    let _turn = beside_others();
    let world = World::new();
    let big = world.root().join("big");
    std::fs::create_dir_all(&big).expect("made");
    git(&big, &["init", "-q", "-b", "main"]);
    let line = "x".repeat(600);
    for n in 0..1200 {
        write(&big.join(format!("f{n:04}.txt")), &format!("{line}\n"));
    }
    git(&big, &["add", "."]);
    let (mut client, _) = world.start("0.26.0", StartedFor::Window, &json!({}));
    let thread = client
        .call::<GetThread>(&ThreadGetParams {
            view: "changes".into(),
            id: world.id("big"),
        })
        .expect("the changes");
    let authors: Vec<&str> = thread
        .messages
        .iter()
        .map(|message| message.author.as_str())
        .collect();
    assert_eq!(
        authors,
        [
            "git",
            "Staged changes",
            "Staged changes",
            "Changes not staged"
        ]
    );
    let diff = &thread.messages[1].text;
    assert!(diff.len() <= 512 * 1024, "{}", diff.len());
    assert!(diff.ends_with(&format!("+{line}\n")), "whole files only");
    assert!(diff.matches("diff --git").count() < 1200);
    assert!(
        thread.messages[2]
            .text
            .starts_with("The changes are too big: only the first "),
        "{}",
        thread.messages[2].text
    );
    client.shutdown();
}

#[test]
fn a_fetch_asks_nothing_on_the_terminal_and_a_failure_is_named() {
    let _turn = beside_others();
    let world = World::new();
    let remote = world.root().join("remote-ssh");
    std::fs::create_dir_all(&remote).expect("made");
    git(&remote, &["init", "-q", "-b", "main"]);
    commit(&remote, "r.txt", "r\n", "R");
    git(
        &remote,
        &[
            "remote",
            "add",
            "origin",
            "ssh://git@example.invalid/o/r.git",
        ],
    );
    // The ssh git would run: it writes what it was told, and fails as a refused key would.
    let told = world.folder.path().join("told.txt");
    let told_shown = told.to_string_lossy().replace('\\', "/");
    git(
        &remote,
        &[
            "config",
            "core.sshCommand",
            &format!(
                "echo \"$SSH_ASKPASS_REQUIRE $SSH_ASKPASS $GIT_TERMINAL_PROMPT\" > '{told_shown}'; exit 1 #"
            ),
        ],
    );
    let (mut client, _) = world.start("0.26.0", StartedFor::Window, &json!({}));
    let fetched = act(
        &mut client,
        "fetch",
        "repos",
        &[world.id("remote-ssh"), world.id("clean")],
    )
    .expect("ran");
    let note = fetched["note"].as_str().expect("a note");
    assert!(
        note.starts_with("fetch failed: remote-ssh: git fetch failed"),
        "{note}"
    );
    assert!(!note.contains("clean"), "the other is fetched: {note}");
    assert_eq!(
        std::fs::read_to_string(&told).expect("ssh ran").trim(),
        "force false 0"
    );
    client.shutdown();
}

/// Tests that count on a round's time take turns with the others: run beside them, the machine's
/// load (other tests' git, 8 at once each) eats the room the counted time leaves, and what ends
/// in time comes down to chance.
static TURNS: std::sync::RwLock<()> = std::sync::RwLock::new(());

/// A turn beside the other tests.
fn beside_others() -> std::sync::RwLockReadGuard<'static, ()> {
    TURNS
        .read()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// A turn alone: no other test of this file runs meanwhile.
fn alone() -> std::sync::RwLockWriteGuard<'static, ()> {
    TURNS
        .write()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn slow_git() -> PathBuf {
    Path::new(env!("CARGO_BIN_EXE_unifyterm-git"))
        .parent()
        .expect("its folder")
        .join("examples")
        .join(format!("slow_git{}", std::env::consts::EXE_SUFFIX))
}

/// A run for tools over repositories named `names` under a folder of their own, read with
/// `examples/slow_git.rs`: the status of those named `slow…` takes 4 s.
fn slow_world(names: &[String]) -> (tempfile::TempDir, Client) {
    let folder = tempfile::tempdir().expect("a folder");
    let root = folder.path().join("root");
    for name in names {
        let one = root.join(name);
        std::fs::create_dir_all(&one).expect("made");
        git(&one, &["init", "-q"]);
    }
    let params = InitializeParams {
        protocol: unifyterm_plugin::PROTOCOL,
        host: HostInfo {
            name: "UnifyTerm".into(),
            version: "0.26.0".into(),
            os: std::env::consts::OS.into(),
        },
        data_dir: folder.path().join("data"),
        settings: json!({"roots": [root.to_string_lossy()], "depth": 2,
                         "git": [slow_git().to_string_lossy()]}),
        proxy: None,
        locale: "en".into(),
        started_for: StartedFor::Tools,
    };
    let (client, _) = Client::start(
        &[env!("CARGO_BIN_EXE_unifyterm-git").to_owned()],
        &params,
        Host::new("git", None),
    )
    .expect("started");
    (folder, client)
}

#[test]
fn a_round_the_time_runs_out_on_is_made_up_by_the_next() {
    let _turn = alone();
    // 16 repositories whose status takes 4 s, read 8 at once, in a run for tools (8 s an answer):
    // the first 8 are read; the other 8 begin with less than a fair 4 s left, and are not taken as
    // unreadable but read first by the next answer.
    let names: Vec<String> = (0..16).map(|n| format!("slow{n:02}")).collect();
    let (_folder, mut client) = slow_world(&names);
    let mut all_rows = || {
        client
            .call::<ListRows>(&ItemsListParams {
                view: "repos".into(),
                filter: Some("All".into()),
                ..ItemsListParams::default()
            })
            .map(|list| list.rows)
    };
    // (How many the first answer read depends on the machine's load: 8 when idle.)
    let first = format!("{:#}", all_rows().expect_err("not all read"));
    let read: usize = first
        .split("Reading the repositories… (")
        .nth(1)
        .and_then(|rest| rest.split('/').next())
        .and_then(|count| count.parse().ok())
        .unwrap_or_else(|| panic!("{first}"));
    assert!(read < 16 && first.contains("/16)"), "{first}");
    let mut answers = 1;
    let all = loop {
        answers += 1;
        match all_rows() {
            Ok(all) => break all,
            Err(error) => assert!(answers < 4, "not read by the third answer: {error:#}"),
        }
    };
    assert_eq!(all.len(), 16);
    let states: Vec<&Value> = all.iter().map(|row| &row.cells["state"]["text"]).collect();
    assert!(states.iter().all(|state| *state == "clean"), "{states:?}");
    client.shutdown();
}

#[test]
fn a_row_asked_first_leaves_its_own_git_time() {
    let _turn = alone();
    // In a run for tools, a row's details asked before any read: the read takes half the
    // answer's time at most, so the row's own git still has the rest.
    let mut names = vec!["a-quick".to_owned()];
    names.extend((0..16).map(|n| format!("slow{n:02}")));
    let (folder, mut client) = slow_world(&names);
    let id = folder
        .path()
        .join("root")
        .join("a-quick")
        .to_string_lossy()
        .into_owned();
    let began = std::time::Instant::now();
    let row = client
        .call::<GetRow>(&RowGetParams {
            view: "repos".into(),
            id,
        })
        .expect("its details");
    assert!(row.text.contains("No commits yet"), "{}", row.text);
    assert!(
        began.elapsed() < std::time::Duration::from_secs(10),
        "within UnifyTerm's wait: {:?}",
        began.elapsed()
    );
    client.shutdown();
}
