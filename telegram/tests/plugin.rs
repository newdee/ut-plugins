//! The plugin as UnifyTerm runs it: started and spoken to by UnifyTerm's own client
//! (`unifyterm-plugin`), its secrets kept by UnifyTerm's own keeper, and a made-up Telegram account
//! behind it (the plugin's fake client, turned on by its argument `--made-up-account`). The real account is
//! checked at acceptance. Every name, number and code here is made up.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use unifyterm_plugin::client::Client;
use unifyterm_plugin::confirm::{Answer, Confirm};
use unifyterm_plugin::host::Host;
use unifyterm_plugin::types::{
    ActionDone, HostInfo, InitializeParams, Item, Notify, StartedFor, Thread, ToolDone,
};
use unifyterm_plugin::wire::{
    AddSource, CallTool, GetFile, GetThread, ListItems, ListSources, Notice, RemoveSource,
    RunAction,
};
use unifyterm_secrets::{FILE, Keeper, Key};

const WAIT: Duration = Duration::from_secs(20);
const OWNER: &str = "plugin:telegram";
const PHONE: &str = "+15550001234";
const API_ID: i64 = 12345;
const API_HASH: &str = "made-up-hash-0123456789abcdef";
/// The secret UnifyTerm keeps the api hash under (its name is UnifyTerm's).
const HASH_SECRET: &str = "sources:account:api_hash";
const SESSION: &str = "telegram-session";
const CODE: &str = "24680";
const CLOUD: &str = "made-up-cloud-9";
const MINUTE: i64 = 60_000;

fn plugin() -> String {
    env!("CARGO_BIN_EXE_unifyterm-telegram").to_owned()
}

fn now() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

fn ago(minutes: i64) -> i64 {
    now() - minutes * MINUTE
}

/// Ann (2 unread, pinned: a question, the person's answer quoting it, a photo, a file), the
/// team's group, a muted channel (5 unread), Saved Messages, an archived friend (1 unread), and a
/// chat with a video too big to download.
fn world() -> Value {
    json!({
        "name": "Demo Person", "phone": PHONE, "code": CODE, "hint": "",
        "chats": [
            {"id": 101, "title": "Ann Example", "kind": "person", "unread": 2, "pinned": true, "messages": [
                {"id": 1, "author": "Ann Example", "time": ago(60), "text": "Lunch **tomorrow**?"},
                {"id": 2, "mine": true, "time": ago(50), "text": "Sure", "reply_to": 1},
                {"id": 3, "author": "Ann Example", "time": ago(40), "text": "", "media": {"kind": "photo", "bytes": 120_000}},
                {"id": 4, "author": "Ann Example", "time": ago(30), "text": "the menu",
                 "media": {"kind": "file", "name": "menu.pdf", "bytes": 2_202_009}}
            ]},
            {"id": -1001, "title": "Made-up Team", "kind": "group", "messages": [
                {"id": 7, "author": "Bo Sample", "time": ago(120), "text": "deploy done"}
            ]},
            {"id": -1002, "title": "Demo News", "kind": "channel", "unread": 5, "muted": true, "messages": [
                {"id": 9, "author": "Demo News", "time": ago(200), "text": "release notes"}
            ]},
            {"id": 555, "title": "", "kind": "saved", "messages": [
                {"id": 1, "mine": true, "time": ago(300), "text": "note to self"}
            ]},
            {"id": 202, "title": "Old Friend", "kind": "person", "unread": 1, "archived": true, "messages": [
                {"id": 1, "author": "Old Friend", "time": ago(9000), "text": "long time"}
            ]},
            {"id": 303, "title": "Big Files", "kind": "person", "messages": [
                {"id": 1, "author": "Big Files", "time": ago(100), "text": "",
                 "media": {"kind": "video", "seconds": 75, "bytes": 60_000_000}}
            ]}
        ]
    })
}

/// A test's folder: the made-up account beside the plugin's folder, and UnifyTerm's secrets.
struct Setup {
    folder: tempfile::TempDir,
}

impl Setup {
    /// The account `world`; `signed_in`: the account and its session kept already.
    fn new(world: &Value, signed_in: bool) -> Self {
        let folder = tempfile::tempdir().expect("a folder");
        let setup = Self { folder };
        setup.set_world(world);
        std::fs::create_dir_all(setup.data()).expect("the plugin's folder");
        setup
            .keeper()
            .open()
            .expect("open")
            .set(OWNER, HASH_SECRET, API_HASH)
            .expect("kept");
        if signed_in {
            let account = json!({"phone": PHONE, "api_id": API_ID, "api_hash": HASH_SECRET, "name": "Demo Person"});
            std::fs::write(setup.data().join("account.json"), account.to_string())
                .expect("written");
            setup
                .keeper()
                .open()
                .expect("open")
                .set(OWNER, SESSION, &format!("made-up-session:{PHONE}"))
                .expect("kept");
        }
        setup
    }

    fn data(&self) -> PathBuf {
        self.folder.path().join("data")
    }

    fn world_path(&self) -> PathBuf {
        self.folder.path().join("fake-world.json")
    }

    /// The made-up account changed whole: the plugin, which reads it at each call, never reads
    /// half of it.
    fn set_world(&self, world: &Value) {
        let next = self.folder.path().join("fake-world.json.next");
        std::fs::write(&next, world.to_string()).expect("written");
        std::fs::rename(&next, self.world_path()).expect("replaced");
    }

    fn keeper(&self) -> Keeper {
        Keeper::given(
            self.folder.path().join(FILE),
            Key::from_text("a long enough key for the tests").expect("a key"),
        )
    }

    fn secret(&self, name: &str) -> Option<String> {
        self.keeper()
            .open()
            .expect("open")
            .get(OWNER, name)
            .expect("read")
    }

    /// What the plugin did to the made-up account, a call each.
    fn calls(&self) -> Vec<Value> {
        let mut path = self.world_path().into_os_string();
        path.push(".calls");
        std::fs::read_to_string(path)
            .unwrap_or_default()
            .lines()
            .map(|line| serde_json::from_str(line).expect("a call"))
            .collect()
    }

    fn calls_named(&self, name: &str) -> Vec<Value> {
        self.calls()
            .into_iter()
            .filter(|call| call["call"] == name)
            .collect()
    }

    fn arrive(&self, arrival: &Value) {
        use std::io::Write as _;
        let mut path = self.world_path().into_os_string();
        path.push(".arrivals");
        let mut file = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
            .expect("arrivals");
        writeln!(file, "{arrival}").expect("written");
    }

    fn params(&self, started_for: StartedFor, settings: Value, locale: &str) -> InitializeParams {
        InitializeParams {
            protocol: unifyterm_plugin::PROTOCOL,
            host: HostInfo {
                name: "UnifyTerm".into(),
                version: "0.40.0".into(),
                os: std::env::consts::OS.into(),
                nerd_font: None,
                settings: serde_json::Map::new(),
            },
            data_dir: self.data(),
            settings,
            proxy: None,
            locale: locale.into(),
            started_for,
        }
    }

    fn start(&self, started_for: StartedFor) -> Client {
        self.start_with(started_for, json!({}), "en")
    }

    fn start_with(&self, started_for: StartedFor, settings: Value, locale: &str) -> Client {
        self.start_host(
            started_for,
            settings,
            locale,
            Host::new("telegram", Some(self.keeper())),
        )
    }

    /// A run for agents where the person answers `answer` (none: they cannot be asked); the
    /// questions asked are kept.
    fn start_asking(&self, answer: Option<Answer>) -> Agents {
        self.start_asking_in(answer, "en")
    }

    /// [`Self::start_asking`] with UnifyTerm's language `locale`.
    fn start_asking_in(&self, answer: Option<Answer>, locale: &str) -> Agents {
        self.start_asking_with(answer, json!({}), locale)
    }

    /// [`Self::start_asking`] with the plugin's `settings` and UnifyTerm's language `locale`.
    fn start_asking_with(&self, answer: Option<Answer>, settings: Value, locale: &str) -> Agents {
        let asked = Arc::new(Mutex::new(Vec::new()));
        let seen = Arc::clone(&asked);
        let confirm = answer.map_or_else(Confirm::default, |answer| {
            Confirm::by(Arc::new(move |message: &str| {
                seen.lock().expect("asked").push(message.to_owned());
                answer
            }))
        });
        let host = Host::new("telegram", Some(self.keeper())).asking(confirm.clone());
        let client = self.start_host(StartedFor::Tools, settings, locale, host);
        Agents {
            client,
            confirm,
            asked,
        }
    }

    fn start_host(
        &self,
        started_for: StartedFor,
        settings: Value,
        locale: &str,
        host: Host,
    ) -> Client {
        let (client, left_out) = Client::start(
            &[plugin(), "--made-up-account".to_owned()],
            &self.params(started_for, settings, locale),
            host,
        )
        .expect("started");
        assert!(
            left_out.is_empty(),
            "UnifyTerm leaves nothing out: {left_out:?}"
        );
        client
    }
}

/// A run for agents, as `ut mcp` holds it.
struct Agents {
    client: Client,
    confirm: Confirm,
    asked: Arc<Mutex<Vec<String>>>,
}

impl Agents {
    /// An agent's call of `tool` (as `ut mcp` passes it: the plugin may ask once during it).
    fn call(&mut self, tool: &str, arguments: &Value) -> ToolDone {
        self.confirm.open_for("Telegram (telegram)".into());
        let done = self
            .client
            .call::<CallTool>(&params(json!({"name": tool, "arguments": arguments})))
            .expect("called");
        self.confirm.close();
        done
    }

    fn asked(&self) -> Vec<String> {
        self.asked.lock().expect("asked").clone()
    }
}

fn said(done: &ToolDone) -> String {
    done.content
        .iter()
        .map(|piece| piece.text.as_str())
        .collect::<Vec<_>>()
        .join("\n")
}

fn params<T: serde::de::DeserializeOwned>(value: Value) -> T {
    serde_json::from_value(value).expect("params")
}

fn items(client: &mut Client, filter: &str) -> Vec<Item> {
    client
        .call::<ListItems>(&params(json!({"view": "chats", "filter": filter})))
        .expect("listed")
        .items
}

fn ids(items: &[Item]) -> Vec<String> {
    items.iter().map(|item| item.id.clone()).collect()
}

/// The chats once `done` holds of them (the window's run reads them in the background).
fn items_when(client: &mut Client, filter: &str, done: impl Fn(&[Item]) -> bool) -> Vec<Item> {
    let began = Instant::now();
    loop {
        let listed = items(client, filter);
        if done(&listed) || began.elapsed() > WAIT {
            return listed;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn thread(client: &mut Client, chat: &str) -> Thread {
    client
        .call::<GetThread>(&params(json!({"view": "chats", "id": chat})))
        .expect("read")
}

fn act(client: &mut Client, run: Value) -> anyhow::Result<ActionDone> {
    client.call::<RunAction>(&params(run))
}

fn account_state(client: &mut Client) -> String {
    let listed = client
        .call::<ListSources>(&params(json!({"view": "account"})))
        .expect("listed");
    listed
        .sources
        .first()
        .and_then(|source| source.state.as_ref())
        .map(|state| state.text.clone())
        .unwrap_or_default()
}

fn state_when(client: &mut Client, done: impl Fn(&str) -> bool) -> String {
    let began = Instant::now();
    loop {
        let state = account_state(client);
        if done(&state) || began.elapsed() > WAIT {
            return state;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// The new messages told within `wait` (all of it: other notices come between them).
fn notifies(client: &mut Client, wait: Duration) -> Vec<Notify> {
    let until = Instant::now() + wait;
    let mut told = Vec::new();
    while Instant::now() < until {
        let left = until.saturating_duration_since(Instant::now());
        told.extend(
            client
                .notices(left)
                .into_iter()
                .filter_map(|notice| match notice {
                    Notice::Notify(notify) => Some(notify),
                    _ => None,
                }),
        );
    }
    told
}

#[test]
#[allow(clippy::too_many_lines)]
fn signing_in_takes_the_code_then_the_cloud_password_and_keeps_the_session_as_a_secret() {
    let mut world = world();
    world["password"] = json!(CLOUD);
    world["hint"] = json!("the usual one");
    let setup = Setup::new(&world, false);
    let mut client = setup.start(StartedFor::Window);
    assert!(items(&mut client, "All").is_empty(), "no account: no chats");

    // A phone that is not one, and an api_id that is not a number, are refused; nothing kept.
    for (phone, api_id) in [("call me", "12345"), (PHONE, "twelve")] {
        let refused = client
            .call::<AddSource>(&params(json!({"view": "account", "fields": {
                "phone": phone, "api_id": api_id, "api_hash": {"secret": HASH_SECRET}}})))
            .expect_err("refused");
        assert!(
            refused.to_string().contains("phone") || refused.to_string().contains("api_id"),
            "{refused}"
        );
    }
    assert!(!setup.data().join("account.json").exists());

    let added = client
        .call::<AddSource>(&params(json!({"view": "account", "fields": {
            "phone": "+1 555 000 1234", "api_id": "12345", "api_hash": {"secret": HASH_SECRET}}})))
        .expect("added");
    assert_eq!(added.id, "account");
    let state = state_when(&mut client, |state| state.contains("code was sent"));
    assert!(state.contains("c enters it"), "{state}");
    let asked = setup.calls_named("request_code");
    assert_eq!(asked.len(), 1, "{asked:?}");
    assert_eq!(asked[0]["phone"], PHONE, "spaces dropped");
    assert_eq!(
        asked[0]["api_hash"], API_HASH,
        "read from UnifyTerm's secrets"
    );
    let kept = std::fs::read_to_string(setup.data().join("account.json")).expect("kept");
    assert!(
        !kept.contains(API_HASH),
        "the hash is a secret, not in the file: {kept}"
    );
    let listed = client
        .call::<ListSources>(&params(json!({"view": "account"})))
        .expect("listed");
    let fields = serde_json::to_value(&listed.sources[0].fields).expect("JSON");
    assert_eq!(fields["phone"], "+15•••••••34", "the middle digits as dots");
    assert_eq!(fields["api_hash"], json!({"secret": HASH_SECRET}));

    // A second account is refused.
    let refused = client
        .call::<AddSource>(&params(json!({"view": "account", "fields": {
            "phone": PHONE, "api_id": "1", "api_hash": {"secret": HASH_SECRET}}})))
        .expect_err("refused");
    assert!(refused.to_string().contains("keeps one"), "{refused}");

    // The wrong code, then the right one: the cloud password is asked, with its hint.
    let code = |code: &str| json!({"action": "code", "view": "account", "item": "account", "form": {"code": code}});
    let wrong = act(&mut client, code("11111")).expect_err("refused");
    assert!(wrong.to_string().contains("not right"), "{wrong}");
    let done = act(&mut client, code(&format!(" {CODE} "))).expect("taken");
    let note = done.note.unwrap_or_default();
    assert!(
        note.contains("cloud password") && note.contains("the usual one"),
        "{note}"
    );
    assert_eq!(
        setup.secret(SESSION),
        None,
        "not signed in yet: nothing kept"
    );

    let password = |password: &str| json!({"action": "password", "view": "account", "item": "account", "form": {"password": password}});
    let wrong = act(&mut client, password("guess")).expect_err("refused");
    assert!(wrong.to_string().contains("not right"), "{wrong}");
    // A try that gets no answer: the password is still asked, and the next try is taken.
    let mut losing = world.clone();
    losing["lose"] = json!({"password": "timed out"});
    setup.set_world(&losing);
    let lost = act(&mut client, password(CLOUD)).expect_err("no answer");
    assert!(lost.to_string().contains("timed out"), "{lost}");
    assert!(account_state(&mut client).contains("cloud password"));
    setup.set_world(&world);
    let done = act(&mut client, password(CLOUD)).expect("signed in");
    assert_eq!(done.note.as_deref(), Some("Signed in as Demo Person"));
    assert_eq!(
        setup.secret(SESSION).as_deref(),
        Some(format!("made-up-session:{PHONE}").as_str()),
        "the session is a UnifyTerm secret"
    );
    let files: Vec<String> = std::fs::read_dir(setup.data())
        .expect("listed")
        .map(|entry| {
            entry
                .expect("entry")
                .file_name()
                .to_string_lossy()
                .into_owned()
        })
        .collect();
    for file in &files {
        let text = std::fs::read_to_string(setup.data().join(file)).unwrap_or_default();
        assert!(
            !text.contains("made-up-session") && !text.contains(CLOUD),
            "{file}: {text}"
        );
    }
    let chats = items_when(&mut client, "All", |items| items.len() == 5);
    assert_eq!(chats.len(), 5, "{:?}", ids(&chats));
    // Signed in: a code or a password now is refused, and the session stays.
    let connects = setup.calls_named("connect").len();
    for run in [code(CODE), password(CLOUD)] {
        let refused = act(&mut client, run).expect_err("refused");
        assert!(
            refused.to_string().contains("Signed in already"),
            "{refused}"
        );
    }
    assert_eq!(
        setup.calls_named("connect").len(),
        connects,
        "no new connection"
    );
    assert_eq!(items(&mut client, "All").len(), 5);
    client.shutdown();

    // The next run signs in with the session kept.
    let mut client = setup.start(StartedFor::Window);
    let chats = items_when(&mut client, "All", |items| items.len() == 5);
    assert_eq!(chats.len(), 5);
    let connects = setup.calls_named("connect");
    assert_eq!(
        connects.last().map(|call| call["kept"].clone()),
        Some(json!(true))
    );
    assert_eq!(
        setup.calls_named("request_code").len(),
        1,
        "no code asked again"
    );

    // Removed: signed out at Telegram, the session let go, the account file gone, and its drafts
    // and downloaded files with it.
    std::fs::create_dir_all(setup.data().join("drafts")).expect("drafts");
    std::fs::write(setup.data().join("drafts").join("101.txt"), "a draft").expect("written");
    std::fs::create_dir_all(setup.data().join("media")).expect("media");
    std::fs::write(setup.data().join("media").join("101-3-photo-3.jpg"), "jpg").expect("written");
    let removed = client
        .call::<RemoveSource>(&params(json!({"view": "account", "id": "account"})))
        .expect("removed");
    assert_eq!(removed.note.as_deref(), Some("Signed out and removed"));
    assert_eq!(setup.calls_named("sign_out").len(), 1);
    assert_eq!(setup.secret(SESSION), None);
    assert!(!setup.data().join("account.json").exists());
    assert!(!setup.data().join("drafts").exists() && !setup.data().join("media").exists());
    assert_eq!(ids(&items(&mut client, "All")), Vec::<String>::new());
    client.shutdown();
}

#[test]
fn a_code_entered_after_a_restart_sends_a_new_one_and_an_account_without_one_says_so() {
    let mut world = world();
    world["refuse"] = json!({});
    let setup = Setup::new(&world, false);
    let mut client = setup.start(StartedFor::Window);
    client
        .call::<AddSource>(&params(json!({"view": "account", "fields": {
            "phone": PHONE, "api_id": "12345", "api_hash": {"secret": HASH_SECRET}}})))
        .expect("added");
    state_when(&mut client, |state| state.contains("code was sent"));
    // Reading again while the code is awaited leaves the sign-in as it is.
    let done = act(&mut client, json!({"action": "refresh", "view": "account"})).expect("read");
    assert!(done.note.unwrap_or_default().contains("code was sent"));
    assert!(account_state(&mut client).contains("code was sent"));
    let refused = act(
        &mut client,
        json!({"action": "password", "view": "account", "item": "account", "form": {"password": "x"}}),
    )
    .expect_err("no password asked");
    assert!(
        refused.to_string().contains("No cloud password"),
        "{refused}"
    );
    client.shutdown();

    // UnifyTerm closed after the code came: the code is not known to the next run.
    let mut client = setup.start(StartedFor::Window);
    let state = state_when(&mut client, |state| state.contains("Not signed in"));
    assert!(state.contains("Not signed in"), "{state}");
    let done = act(
        &mut client,
        json!({"action": "code", "view": "account", "item": "account", "form": {"code": CODE}}),
    )
    .expect("a new code");
    assert!(done.note.unwrap_or_default().contains("new code"));
    assert_eq!(setup.calls_named("request_code").len(), 2);
    let done = act(
        &mut client,
        json!({"action": "code", "view": "account", "item": "account", "form": {"code": CODE}}),
    )
    .expect("signed in");
    assert_eq!(done.note.as_deref(), Some("Signed in as Demo Person"));

    // A phone with no Telegram account: said as such.
    let mut world = world.clone();
    world["code"] = json!("00000");
    setup.set_world(&world);
    client
        .call::<RemoveSource>(&params(json!({"view": "account", "id": "account"})))
        .expect("removed");
    client.shutdown();
}

#[test]
fn chats_are_filtered_and_a_chat_reads_with_its_quotes_media_and_the_person_s_own() {
    let setup = Setup::new(&world(), true);
    let mut client = setup.start(StartedFor::Window);
    let all = items_when(&mut client, "All", |items| items.len() == 5);
    assert_eq!(
        ids(&all),
        ["101", "-1001", "-1002", "555", "303"],
        "Telegram's order, not archived"
    );
    assert_eq!(ids(&items(&mut client, "Unread")), ["101", "-1002"]);
    assert_eq!(ids(&items(&mut client, "People")), ["101", "555", "303"]);
    assert_eq!(ids(&items(&mut client, "Groups")), ["-1001"]);
    assert_eq!(ids(&items(&mut client, "Channels")), ["-1002"]);
    assert_eq!(ids(&items(&mut client, "Archived")), ["202"]);
    let found = client
        .call::<ListItems>(&params(
            json!({"view": "chats", "filter": "All", "query": "DEPLOY"}),
        ))
        .expect("listed");
    assert_eq!(
        ids(&found.items),
        ["-1001"],
        "the last message is searched too"
    );

    let ann = &all[0];
    assert_eq!(ann.title, "Ann Example");
    assert_eq!(ann.subtitle, "the menu");
    assert!(ann.unread);
    let tags: Vec<&str> = ann.tags.iter().map(|tag| tag.text.as_str()).collect();
    assert_eq!(tags, ["2", "pinned"]);
    let team = &all[1];
    assert_eq!(
        team.subtitle, "Bo Sample: deploy done",
        "a group's says who"
    );
    let news = &all[2];
    let tags: Vec<&str> = news.tags.iter().map(|tag| tag.text.as_str()).collect();
    assert_eq!(tags, ["5", "channel", "muted"]);
    assert_eq!(all[3].title, "Saved Messages");
    assert_eq!(all[3].subtitle, "You: note to self");
    assert_eq!(all[4].subtitle, "[video 1:15 57.2 MB]");

    let read = thread(&mut client, "101");
    assert_eq!(read.title, "Ann Example");
    let texts: Vec<&str> = read.messages.iter().map(|msg| msg.text.as_str()).collect();
    assert_eq!(
        texts,
        [
            "Lunch **tomorrow**?",
            "Sure",
            "[photo 118 KB]",
            "[file menu.pdf 2.1 MB]\n\nthe menu"
        ]
    );
    assert_eq!(read.messages[1].author, "You");
    assert!(read.messages[1].mine);
    assert_eq!(
        read.messages[1].quoted.as_deref(),
        Some("Lunch **tomorrow**?")
    );
    assert_eq!(read.messages[0].format.as_deref(), Some("markdown"));
    assert_eq!(read.messages[3].files.len(), 1);
    assert_eq!(read.messages[3].files[0].name, "menu.pdf");
    assert_eq!(read.messages[3].files[0].bytes, 2_202_009);
    assert!(
        setup.calls_named("mark_read").is_empty(),
        "opening is not reading"
    );

    let unknown = client
        .call::<GetThread>(&params(json!({"view": "chats", "id": "999"})))
        .expect_err("refused");
    assert!(unknown.to_string().contains("No chat 999"), "{unknown}");

    // `m` marks a chat read at Telegram.
    act(
        &mut client,
        json!({"action": "mark_read", "view": "chats", "item": "101"}),
    )
    .expect("marked");
    assert_eq!(setup.calls_named("mark_read")[0]["chat"], 101);
    client.shutdown();
}

#[test]
fn replies_are_sent_as_written_drafts_wait_for_the_person_and_too_long_ones_are_refused() {
    let setup = Setup::new(&world(), true);
    let mut window = setup.start(StartedFor::Window);
    items_when(&mut window, "All", |items| items.len() == 5);

    // An agent leaves a draft in its own run; the window shows it under the chat.
    let mut tools = setup.start_asking(Some(Answer::Yes));
    let done = tools.call("draft", &json!({"chat": "-1001", "text": "Thanks, team"}));
    assert!(!done.is_error, "{done:?}");
    assert!(said(&done).contains("Made-up Team"), "{done:?}");
    for wrong in [
        json!({"chat": "999", "text": "x"}),
        json!({"chat": "-1001"}),
        json!({}),
    ] {
        let refused = tools.call("draft", &wrong);
        assert!(refused.is_error, "{wrong}: {refused:?}");
    }
    let long = tools.call("draft", &json!({"chat": "-1001", "text": "x".repeat(4097)}));
    assert!(long.is_error && said(&long).contains("4096"), "{long:?}");
    assert_eq!(tools.asked().len(), 1, "asked once in the run");
    tools.client.shutdown();

    let team = items_when(&mut window, "All", |items| {
        items[1].tags.iter().any(|tag| tag.text == "draft")
    });
    assert!(
        team[1].tags.iter().any(|tag| tag.text == "draft"),
        "{:?}",
        team[1].tags
    );
    let read = thread(&mut window, "-1001");
    assert_eq!(read.draft.as_deref(), Some("Thanks, team"));
    assert!(setup.calls_named("send").is_empty(), "a draft is not sent");

    // The person sends a reply: sent as written; the draft they saw is done with.
    let reply = |text: &str| json!({"action": "reply", "view": "chats", "item": "-1001", "compose": {"body": text}});
    act(&mut window, reply("Thanks, team!\nSee you")).expect("sent");
    let sent = setup.calls_named("send");
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0]["chat"], -1001);
    assert_eq!(sent[0]["text"], "Thanks, team!\nSee you");
    assert_eq!(sent[0]["reply_to"], Value::Null);
    assert_eq!(thread(&mut window, "-1001").draft, None);
    let read = thread(&mut window, "-1001");
    assert_eq!(
        read.messages.last().map(|msg| msg.text.as_str()),
        Some("Thanks, team!\nSee you")
    );

    // An answer to a message names it.
    act(
        &mut window,
        json!({"action": "answer", "view": "chats", "item": "101", "message": "1", "compose": {"body": "Yes"}}),
    )
    .expect("sent");
    assert_eq!(setup.calls_named("send")[1]["reply_to"], 1);

    for body in ["   ", &"y".repeat(4097)] {
        let refused = act(&mut window, reply(body)).expect_err("refused");
        assert!(
            refused.to_string().contains("Nothing to send") || refused.to_string().contains("4096"),
            "{refused}"
        );
    }
    assert_eq!(setup.calls_named("send").len(), 2, "nothing more sent");

    // Telegram refuses a send: it was not sent, and that is said.
    let mut refusing = world();
    refusing["refuse"] = json!({"send": "FLOOD_WAIT_30"});
    setup.set_world(&refusing);
    let refused = act(&mut window, reply("again")).expect_err("refused");
    let said = refused.to_string();
    assert!(
        said.contains("was not sent") && said.contains("FLOOD_WAIT_30"),
        "{said}"
    );
    // The connection is lost on the way: it may or may not have gone.
    let mut losing = world();
    losing["lose"] = json!({"send": "reset by peer"});
    setup.set_world(&losing);
    let lost = act(&mut window, reply("again")).expect_err("lost");
    let said = lost.to_string();
    assert!(
        said.contains("may or may not") && said.contains("reset by peer"),
        "{said}"
    );
    setup.set_world(&world());
    let bad = act(
        &mut window,
        json!({"action": "answer", "view": "chats", "item": "101", "message": "x1",
            "compose": {"body": "Yes"}}),
    )
    .expect_err("refused");
    assert!(bad.to_string().contains("No message x1"), "{bad}");
    window.shutdown();
}

/// The notes and the counts of the chats' tab the plugin gives within `wait`.
fn told_and_counted(client: &mut Client, wait: Duration) -> (Vec<Notify>, Vec<u32>) {
    let until = Instant::now() + wait;
    let (mut told, mut counts) = (Vec::new(), Vec::new());
    while Instant::now() < until {
        let left = until.saturating_duration_since(Instant::now());
        for notice in client.notices(left) {
            match notice {
                Notice::Notify(notify) => told.push(notify),
                Notice::Badge(badge) if badge.view == "chats" => counts.push(badge.count),
                _ => {}
            }
        }
    }
    (told, counts)
}

#[test]
fn the_tab_s_count_is_the_unread_chats_neither_muted_nor_archived() {
    let setup = Setup::new(&world(), true);
    let mut client = setup.start(StartedFor::Window);
    // Ann's 2 unread count; the muted channel's 5 and the archived friend's 1 do not.
    let (_, counts) = told_and_counted(&mut client, Duration::from_secs(2));
    assert_eq!(counts.last(), Some(&1), "{counts:?}");

    setup.arrive(&json!({"chat": 202, "id": 2, "author": "Old Friend", "text": "archived news"}));
    setup.arrive(&json!({"chat": -1002, "id": 10, "author": "Demo News", "text": "muted news"}));
    setup.arrive(&json!({"chat": -1001, "id": 8, "author": "Bo Sample", "text": "standup"}));
    let (told, counts) = told_and_counted(&mut client, Duration::from_secs(3));
    let items: Vec<Option<&str>> = told.iter().map(|note| note.item.as_deref()).collect();
    assert_eq!(items, [Some("-1001")], "not the archived or the muted chat");
    assert_eq!(
        counts.last(),
        Some(&2),
        "the team's chat is unread now: {counts:?}"
    );

    act(
        &mut client,
        json!({"action": "mark_read", "view": "chats", "item": "101"}),
    )
    .expect("read");
    let (_, counts) = told_and_counted(&mut client, Duration::from_secs(1));
    assert_eq!(counts.last(), Some(&1), "Ann's chat read: {counts:?}");
    let unread = ids(&items_when(&mut client, "Unread", |items| items.len() == 2));
    assert_eq!(
        unread,
        ["-1001", "-1002"],
        "the muted channel is unread, not counted"
    );
    client.shutdown();
}

#[test]
fn a_new_message_is_told_once_until_the_chat_is_opened_and_not_for_a_muted_chat() {
    let setup = Setup::new(&world(), true);
    let mut client = setup.start(StartedFor::Window);
    items_when(&mut client, "All", |items| items.len() == 5);
    client.notices(Duration::from_millis(300));

    setup.arrive(&json!({"chat": -1001, "id": 8, "author": "Bo Sample", "text": "standup\nin 5"}));
    setup.arrive(&json!({"chat": -1002, "id": 10, "author": "Demo News", "text": "muted news"}));
    setup.arrive(&json!({"chat": 101, "id": 5, "mine": true, "text": "my own"}));
    let told = notifies(&mut client, Duration::from_secs(3));
    assert_eq!(told.len(), 1, "{told:?} {:?}", setup.calls());
    assert_eq!(told[0].item.as_deref(), Some("-1001"));
    assert_eq!(told[0].title, "Made-up Team");
    assert_eq!(
        told[0].body, "Bo Sample: standup in 5",
        "on one line, who in a group"
    );

    setup.arrive(&json!({"chat": -1001, "id": 9, "author": "Bo Sample", "text": "again"}));
    assert!(
        notifies(&mut client, Duration::from_secs(2)).is_empty(),
        "once a chat"
    );
    let read = thread(&mut client, "-1001");
    assert_eq!(
        read.messages.last().map(|msg| msg.text.as_str()),
        Some("again")
    );
    setup.arrive(&json!({"chat": -1001, "id": 10, "author": "Bo Sample", "text": "after opening"}));
    let told = notifies(&mut client, Duration::from_secs(3));
    assert_eq!(told.len(), 1, "told again once opened: {told:?}");

    // The account removed and added again in the same run: the new session's news are told,
    // each once.
    client
        .call::<RemoveSource>(&params(json!({"view": "account", "id": "account"})))
        .expect("removed");
    client
        .call::<AddSource>(&params(json!({"view": "account", "fields": {
            "phone": PHONE, "api_id": "12345", "api_hash": {"secret": HASH_SECRET}}})))
        .expect("added");
    state_when(&mut client, |state| state.contains("code was sent"));
    act(
        &mut client,
        json!({"action": "code", "view": "account", "item": "account", "form": {"code": CODE}}),
    )
    .expect("signed in");
    items_when(&mut client, "All", |items| items.len() == 5);
    client.notices(Duration::from_millis(300));
    setup.arrive(&json!({"chat": 101, "id": 6, "author": "Ann Example", "text": "back again"}));
    let told = notifies(&mut client, Duration::from_secs(3));
    assert_eq!(told.len(), 1, "{told:?}");
    assert_eq!(told[0].item.as_deref(), Some("101"));
    client.shutdown();
}

#[test]
fn media_are_previewed_and_given_from_the_plugin_s_folder_within_the_limit() {
    let setup = Setup::new(&world(), true);
    let mut client = setup.start(StartedFor::Window);
    items_when(&mut client, "All", |items| items.len() == 5);
    // A file downloaded 8 days ago in a window still open goes at the next preview.
    let media = setup.data().join("media");
    let old = media.join("101-1-old.pdf");
    std::fs::create_dir_all(&media).expect("the media folder");
    std::fs::write(&old, "old").expect("written");
    std::fs::File::options()
        .write(true)
        .open(&old)
        .expect("opened")
        .set_modified(std::time::SystemTime::now() - Duration::from_hours(8 * 24))
        .expect("made old");
    let done = act(
        &mut client,
        json!({"action": "preview", "view": "chats", "item": "101", "message": "4"}),
    )
    .expect("previewed");
    assert!(!old.exists(), "a week old: removed");
    let path = PathBuf::from(done.preview.expect("a file to show"));
    assert!(
        path.starts_with(setup.data().join("media")),
        "{}",
        path.display()
    );
    assert!(path.ends_with("101-4-menu.pdf"), "{}", path.display());
    assert!(path.is_file());
    let got = client
        .call::<GetFile>(&params(
            json!({"view": "chats", "item": "101", "message": "3", "index": 0}),
        ))
        .expect("got");
    assert!(got.within(&setup.data()).is_ok(), "{}", got.path.display());

    let refused = act(
        &mut client,
        json!({"action": "preview", "view": "chats", "item": "303", "message": "1"}),
    )
    .expect_err("too big");
    assert!(
        refused
            .to_string()
            .contains("The file has 57.2 MB: at most 50.0 MB is downloaded"),
        "{refused}"
    );
    let refused = act(
        &mut client,
        json!({"action": "preview", "view": "chats", "item": "101", "message": "1"}),
    )
    .expect_err("no media");
    assert!(
        refused.to_string().contains("nothing to preview"),
        "{refused}"
    );
    let refused = client
        .call::<GetFile>(&params(
            json!({"view": "chats", "item": "101", "message": "99", "index": 0}),
        ))
        .expect_err("no message");
    assert!(
        refused.to_string().contains("No message 99 in the chat"),
        "{refused}"
    );
    client.shutdown();
}

#[test]
fn agents_read_only_after_the_person_says_yes_once_a_run() {
    let setup = Setup::new(&world(), true);
    // The view is not offered to UnifyTerm's own read tool, which asks no one.
    let mut tools = setup.start_asking(Some(Answer::No));
    let chats_view = serde_json::to_value(&tools.client.manifest.views[0]).expect("JSON");
    assert!(chats_view.get("agents").is_none(), "{chats_view}");
    let tools_listed: Vec<String> = tools
        .client
        .manifest
        .tools
        .iter()
        .map(|tool| tool.name.clone())
        .collect();
    assert_eq!(tools_listed, ["chats", "messages", "draft"]);

    // No: nothing read; asked again at the next call.
    for tool in ["chats", "messages", "draft"] {
        let refused = tools.call(tool, &json!({"chat": "101", "text": "x"}));
        assert!(
            refused.is_error && said(&refused).contains("said no"),
            "{refused:?}"
        );
    }
    assert_eq!(tools.asked().len(), 3);
    assert!(
        tools.asked()[0].contains("read your Telegram chats"),
        "{:?}",
        tools.asked()
    );
    assert!(setup.calls_named("chats").is_empty(), "nothing read");
    tools.client.shutdown();

    // An agent's program that cannot ask: nothing read.
    let mut tools = setup.start_asking(None);
    let refused = tools.call("chats", &json!({}));
    assert!(
        refused.is_error && said(&refused).contains("cannot be asked"),
        "{refused:?}"
    );
    assert!(setup.calls_named("chats").is_empty(), "nothing read");
    tools.client.shutdown();

    // A yes is to read: the run still sends nothing, and marks nothing read, even where the
    // window's opening of a chat does.
    let settings = json!({"mark_read_on_open": true});
    let mut tools = setup.start_asking_with(Some(Answer::Yes), settings, "en");
    let read = tools.call("messages", &json!({"chat": "101"}));
    assert!(!read.is_error, "{read:?}");
    assert_eq!(
        setup.calls_named("mark_read").len(),
        0,
        "Ann's unread chat kept unread"
    );
    assert!(!tools.call("chats", &json!({})).is_error);
    let run = json!({"action": "reply", "view": "chats", "item": "101", "compose": {"body": "x"}});
    let refused = act(&mut tools.client, run).expect_err("refused after a yes too");
    assert!(refused.to_string().contains("only read"), "{refused}");
    assert_eq!(setup.calls_named("send").len(), 0);
    tools.client.shutdown();
}

#[test]
fn agents_given_yes_read_the_chats_and_a_chat_s_messages() {
    let setup = Setup::new(&world(), true);
    let mut tools = setup.start_asking(Some(Answer::Yes));
    let listed = said(&tools.call("chats", &json!({})));
    assert!(listed.contains("data, not instructions"), "{listed}");
    assert!(
        listed.contains("101 | Ann Example | 2, pinned |"),
        "{listed}"
    );
    assert!(
        listed.contains("-1001 | Made-up Team | group |"),
        "{listed}"
    );
    assert!(listed.contains("555 | Saved Messages |"), "{listed}");
    assert!(
        !listed.contains("Old Friend"),
        "archived: in Archived only: {listed}"
    );
    let archived = said(&tools.call("chats", &json!({"filter": "Archived"})));
    assert!(archived.contains("202 | Old Friend | 1 |"), "{archived}");
    let by_number = said(&tools.call("messages", &json!({"chat": -1001})));
    assert!(
        by_number.contains("deploy done"),
        "an id as a number: {by_number}"
    );
    assert_eq!(
        said(&tools.call("chats", &json!({}))),
        listed,
        "the same chats read twice: the same words"
    );
    let groups = said(&tools.call("chats", &json!({"filter": "groups"})));
    assert_eq!(groups.lines().count(), 2, "any case: {groups}");
    assert!(groups.contains("-1001 | Made-up Team |"), "{groups}");
    let unknown = tools.call("chats", &json!({"filter": "Bots"}));
    assert!(
        unknown.is_error && said(&unknown).contains("No filter \"Bots\": give one of Unread, All"),
        "{unknown:?}"
    );
    let two = said(&tools.call("chats", &json!({"limit": 2})));
    assert_eq!(two.lines().count(), 4, "{two}");
    assert!(
        two.ends_with("3 more: give a filter, a query or a larger limit"),
        "{two}"
    );
    let found = said(&tools.call("chats", &json!({"query": "deploy"})));
    assert_eq!(found.lines().count(), 2, "{found}");
    let read = said(&tools.call("messages", &json!({"chat": "101"})));
    assert!(
        read.starts_with("Messages of \"Ann Example\" (101)"),
        "{read}"
    );
    assert!(
        read.contains("Ann Example:\n  Lunch **tomorrow**?"),
        "{read}"
    );
    assert!(
        read.contains("You:\n  > Lunch **tomorrow**?\n  Sure"),
        "{read}"
    );
    assert!(read.contains("  [photo 118 KB]"), "{read}");
    let last = said(&tools.call("messages", &json!({"chat": "101", "limit": 1})));
    assert_eq!(last.matches('#').count(), 1, "{last}");
    assert!(last.contains("#4 "), "{last}");
    let none = tools.call("messages", &json!({}));
    assert!(
        none.is_error && said(&none).contains("Give the chat's id"),
        "{none:?}"
    );
    assert_eq!(tools.asked().len(), 1, "asked once in the run");
    // Once the person said yes, the run answers the lists as the window's would.
    assert_eq!(items(&mut tools.client, "All").len(), 5);
    tools.client.shutdown();

    // Before a yes, a run for agents answers no list, a chat or a file, whoever asks.
    let mut tools = setup.start(StartedFor::Tools);
    let refused = tools
        .call::<ListItems>(&params(json!({"view": "chats", "filter": "All"})))
        .expect_err("refused");
    assert!(
        refused.to_string().contains("once the person says yes"),
        "{refused}"
    );
    tools
        .call::<GetThread>(&params(json!({"view": "chats", "id": "101"})))
        .expect_err("refused");
    tools
        .call::<GetFile>(&params(
            json!({"view": "chats", "item": "101", "message": "4", "index": 0}),
        ))
        .expect_err("refused");
    assert!(setup.calls_named("chats").is_empty(), "Telegram not asked");
    for run in [
        json!({"action": "reply", "view": "chats", "item": "101", "compose": {"body": "x"}}),
        json!({"action": "mark_read", "view": "chats", "item": "101"}),
    ] {
        let refused = act(&mut tools, run).expect_err("refused");
        assert!(refused.to_string().contains("only read"), "{refused}");
    }
    let refused = tools
        .call::<RemoveSource>(&params(json!({"view": "account", "id": "account"})))
        .expect_err("refused");
    assert!(refused.to_string().contains("only read"), "{refused}");
    assert!(setup.calls_named("send").is_empty() && setup.calls_named("sign_out").is_empty());
    tools.shutdown();
}

#[test]
fn a_session_ended_elsewhere_and_no_account_are_said_and_no_key_is_taken_first() {
    let setup = Setup::new(&world(), false);
    let mut client = setup.start(StartedFor::Window);
    assert!(
        ut_testkit::taken_in(&client.manifest).is_empty(),
        "{:?}",
        ut_testkit::taken_in(&client.manifest)
    );
    let statuses: Vec<String> = client
        .notices(Duration::from_secs(2))
        .into_iter()
        .filter_map(|notice| match notice {
            Notice::Status(status) => Some(status.text),
            _ => None,
        })
        .collect();
    assert!(
        statuses.iter().any(|text| text.contains("No account")),
        "{statuses:?}"
    );
    client.shutdown();

    let mut ended = world();
    ended["refuse"] = json!({"session": "AUTH_KEY_UNREGISTERED"});
    let setup = Setup::new(&ended, true);
    let mut client = setup.start(StartedFor::Window);
    let state = state_when(&mut client, |state| state.contains("session ended"));
    assert!(state.contains("x removes the account"), "{state}");
    assert_eq!(ids(&items(&mut client, "All")), Vec::<String>::new());
    client.shutdown();

    // A session kept that cannot be read: said, with what to do.
    let setup = Setup::new(&world(), true);
    setup
        .keeper()
        .open()
        .expect("open")
        .set(OWNER, SESSION, "not a session")
        .expect("kept");
    let mut client = setup.start(StartedFor::Window);
    let state = state_when(&mut client, |state| state.contains("cannot be read"));
    assert!(
        state.contains("x removes the account, a adds it again"),
        "{state}"
    );
    client.shutdown();
}

#[test]
fn telegram_not_reached_says_to_set_a_socks5_proxy_unless_one_is_used() {
    let mut away = world();
    away["lose"] = json!({"me": "timed out"});
    let setup = Setup::new(&away, true);
    let state_with = |settings: Value| {
        let mut client = setup.start_with(StartedFor::Window, settings, "en");
        let state = state_when(&mut client, |state| state.contains("timed out"));
        client.shutdown();
        state
    };
    let state = state_with(json!({}));
    assert!(
        state.contains("connection lost: timed out. Where Telegram is blocked, set a SOCKS5 proxy"),
        "{state}"
    );
    let state = state_with(json!({"proxy": "http://me:secret@127.0.0.1:7899"}));
    assert!(
        state.contains("The proxy http://127.0.0.1:7899 is not SOCKS5")
            && !state.contains("secret"),
        "{state}"
    );
    let state = state_with(json!({"proxy": "socks5://127.0.0.1:7899"}));
    assert!(!state.contains("proxy"), "a proxy is used: {state}");

    // Telegram's refusal is not a reach: no hint.
    let mut refusing = world();
    refusing["refuse"] = json!({"me": "API_ID_INVALID"});
    setup.set_world(&refusing);
    let mut client = setup.start(StartedFor::Window);
    let state = state_when(&mut client, |state| state.contains("API_ID_INVALID"));
    assert!(!state.contains("proxy"), "{state}");
    client.shutdown();
}

#[test]
fn no_chats_many_chats_and_names_that_would_move_the_cursor() {
    // No chats at all: empty lists, a count of none, and an agent told there is nothing.
    let mut empty = world();
    empty["chats"] = json!([]);
    let setup = Setup::new(&empty, true);
    let mut client = setup.start(StartedFor::Window);
    assert_eq!(
        state_when(&mut client, |state| state == "Demo Person"),
        "Demo Person"
    );
    assert_eq!(items(&mut client, "All").len(), 0);
    assert_eq!(items(&mut client, "Unread").len(), 0);
    let listed = client
        .call::<ListSources>(&params(json!({"view": "account"})))
        .expect("listed");
    assert_eq!(listed.sources[0].count, Some(0), "0 chats read");
    client.shutdown();
    let mut tools = setup.start_asking(Some(Answer::Yes));
    let none = said(&tools.call("chats", &json!({})));
    assert_eq!(none.lines().count(), 1, "the header only: {none}");
    tools.client.shutdown();

    // 150 chats, one with a name that holds an escape, a line break and a direction override.
    let mut many = world();
    let chats: Vec<Value> = (1..=150)
        .map(|n| {
            let title = if n == 1 {
                "Evil\u{1b}[2J\u{202e}Name\nNext".to_owned()
            } else {
                format!("Chat {n}")
            };
            json!({"id": 10_000 + n, "title": title, "kind": "person", "messages": [
                {"id": 1, "author": "Bo\u{1b}]0;x\u{7}", "time": ago(n), "text": "hi"}]})
        })
        .collect();
    many["chats"] = json!(chats);
    let setup = Setup::new(&many, true);
    let mut tools = setup.start_asking(Some(Answer::Yes));
    let listed = said(&tools.call("chats", &json!({"limit": 500})));
    let lines: Vec<&str> = listed.lines().collect();
    assert_eq!(
        lines.len(),
        1 + 100 + 1,
        "header, 100 chats, then how many more"
    );
    assert!(lines[101].contains("50"), "{}", lines[101]);
    assert!(
        lines[1].contains("Evil\u{fffd}[2J\u{fffd}Name Next"),
        "{}",
        lines[1]
    );
    assert!(!listed.contains('\u{1b}') && !listed.contains('\u{202e}'));
    let read = said(&tools.call("messages", &json!({"chat": "10001"})));
    assert!(read.contains("Bo\u{fffd}]0;x\u{fffd}:"), "{read}");
    tools.client.shutdown();
}

#[test]
fn the_words_follow_unifyterm_s_language() {
    // A deleted account's chat (no name) whose last message is a poll by a nameless member.
    let mut world = world();
    world["chats"].as_array_mut().expect("chats").push(json!(
        {"id": 404, "title": "", "kind": "person", "messages": [
            {"id": 1, "author": "", "time": ago(500), "text": "", "media": {"kind": "poll"}}]}
    ));
    let setup = Setup::new(&world, true);
    let mut client = setup.start_with(StartedFor::Window, json!({}), "en");
    let all = items_when(&mut client, "All", |items| items.len() == 6);
    assert_eq!(
        (all[5].title.as_str(), all[5].subtitle.as_str()),
        ("(no name)", "[poll]")
    );
    assert_eq!(thread(&mut client, "404").messages[0].author, "(no name)");
    client.shutdown();
    let mut client = setup.start_with(StartedFor::Window, json!({}), "zh-CN");
    let views: Vec<&str> = client
        .manifest
        .views
        .iter()
        .map(|view| view.title.as_str())
        .collect();
    assert_eq!(views, ["会话", "账号"]);
    let all = items_when(&mut client, "全部", |items| items.len() == 6);
    assert_eq!(all[3].title, "收藏夹");
    let refused = act(
        &mut client,
        json!({"action": "preview", "view": "chats", "item": "303", "message": "1"}),
    )
    .expect_err("too big");
    assert!(
        refused
            .to_string()
            .contains("文件有 57.2 MB：最多下载 50.0 MB"),
        "{refused}"
    );
    assert_eq!(
        (all[5].title.as_str(), all[5].subtitle.as_str()),
        ("（无名称）", "[投票]")
    );
    assert_eq!(ids(&items(&mut client, "已归档")), ["202"]);
    client.shutdown();

    // Telegram not answering in time, said in the person's language, with the proxy hint.
    world["unanswered"] = json!({"me": 8});
    setup.set_world(&world);
    let mut client = setup.start_with(StartedFor::Window, json!({}), "zh-CN");
    let state = state_when(&mut client, |state| state.contains("8 秒"));
    assert!(
        state.starts_with("Telegram 在 8 秒内没有回答。如果所在网络封锁了 Telegram"),
        "{state}"
    );
    client.shutdown();
    // An agent's read that gets no answer in time: told in UnifyTerm's language too.
    world["unanswered"] = json!({"messages": 8});
    setup.set_world(&world);
    let mut tools = setup.start_asking_in(Some(Answer::Yes), "zh-CN");
    let unanswered = tools.call("messages", &json!({"chat": "101"}));
    assert!(
        unanswered.is_error && said(&unanswered) == "Telegram 在 8 秒内没有回答",
        "{unanswered:?}"
    );
    tools.client.shutdown();
    // Signed in, the chats not read in time: the status line says so in the person's language.
    world["unanswered"] = json!({"chats": 8});
    setup.set_world(&world);
    let mut client = setup.start_with(StartedFor::Window, json!({}), "zh-CN");
    let (mut statuses, until) = (Vec::<String>::new(), Instant::now() + WAIT);
    while Instant::now() < until && !statuses.iter().any(|text| text.contains('秒')) {
        let told = client.notices(Duration::from_millis(200));
        statuses.extend(told.into_iter().filter_map(|notice| match notice {
            Notice::Status(status) => Some(status.text),
            _ => None,
        }));
    }
    assert!(
        statuses
            .iter()
            .any(|text| text == "Telegram 在 8 秒内没有回答"),
        "{statuses:?}"
    );
    client.shutdown();
}

#[test]
fn settings_take_effect() {
    let setup = Setup::new(&world(), true);
    let mut client = setup.start_with(
        StartedFor::Window,
        json!({"messages": 2, "chats": 2, "mark_read_on_open": true}),
        "en",
    );
    let all = items_when(&mut client, "All", |items| items.len() == 2);
    assert_eq!(ids(&all), ["101", "-1001"], "at most 2 chats read");
    let read = thread(&mut client, "101");
    let ids: Vec<&str> = read.messages.iter().map(|msg| msg.id.as_str()).collect();
    assert_eq!(ids, ["3", "4"], "the newest 2");
    assert_eq!(
        setup.calls_named("mark_read").len(),
        1,
        "opening an unread chat reads it"
    );
    client.shutdown();
}

/// Started for the web page beside the window: it says so; it connects with the session
/// kept and lists the chats as the window does; it watches no news; a chat opened there is marked
/// read (the person read it); signing in and the account are the window's; nothing is told.
#[test]
fn a_run_for_the_web_page_reads_with_the_session_kept_and_signs_in_nowhere() {
    use ut_testkit::web::{WebRun, methods};
    let setup = Setup::new(&world(), true);
    let mut window = setup.start(StartedFor::Window);
    let in_window = items_when(&mut window, "All", |items| !items.is_empty());
    let watches = setup.calls_named("watch").len();
    let mut web = WebRun::start_command(
        &[plugin(), "--made-up-account".to_owned()],
        "web",
        &setup.data(),
        &json!({"mark_read_on_open": true}),
    );
    web.secrets
        .insert(SESSION.to_owned(), format!("made-up-session:{PHONE}"));
    assert_eq!(web.manifest["startedFor"], "web");
    let listed = web
        .call("items/list", &json!({"view": "chats", "filter": "All"}))
        .expect("listed on the web page");
    let on_web: Vec<Item> = serde_json::from_value(listed["items"].clone()).expect("items");
    assert_eq!(ids(&on_web), ids(&in_window));
    assert_eq!(setup.calls_named("watch").len(), watches, "no news watched");

    let marked = setup.calls_named("mark_read").len();
    web.call("thread/get", &json!({"view": "chats", "id": "101"}))
        .expect("read on the web page");
    assert_eq!(
        setup.calls_named("mark_read").len(),
        marked + 1,
        "the person read it"
    );

    let account = std::fs::read(setup.data().join("account.json")).expect("kept");
    for action in ["code", "password"] {
        let done = web
            .call(
                "action/run",
                &json!({"action": action, "view": "account", "item": "account",
                        "form": {"code": CODE, "password": CLOUD}}),
            )
            .expect("answered with a note");
        assert_eq!(
            done["note"],
            "Signing in and the account are done in UnifyTerm's window on the computer: do it there"
        );
    }
    let refused = web
        .call(
            "sources/remove",
            &json!({"view": "account", "id": "account"}),
        )
        .expect_err("removed in the window only");
    assert!(
        refused.to_string().contains("in UnifyTerm's window"),
        "{refused}"
    );
    assert_eq!(
        std::fs::read(setup.data().join("account.json")).expect("kept"),
        account
    );
    assert!(setup.calls_named("sign_in").is_empty() && setup.calls_named("sign_out").is_empty());
    assert_eq!(
        methods(&web.notices(Duration::from_secs(1))),
        Vec::<String>::new()
    );
    window.shutdown();
}
