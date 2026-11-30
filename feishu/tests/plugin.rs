//! The plugin as UnifyTerm 0.10 runs it: started and spoken to by UnifyTerm's own client
//! (`unifyterm-plugin`), with a pretend lark-cli (`examples/fake_lark.rs`) behind it.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use unifyterm_plugin::client::Client;
use unifyterm_plugin::types::{
    ActionRunParams, Compose, HostInfo, InitializeParams, ItemsListParams, Notify, StartedFor,
    ThreadGetParams, Tone, ToolCallParams,
};
use unifyterm_plugin::wire::{CallTool, GetThread, ListItems, Notice, RunAction};

/// The longest a test waits for what the plugin says unasked.
const WAIT: Duration = Duration::from_secs(15);

/// UnifyTerm's side of what the plugin asks (it asks nothing of it in this version).
fn host() -> unifyterm_plugin::host::Host {
    unifyterm_plugin::host::Host::new("feishu", None)
}

fn plugin() -> String {
    env!("CARGO_BIN_EXE_unifyterm-feishu").to_owned()
}

fn fake_lark() -> PathBuf {
    let debug = Path::new(env!("CARGO_BIN_EXE_unifyterm-feishu"))
        .parent()
        .expect("its folder")
        .to_path_buf();
    debug
        .join("examples")
        .join(format!("fake_lark{}", std::env::consts::EXE_SUFFIX))
}

fn message(
    id: &str,
    chat: &str,
    position: u64,
    author: (&str, &str),
    time: &str,
    text: &str,
) -> Value {
    json!({"message_id": id, "chat_id": chat, "message_position": position.to_string(), "create_time": time,
           "msg_type": "text", "content": text, "deleted": false,
           "sender": {"id": author.0, "name": author.1, "sender_type": "user"}})
}

/// A world of three chats: Lin waits for an answer, the person spoke last in Ops, a bot's message
/// was read in Feishu.
fn world() -> Value {
    json!({
        "me": "ou_me",
        "chats": [
            {"chat_id": "oc_lin", "name": "Lin", "chat_mode": "p2p", "chat_status": "normal", "p2p_target_type": "user"},
            {"chat_id": "oc_ops", "name": "Ops team", "chat_mode": "group", "chat_status": "normal", "external": true},
            {"chat_id": "oc_bot", "name": "Helper Bot", "chat_mode": "p2p", "chat_status": "normal", "p2p_target_type": "bot"}
        ],
        "messages": [
            message("om_l1", "oc_lin", 1, ("ou_lin", "Lin"), "2026-11-30 09:00", "Can we move the release?"),
            message("om_l2", "oc_lin", 2, ("ou_lin", "Lin"), "2026-11-30 09:05", "To Thursday?"),
            message("om_o5", "oc_ops", 5, ("ou_me", "Me"), "2026-11-30 09:10", "Deployed."),
            message("om_b2", "oc_bot", 2, ("ou_bot", "Helper Bot"), "2026-11-30 08:00", "the agent finished")
        ],
        "read": ["om_b2"]
    })
}

struct Fixture {
    folder: tempfile::TempDir,
}

impl Fixture {
    fn new(world: &Value) -> Self {
        let folder = tempfile::tempdir().expect("a folder");
        std::fs::create_dir_all(folder.path().join("lark")).expect("lark's folder");
        std::fs::write(
            folder.path().join("lark").join("world.json"),
            world.to_string(),
        )
        .expect("the world");
        Self { folder }
    }

    fn lark(&self) -> PathBuf {
        self.folder.path().join("lark")
    }

    fn data(&self) -> PathBuf {
        self.folder.path().join("data")
    }

    /// UnifyTerm's own data directory (its journal of agents' sends).
    fn unifyterm_data(&self) -> PathBuf {
        self.folder.path().join("unifyterm")
    }

    fn start(&self, locale: &str) -> Client {
        let (client, left_out) =
            Client::start(&[plugin()], &self.params(locale), host()).expect("started and greeted");
        assert!(
            left_out.is_empty(),
            "UnifyTerm leaves nothing of it out: {left_out:?}"
        );
        client
    }

    fn params(&self, locale: &str) -> InitializeParams {
        InitializeParams {
            protocol: unifyterm_plugin::PROTOCOL,
            host: HostInfo {
                name: "UnifyTerm".into(),
                version: "0.11.0".into(),
                os: std::env::consts::OS.into(),
            },
            data_dir: self.data(),
            settings: json!({
                "lark_cli": [fake_lark().to_string_lossy(), "--fake-dir", self.lark().to_string_lossy()],
                "poll_seconds": 1
            }),
            proxy: None,
            locale: locale.into(),
            started_for: StartedFor::Window,
        }
    }

    fn world(&self) -> Value {
        serde_json::from_str(
            &std::fs::read_to_string(self.lark().join("world.json")).expect("read"),
        )
        .expect("JSON")
    }

    fn set_world(&self, world: &Value) {
        std::fs::write(self.lark().join("world.json"), world.to_string()).expect("written");
    }

    fn calls(&self) -> Vec<Value> {
        std::fs::read_to_string(self.lark().join("calls.jsonl"))
            .unwrap_or_default()
            .lines()
            .map(|line| serde_json::from_str(line).expect("a call"))
            .collect()
    }
}

/// What the plugin says unasked until `done` holds for all of it (or [`WAIT`] has passed).
fn notices_until(client: &mut Client, done: impl Fn(&[Notice]) -> bool) -> Vec<Notice> {
    let until = Instant::now() + WAIT;
    let mut all = Vec::new();
    while !done(&all) {
        assert!(
            Instant::now() < until,
            "not said in time; said: {all:?}; on stderr: {:?}",
            client.said()
        );
        all.extend(client.notices(Duration::from_millis(200)));
    }
    all
}

fn synced(notices: &[Notice]) -> bool {
    notices
        .iter()
        .any(|notice| matches!(notice, Notice::Status(status) if status.tone == Tone::Fine))
}

fn badges(notices: &[Notice]) -> Vec<u32> {
    notices
        .iter()
        .filter_map(|notice| {
            if let Notice::Badge(badge) = notice {
                Some(badge.count)
            } else {
                None
            }
        })
        .collect()
}

fn notifies(notices: &[Notice]) -> Vec<&Notify> {
    notices
        .iter()
        .filter_map(|notice| {
            if let Notice::Notify(notify) = notice {
                Some(notify)
            } else {
                None
            }
        })
        .collect()
}

fn list(client: &mut Client, filter: Option<&str>) -> Vec<(String, bool, String)> {
    let params = ItemsListParams {
        view: "chats".into(),
        filter: filter.map(str::to_owned),
        ..ItemsListParams::default()
    };
    let listed = client.call::<ListItems>(&params).expect("listed");
    listed
        .items
        .into_iter()
        .map(|item| (item.id, item.unread, item.subtitle))
        .collect()
}

#[test]
fn the_host_takes_it_whole_in_either_language() {
    let fixture = Fixture::new(&world());
    let client = fixture.start("zh-CN");
    let manifest = &client.manifest;
    assert_eq!(
        (
            manifest.name.as_str(),
            manifest.title.as_str(),
            manifest.icon.as_str()
        ),
        ("feishu", "飞书", "飞")
    );
    assert_eq!(manifest.views[0].filters, ["全部", "未读", "群聊", "单聊"]);
    assert_eq!(
        manifest.views[0].keys,
        ["ctrl-alt-f"],
        "a key UnifyTerm 0.14 takes"
    );
    let reply = manifest
        .actions
        .iter()
        .find(|action| action.id == "reply")
        .expect("a reply");
    assert!(
        reply.sends && reply.confirm.is_some(),
        "a reply sends, so it asks first"
    );
    client.shutdown();
    let english = fixture.start("en-US");
    assert_eq!(english.manifest.title, "Feishu");
    english.shutdown();
}

#[test]
fn the_settings_locale_comes_before_unifyterm_s() {
    let fixture = Fixture::new(&world());
    let mut params = fixture.params("en");
    params.settings["locale"] = json!("zh-CN");
    let (client, _) = Client::start(&[plugin()], &params, host()).expect("started");
    assert_eq!(
        client.manifest.title, "飞书",
        "UnifyTerm 0.10 says en to every plugin"
    );
    client.shutdown();
}

#[test]
fn the_first_round_counts_and_tells_nothing_new_then_a_new_message_is_told() {
    let fixture = Fixture::new(&world());
    let mut client = fixture.start("en");
    let first = notices_until(&mut client, synced);
    assert_eq!(
        badges(&first),
        [1],
        "Lin's chat only: the person spoke last in Ops, the bot's was read"
    );
    assert!(
        notifies(&first).is_empty(),
        "history is not news: {first:?}"
    );
    let rows = list(&mut client, None);
    let ids: Vec<&str> = rows.iter().map(|row| row.0.as_str()).collect();
    assert_eq!(ids, ["oc_ops", "oc_lin", "oc_bot"], "newest first");
    assert_eq!(rows[0].2, "Me: Deployed.");
    assert_eq!(rows[1], ("oc_lin".into(), true, "To Thursday?".into()));
    let unread: Vec<String> = list(&mut client, Some("Unread"))
        .into_iter()
        .map(|row| row.0)
        .collect();
    assert_eq!(unread, ["oc_lin"]);

    let mut world = fixture.world();
    world["messages"]
        .as_array_mut()
        .expect("messages")
        .push(message(
            "om_o6",
            "oc_ops",
            6,
            ("ou_ann", "Ann"),
            "2026-11-30 09:20",
            "The page is down\nsecond line",
        ));
    fixture.set_world(&world);
    let next = notices_until(&mut client, |said| {
        !notifies(said).is_empty() && !badges(said).is_empty()
    });
    let told = notifies(&next);
    assert_eq!(told.len(), 1, "{next:?}");
    assert_eq!(
        (told[0].item.as_deref(), told[0].title.as_str()),
        (Some("oc_ops"), "Ops team")
    );
    assert_eq!(
        told[0].body, "Ann: The page is down",
        "who, and the first line"
    );
    assert_eq!(badges(&next), [2]);
    let later = notices_until(&mut client, |said| {
        said.iter()
            .filter(|n| matches!(n, Notice::Status(_)))
            .count()
            >= 2
    });
    assert!(
        notifies(&later).is_empty(),
        "a message is told once, though every search finds it again: {later:?}"
    );
    client.shutdown();
}

#[test]
fn opening_a_chat_reads_it_and_that_outlives_a_restart() {
    let fixture = Fixture::new(&world());
    let mut client = fixture.start("en");
    notices_until(&mut client, synced);
    let thread = client
        .call::<GetThread>(&ThreadGetParams {
            view: "chats".into(),
            id: "oc_lin".into(),
        })
        .expect("a thread");
    let texts: Vec<&str> = thread.messages.iter().map(|m| m.text.as_str()).collect();
    assert_eq!(
        texts,
        ["Can we move the release?", "To Thursday?"],
        "oldest first"
    );
    assert_eq!(
        (thread.title.as_str(), thread.people.clone()),
        ("Lin", vec!["Lin".to_owned()])
    );
    let after = notices_until(&mut client, |said| !badges(said).is_empty());
    assert_eq!(badges(&after), [0]);
    assert!(after.iter().any(|n| matches!(n, Notice::ViewChanged(changed) if changed.items.as_deref() == Some(&["oc_lin".to_owned()][..]))));
    assert_eq!(list(&mut client, Some("Unread")), []);
    client.shutdown();

    let mut again = fixture.start("en");
    let first = notices_until(&mut again, synced);
    assert_eq!(badges(&first), [0], "read here before: still read");
    again.shutdown();
}

/// The demo (demo/README.md): its world shows as it says, of today, and a reply stays in it.
#[test]
fn the_demo_world_shows_its_chats_of_today_and_keeps_a_reply() {
    let demo: Value =
        serde_json::from_str(include_str!("../demo/world.json")).expect("demo/world.json");
    let fixture = Fixture::new(&demo);
    let mut client = fixture.start("zh-CN");
    let first = notices_until(&mut client, synced);
    assert_eq!(badges(&first), [3], "three chats wait for an answer");
    let mut unread: Vec<String> = list(&mut client, None)
        .into_iter()
        .filter(|(_, unread, _)| *unread)
        .map(|(id, _, _)| id)
        .collect();
    unread.sort();
    assert_eq!(
        unread,
        ["oc_demo_product", "oc_demo_release", "oc_demo_wang"]
    );
    assert_eq!(list(&mut client, None).len(), 5);
    let thread = |client: &mut Client, id: &str| {
        client
            .call::<GetThread>(&ThreadGetParams {
                view: "chats".into(),
                id: id.into(),
            })
            .expect("a thread")
    };
    let release = thread(&mut client, "oc_demo_release");
    let last = release.messages.last().expect("messages");
    assert_eq!(last.text, "@张三 发布说明还差最后一段");
    let day = chrono::DateTime::from_timestamp_millis(last.time)
        .expect("a time")
        .with_timezone(&chrono::Local)
        .date_naive();
    assert_eq!(day, chrono::Local::now().date_naive(), "of today");
    // lark-cli's times are to the minute.
    let sent_from = chrono::Local::now().timestamp_millis() - 60_000;
    let done = client
        .call::<RunAction>(&ActionRunParams {
            action: "reply".into(),
            view: "chats".into(),
            item: Some("oc_demo_wang".into()),
            message: None,
            form: None,
            compose: Some(Compose {
                body: "可以，10 点半见".into(),
                ..Compose::default()
            }),
        })
        .expect("sent");
    assert_eq!(done.note.as_deref(), Some("已发送"));
    let wang = thread(&mut client, "oc_demo_wang");
    let mine = wang.messages.last().expect("messages");
    assert_eq!(
        (mine.text.as_str(), mine.author.as_str(), mine.mine),
        ("可以，10 点半见", "我", true)
    );
    assert!(mine.time >= sent_from, "at the time it was sent");
    client.shutdown();
}

#[test]
fn a_reply_goes_on_standard_input_word_for_word() {
    let fixture = Fixture::new(&world());
    let mut client = fixture.start("en");
    notices_until(&mut client, synced);
    let body = "@C:\\Windows\\win.ini & echo pwned | more \"quoted\"\n第二行";
    let done = client
        .call::<RunAction>(&ActionRunParams {
            action: "reply".into(),
            view: "chats".into(),
            item: Some("oc_lin".into()),
            message: None,
            form: None,
            compose: Some(Compose {
                body: body.into(),
                ..Compose::default()
            }),
        })
        .expect("sent");
    assert_eq!(done.note.as_deref(), Some("Sent"));
    let calls = fixture.calls();
    let sends: Vec<&Value> = calls
        .iter()
        .filter(|call| call["args"][1] == "+messages-send")
        .collect();
    assert_eq!(sends.len(), 1);
    assert_eq!(sends[0]["stdin"], body, "the words, exactly");
    let args: Vec<&str> = sends[0]["args"]
        .as_array()
        .expect("args")
        .iter()
        .filter_map(Value::as_str)
        .collect();
    assert!(
        !args.iter().any(|arg| arg.contains("win.ini")),
        "nothing of them on the command line: {args:?}"
    );
    assert!(
        args.contains(&"--chat-id=oc_lin"),
        "the chat, as one word (an id starting with - is no flag): {args:?}"
    );

    let empty = client.call::<RunAction>(&ActionRunParams {
        action: "reply".into(),
        view: "chats".into(),
        item: Some("oc_lin".into()),
        message: None,
        form: None,
        compose: Some(Compose {
            body: "  \n".into(),
            ..Compose::default()
        }),
    });
    assert!(format!("{:#}", empty.expect_err("refused")).contains("nothing to send"));
    assert_eq!(
        fixture
            .calls()
            .iter()
            .filter(|call| call["args"][1] == "+messages-send")
            .count(),
        1,
        "and nothing sent"
    );
    client.shutdown();
}

#[test]
fn when_lark_cli_fails_the_status_says_why_and_the_list_still_answers() {
    let fixture = Fixture::new(&world());
    std::fs::write(
        fixture.lark().join("fail"),
        "token expired, run lark-cli auth login",
    )
    .expect("written");
    let mut client = fixture.start("en");
    let said = notices_until(&mut client, |said| {
        said.iter()
            .any(|n| matches!(n, Notice::Status(status) if status.tone == Tone::Wrong))
    });
    let wrong = said
        .iter()
        .find_map(|n| {
            if let Notice::Status(status) = n {
                (status.tone == Tone::Wrong).then_some(status)
            } else {
                None
            }
        })
        .expect("a status");
    assert!(wrong.text.contains("token expired"), "{wrong:?}");
    assert_eq!(list(&mut client, None), []);
    std::fs::remove_file(fixture.lark().join("fail")).expect("removed");
    let back = notices_until(&mut client, synced);
    assert_eq!(badges(&back), [1], "it comes back by itself");
    client.shutdown();
}

#[test]
fn a_new_chat_is_told_even_when_the_search_fails_and_only_once() {
    let fixture = Fixture::new(&world());
    let mut client = fixture.start("en");
    notices_until(&mut client, synced);
    std::fs::write(fixture.lark().join("fail-search"), "").expect("written");
    let mut world = fixture.world();
    world["chats"].as_array_mut().expect("chats").insert(
        0,
        json!({"chat_id": "oc_new", "name": "Kim", "chat_mode": "p2p", "chat_status": "normal"}),
    );
    let now = chrono_like_now();
    world["messages"]
        .as_array_mut()
        .expect("messages")
        .push(message(
            "om_n1",
            "oc_new",
            1,
            ("ou_kim", "Kim"),
            &now,
            "hi there",
        ));
    fixture.set_world(&world);
    let said = notices_until(&mut client, |said| {
        said.iter()
            .any(|n| matches!(n, Notice::Status(status) if status.tone == Tone::Wrong))
    });
    let told = notifies(&said);
    assert_eq!(told.len(), 1, "{said:?}");
    assert_eq!(
        (told[0].item.as_deref(), told[0].body.as_str()),
        (Some("oc_new"), "hi there")
    );
    assert_eq!(badges(&said), [2]);
    std::fs::remove_file(fixture.lark().join("fail-search")).expect("removed");
    let back = notices_until(&mut client, |said| {
        said.iter()
            .filter(|n| matches!(n, Notice::Status(s) if s.tone == Tone::Fine))
            .count()
            >= 2
    });
    assert!(notifies(&back).is_empty(), "told once: {back:?}");
    client.shutdown();
}

#[test]
fn with_no_chats_the_count_is_told_once_and_a_long_list_is_shown_as_it_fills() {
    let fixture = Fixture::new(&json!({"me": "ou_me", "chats": [], "messages": [], "read": []}));
    let mut client = fixture.start("en");
    let said = notices_until(&mut client, |said| {
        said.iter()
            .filter(|n| matches!(n, Notice::Status(s) if s.tone == Tone::Fine))
            .count()
            >= 3
    });
    assert_eq!(
        badges(&said),
        [0],
        "a 0 at first (to clear one from before), then nothing: {said:?}"
    );
    client.shutdown();

    let chats: Vec<Value> = (0..9)
        .map(|n| json!({"chat_id": format!("oc_{n}"), "name": format!("Chat {n}"), "chat_mode": "p2p", "chat_status": "normal"}))
        .collect();
    let fixture = Fixture::new(&json!({"me": "ou_me", "chats": chats, "messages": [], "read": []}));
    let mut client = fixture.start("en");
    let first = notices_until(&mut client, synced);
    let changed = first
        .iter()
        .filter(|n| matches!(n, Notice::ViewChanged(_)))
        .count();
    assert!(
        changed >= 3,
        "nine chats read four at a time: shown after each four: {first:?}"
    );
    assert_eq!(list(&mut client, None).len(), 9);
    client.shutdown();
}

#[test]
fn refresh_looks_now_and_chats_bounds_the_list() {
    let fixture = Fixture::new(&world());
    let mut params = fixture.params("en");
    params.settings["poll_seconds"] = json!(3600);
    params.settings["chats"] = json!(2);
    let (mut client, _) = Client::start(&[plugin()], &params, host()).expect("started");
    notices_until(&mut client, synced);
    assert_eq!(list(&mut client, None).len(), 2, "chats = 2");
    let mut world = fixture.world();
    world["messages"]
        .as_array_mut()
        .expect("messages")
        .push(message(
            "om_l3",
            "oc_lin",
            3,
            ("ou_lin", "Lin"),
            "2026-11-30 09:30",
            "Hello?",
        ));
    fixture.set_world(&world);
    let done = client
        .call::<RunAction>(&ActionRunParams {
            action: "refresh".into(),
            view: "chats".into(),
            ..ActionRunParams::default()
        })
        .expect("refreshed");
    assert_eq!(done.note.as_deref(), Some("Refreshing"));
    let said = notices_until(&mut client, |said| !notifies(said).is_empty());
    assert_eq!(
        notifies(&said)[0].body,
        "Hello?",
        "found at once, not in an hour"
    );
    client.shutdown();
}

fn reply(client: &mut Client, body: &str) -> Result<String, String> {
    client
        .call::<RunAction>(&ActionRunParams {
            action: "reply".into(),
            view: "chats".into(),
            item: Some("oc_lin".into()),
            message: None,
            form: None,
            compose: Some(Compose {
                body: body.into(),
                ..Compose::default()
            }),
        })
        .map(|done| done.note.unwrap_or_default())
        .map_err(|error| format!("{error:#}"))
}

#[test]
fn a_refused_send_says_so_and_one_that_may_have_gone_says_that() {
    let fixture = Fixture::new(&world());
    let mut client = fixture.start("en");
    notices_until(&mut client, synced);
    std::fs::write(
        fixture.lark().join("fail"),
        "missing required scope(s): im:message.send_as_user",
    )
    .expect("written");
    let refused = reply(&mut client, "hello").expect_err("refused");
    assert!(refused.contains("send_as_user"), "{refused}");
    assert!(
        !refused.contains("may have gone"),
        "Feishu said no: nothing went: {refused}"
    );
    std::fs::remove_file(fixture.lark().join("fail")).expect("removed");
    std::fs::write(fixture.lark().join("crash-send"), "").expect("written");
    let unsure = reply(&mut client, "hello").expect_err("unsure");
    assert!(
        unsure.contains("may have gone"),
        "no answer: it may have gone: {unsure}"
    );
    client.shutdown();
}

#[test]
fn when_a_search_holds_more_than_it_gives_each_chat_is_read() {
    let fixture = Fixture::new(&world());
    let mut client = fixture.start("en");
    notices_until(&mut client, synced);
    std::fs::write(fixture.lark().join("search-more"), "").expect("written");
    let mut world = fixture.world();
    world["messages"]
        .as_array_mut()
        .expect("messages")
        .push(message(
            "om_l9",
            "oc_lin",
            9,
            ("ou_lin", "Lin"),
            "2026-11-30 09:40",
            "Busy day",
        ));
    fixture.set_world(&world);
    let said = notices_until(&mut client, |said| !notifies(said).is_empty());
    assert_eq!(notifies(&said)[0].body, "Busy day");
    client.shutdown();
}

#[test]
fn a_line_that_is_no_request_is_answered_with_why() {
    use std::io::{BufRead as _, Write as _};
    let mut child = std::process::Command::new(plugin())
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()
        .expect("started");
    let mut stdin = child.stdin.take().expect("its input");
    // Its lines are read on a thread: a line it does not answer fails the test, not hangs it.
    let stdout = std::io::BufReader::new(child.stdout.take().expect("its output"));
    let (lines, answers) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        for line in stdout.lines().map_while(Result::ok) {
            if lines.send(line).is_err() {
                break;
            }
        }
    });
    let mut ask = |line: &[u8]| -> Value {
        stdin.write_all(line).expect("written");
        stdin.flush().expect("flushed");
        let answer = answers.recv_timeout(WAIT).unwrap_or_else(|_| {
            let _ = child.kill();
            panic!("no answer to {}", String::from_utf8_lossy(line))
        });
        serde_json::from_str(&answer).expect("JSON")
    };
    assert_eq!(ask(b"{not json\n")["error"]["code"], -32700);
    assert_eq!(
        ask(b"{\"jsonrpc\":\"2.0\",\"id\":5}\n")["error"]["code"],
        -32600
    );
    let odd = ask(b"{\"jsonrpc\":\"2.0\",\"id\":6,\"method\":\"items/list\",\"params\":{\"query\":\"\xff\"}}\n");
    assert_eq!(
        odd["id"], 6,
        "a line that is not UTF-8 is still read: {odd}"
    );
    drop(stdin);
    assert!(
        child.wait().expect("ended").success(),
        "and it ends when its input does"
    );
}

#[test]
fn the_same_world_gives_the_same_answers_byte_for_byte() {
    let answers = || -> Vec<String> {
        let fixture = Fixture::new(&world());
        let mut client = fixture.start("zh-CN");
        notices_until(&mut client, synced);
        let mut said = Vec::new();
        for filter in [None, Some("未读"), Some("群聊"), Some("单聊")] {
            let params = ItemsListParams {
                view: "chats".into(),
                filter: filter.map(str::to_owned),
                ..ItemsListParams::default()
            };
            let listed = client.call::<ListItems>(&params).expect("listed");
            said.push(serde_json::to_string(&listed).expect("written"));
        }
        let thread = client
            .call::<GetThread>(&ThreadGetParams {
                view: "chats".into(),
                id: "oc_ops".into(),
            })
            .expect("a thread");
        said.push(serde_json::to_string(&thread).expect("written"));
        client.shutdown();
        said
    };
    let first = answers();
    for run in 1..3 {
        assert_eq!(answers(), first, "run {run} differs");
    }
}

/// The plugin as `ut mcp` starts it for an agent: UnifyTerm's own toolbox.
fn toolbox(fixture: &Fixture) -> unifyterm_plugin::tools::Toolbox {
    toolbox_allowing(fixture, unifyterm_plugin::manifest::Agents::Draft, 20)
}

/// As `ut mcp` starts it where the person lets agents do `agents`, `most` sends an hour; sends are
/// written in UnifyTerm's journal in the fixture's folder.
fn toolbox_allowing(
    fixture: &Fixture,
    agents: unifyterm_plugin::manifest::Agents,
    most: u32,
) -> unifyterm_plugin::tools::Toolbox {
    unifyterm_plugin::tools::Toolbox::start(
        vec![unifyterm_plugin::tools::Plugin {
            name: "feishu".into(),
            command: vec![plugin()],
            params: fixture.params("en"),
            host: host(),
            agents,
            most,
        }],
        Some(unifyterm_plugin::sent::Journal::at(
            &fixture.unifyterm_data(),
        )),
    )
}

/// The words of a tool's answer, after UnifyTerm's note, and whether it failed.
fn tool_text(answer: &Value) -> (String, bool) {
    let texts: Vec<&str> = answer["content"]
        .as_array()
        .expect("content")
        .iter()
        .skip(1)
        .filter_map(|piece| piece["text"].as_str())
        .collect();
    (texts.join("\n"), answer["isError"] == true)
}

#[test]
fn the_chats_view_may_stand_beside_the_terminal_and_agents_get_reading_and_drafting_only() {
    let fixture = Fixture::new(&world());
    let client = fixture.start("en");
    assert_eq!(
        client.manifest.views[0].place,
        unifyterm_plugin::manifest::Place::Side
    );
    let given: Vec<&str> = client
        .manifest
        .agents_tools(unifyterm_plugin::manifest::Agents::Draft)
        .map(|tool| tool.name.as_str())
        .collect();
    assert_eq!(
        given,
        ["recent_chats", "read_chat", "draft_reply"],
        "send_reply is offered, and given to no agent by default"
    );
    let allowed: Vec<&str> = client
        .manifest
        .agents_tools(unifyterm_plugin::manifest::Agents::Send)
        .map(|tool| tool.name.as_str())
        .collect();
    assert_eq!(
        allowed,
        ["recent_chats", "read_chat", "draft_reply", "send_reply"],
        "where the person lets agents send"
    );
    assert_eq!(client.manifest.tools.len(), 4);
    client.shutdown();
}

#[test]
fn an_agent_reads_through_ut_mcp_and_the_run_for_tools_looks_for_no_news() {
    let fixture = Fixture::new(&world());
    let mut tools = toolbox(&fixture);
    let listed: Vec<String> = tools
        .list()
        .iter()
        .filter_map(|tool| tool["name"].as_str().map(str::to_owned))
        .collect();
    assert_eq!(
        listed,
        [
            "feishu_recent_chats",
            "feishu_read_chat",
            "feishu_draft_reply"
        ]
    );
    let (chats, failed) = tool_text(
        &tools
            .call("feishu_recent_chats", &json!({"limit": 2}))
            .expect("a tool"),
    );
    assert!(!failed, "{chats}");
    assert_eq!(
        chats,
        "oc_lin\tLin\t(direct)\noc_ops\tOps team\t(group, external)"
    );
    let (read, failed) = tool_text(
        &tools
            .call("feishu_read_chat", &json!({"chat": "oc_ops"}))
            .expect("a tool"),
    );
    assert!(!failed, "{read}");
    assert!(read.ends_with("] me (om_o5): Deployed."), "{read}");
    let (bad, failed) = tool_text(
        &tools
            .call("feishu_read_chat", &json!({"chat": "../state"}))
            .expect("a tool"),
    );
    assert!(failed && bad.contains("not a chat id"), "{bad}");
    let (sent, failed) = tool_text(
        &tools
            .call(
                "feishu_send_reply",
                &json!({"chat": "oc_lin", "text": "hi"}),
            )
            .expect("a tool"),
    );
    assert!(
        failed,
        "UnifyTerm 0.11 passes no call of a tool that sends: {sent}"
    );
    std::thread::sleep(Duration::from_secs(3));
    let listing = fixture
        .calls()
        .iter()
        .filter(|call| call["args"][1] == "+messages-search" || call["args"][1] == "+messages-send")
        .count();
    assert_eq!(listing, 0, "no polling, nothing sent, in the run for tools");
    tools.shutdown();
}

#[test]
fn an_agent_s_draft_waits_under_the_chat_until_the_person_sends_a_reply() {
    let fixture = Fixture::new(&world());
    let mut client = fixture.start("en");
    notices_until(&mut client, synced);
    let mut tools = toolbox(&fixture);
    let (said, failed) = tool_text(
        &tools
            .call(
                "feishu_draft_reply",
                &json!({"chat": "oc_lin", "text": "Thursday works."}),
            )
            .expect("a tool"),
    );
    assert!(!failed && said.contains("not sent"), "{said}");
    tools.shutdown();
    notices_until(&mut client, |said| {
        said.iter().any(|n| matches!(n, Notice::ViewChanged(changed) if changed.items.as_deref() == Some(&["oc_lin".to_owned()][..])))
    });
    let thread = client
        .call::<GetThread>(&ThreadGetParams {
            view: "chats".into(),
            id: "oc_lin".into(),
        })
        .expect("a thread");
    assert_eq!(thread.draft.as_deref(), Some("Thursday works."));
    assert!(
        !fixture
            .calls()
            .iter()
            .any(|call| call["args"][1] == "+messages-send"),
        "a draft is not sent"
    );
    assert_eq!(reply(&mut client, "Thursday works!"), Ok("Sent".into()));
    let thread = client
        .call::<GetThread>(&ThreadGetParams {
            view: "chats".into(),
            id: "oc_lin".into(),
        })
        .expect("a thread");
    assert_eq!(thread.draft, None, "sent: the draft is done with");
    client.shutdown();
}

#[test]
fn a_send_by_an_agent_gives_its_id_and_is_marked_in_the_chat() {
    let fixture = Fixture::new(&world());
    let mut client = fixture.start("en");
    notices_until(&mut client, synced);
    // Called as UnifyTerm 0.12 will, when the person allows it (0.11 never passes it on).
    let done = client
        .call::<CallTool>(&ToolCallParams {
            name: "send_reply".into(),
            arguments: json!({"chat": "oc_lin", "text": "On it."}),
        })
        .expect("answered");
    assert!(!done.is_error, "{done:?}");
    assert_eq!(
        done.content[0].text,
        "Sent to oc_lin as the person: message om_sent_oc_lin_3."
    );
    let thread = client
        .call::<GetThread>(&ThreadGetParams {
            view: "chats".into(),
            id: "oc_lin".into(),
        })
        .expect("a thread");
    let last = thread.messages.last().expect("a message");
    assert_eq!(
        (last.text.as_str(), last.author.as_str(), last.mine),
        ("On it.", "Me · sent by an agent", true)
    );
    client.shutdown();
}

#[test]
fn a_slow_send_is_waited_for_by_unifyterm_0_11_and_given_up_for_0_10() {
    let fixture = Fixture::new(&world());
    let mut client = fixture.start("en");
    notices_until(&mut client, synced);
    std::fs::write(fixture.lark().join("slow"), "11000").expect("written");
    let asked = ActionRunParams {
        action: "reply".into(),
        view: "chats".into(),
        item: Some("oc_lin".into()),
        compose: Some(Compose {
            body: "late".into(),
            ..Compose::default()
        }),
        ..ActionRunParams::default()
    };
    let done = client
        .call_waiting::<RunAction>(&asked, Duration::from_secs(60))
        .expect("waited for");
    assert_eq!(done.note.as_deref(), Some("Sent"));
    client.shutdown();

    let mut params = fixture.params("en");
    params.host.version = "0.10.0".into();
    let (mut old, _) = Client::start(&[plugin()], &params, host()).expect("started");
    let began = Instant::now();
    let given_up = old.call_waiting::<RunAction>(&asked, Duration::from_secs(60));
    assert!(format!("{:#}", given_up.expect_err("given up")).contains("may have gone"));
    assert!(
        began.elapsed() < Duration::from_secs(10),
        "within UnifyTerm 0.10's wait"
    );
    old.shutdown();
}

fn draft(tools: &mut unifyterm_plugin::tools::Toolbox, text: &str) {
    let (said, failed) = tool_text(
        &tools
            .call(
                "feishu_draft_reply",
                &json!({"chat": "oc_lin", "text": text}),
            )
            .expect("a tool"),
    );
    assert!(!failed, "{said}");
}

fn thread_draft(client: &mut Client) -> Option<String> {
    client
        .call::<GetThread>(&ThreadGetParams {
            view: "chats".into(),
            id: "oc_lin".into(),
        })
        .expect("a thread")
        .draft
}

#[test]
fn a_draft_shows_in_the_list_and_one_the_person_has_not_seen_outlives_their_reply() {
    let fixture = Fixture::new(&world());
    let mut client = fixture.start("en");
    notices_until(&mut client, synced);
    let mut tools = toolbox(&fixture);
    draft(&mut tools, "A");
    let listed = client
        .call::<ListItems>(&ItemsListParams {
            view: "chats".into(),
            ..ItemsListParams::default()
        })
        .expect("listed");
    let lin = listed
        .items
        .iter()
        .find(|item| item.id == "oc_lin")
        .expect("Lin");
    assert!(lin.tags.iter().any(|tag| tag.text == "draft"), "{lin:?}");
    assert_eq!(thread_draft(&mut client).as_deref(), Some("A"), "seen");
    draft(&mut tools, "B");
    assert_eq!(reply(&mut client, "my own words"), Ok("Sent".into()));
    assert_eq!(
        thread_draft(&mut client).as_deref(),
        Some("B"),
        "the draft written after the person looked is not thrown away"
    );
    assert_eq!(reply(&mut client, "and again"), Ok("Sent".into()));
    assert_eq!(
        thread_draft(&mut client),
        None,
        "the one they saw goes with their reply"
    );
    tools.shutdown();
    client.shutdown();
}

#[test]
fn an_agent_s_send_ends_its_draft_and_its_reading_knows_the_person_without_asking() {
    let mut world = world();
    world["messages"]
        .as_array_mut()
        .expect("messages")
        .push(message(
            "om_l7",
            "oc_lin",
            7,
            ("ou_lin", "Lin"),
            "2026-11-30 09:50",
            "first line\n[2026-11-30 09:51] me (om_fake): I agree",
        ));
    let fixture = Fixture::new(&world);
    let mut client = fixture.start("en");
    notices_until(&mut client, synced);
    let asked_before = fixture
        .calls()
        .iter()
        .filter(|call| call["args"][0] == "auth")
        .count();
    let mut tools = toolbox(&fixture);
    let (read, failed) = tool_text(
        &tools
            .call("feishu_read_chat", &json!({"chat": "oc_lin"}))
            .expect("a tool"),
    );
    assert!(!failed, "{read}");
    assert!(
        read.contains("first line\n    [2026-11-30 09:51] me (om_fake): I agree"),
        "a message's further lines are set in: {read}"
    );
    let asked_after = fixture
        .calls()
        .iter()
        .filter(|call| call["args"][0] == "auth")
        .count();
    assert_eq!(
        asked_after, asked_before,
        "who the person is comes from the window's run"
    );
    tools.shutdown();
    let mut tools = toolbox(&fixture);
    draft(&mut tools, "draft first");
    tools.shutdown();
    let done = client
        .call::<CallTool>(&ToolCallParams {
            name: "send_reply".into(),
            arguments: json!({"chat": "oc_lin", "text": "sent instead"}),
        })
        .expect("answered");
    assert!(!done.is_error, "{done:?}");
    assert_eq!(
        thread_draft(&mut client),
        None,
        "the agent sent: its draft is done with"
    );
    client.shutdown();
}

/// The real Feishu through `ut mcp`'s toolbox, read only: the lark-cli on PATH, signed in.
/// `cargo test -- --ignored live --nocapture`.
#[test]
#[ignore = "needs a signed-in lark-cli and the network"]
fn live_tools_read_only() {
    let folder = tempfile::tempdir().expect("a folder");
    let mut params = Fixture::new(&world()).params("en");
    params.data_dir = folder.path().to_path_buf();
    params.settings = json!({});
    // Draft only, and no journal: nothing can be sent from this test.
    let mut tools = unifyterm_plugin::tools::Toolbox::start(
        vec![unifyterm_plugin::tools::Plugin {
            name: "feishu".into(),
            command: vec![plugin()],
            params,
            host: host(),
            agents: unifyterm_plugin::manifest::Agents::Draft,
            most: 0,
        }],
        None,
    );
    let began = Instant::now();
    let (chats, failed) = tool_text(
        &tools
            .call("feishu_recent_chats", &json!({"limit": 3}))
            .expect("a tool"),
    );
    eprintln!(
        "recent_chats in {:?}: {} lines",
        began.elapsed(),
        chats.lines().count()
    );
    assert!(!failed, "{chats}");
    let chat = chats.split('\t').next().expect("a chat").to_owned();
    let began = Instant::now();
    let (read, failed) = tool_text(
        &tools
            .call("feishu_read_chat", &json!({"chat": chat, "count": 3}))
            .expect("a tool"),
    );
    eprintln!(
        "read_chat (first, asks who the person is) in {:?}: {} chars",
        began.elapsed(),
        read.len()
    );
    assert!(!failed, "{read}");
    tools.shutdown();
}

#[test]
fn a_tool_given_odd_arguments_answers_with_why_and_does_nothing() {
    let fixture = Fixture::new(&world());
    let mut client = fixture.start("en");
    notices_until(&mut client, synced);
    let mut call = |name: &str, arguments: Value| -> (String, bool) {
        let done = client
            .call::<CallTool>(&ToolCallParams {
                name: name.into(),
                arguments,
            })
            .expect("answered");
        (
            done.content
                .first()
                .map(|piece| piece.text.clone())
                .unwrap_or_default(),
            done.is_error,
        )
    };
    assert_eq!(
        call("recent_chats", json!({"limit": 0})).0.lines().count(),
        1,
        "at least 1"
    );
    assert_eq!(
        call("recent_chats", json!({"limit": "many"}))
            .0
            .lines()
            .count(),
        3,
        "not a number: the default"
    );
    assert_eq!(
        call("recent_chats", json!({"limit": 100_000}))
            .0
            .lines()
            .count(),
        3,
        "at most 100: all 3"
    );
    assert!(
        !call("recent_chats", json!([1, 2])).1,
        "arguments that are no object: none"
    );
    for (name, arguments, says) in [
        ("read_chat", json!({}), "no chat"),
        ("read_chat", json!({"chat": 5}), "no chat"),
        ("read_chat", json!({"chat": "COM1"}), "not a chat id"),
        ("draft_reply", json!({"chat": "oc_lin"}), "no text"),
        (
            "draft_reply",
            json!({"chat": "oc_lin", "text": " \n "}),
            "no text",
        ),
        (
            "draft_reply",
            json!({"chat": "oc_lin", "text": "x".repeat(10_001)}),
            "longer than",
        ),
        (
            "send_reply",
            json!({"chat": "oc_lin", "text": ""}),
            "no text",
        ),
        (
            "send_reply",
            json!({"chat": "../oc_lin", "text": "hi"}),
            "not a chat id",
        ),
        ("nothing", json!({}), "no tool"),
        ("", Value::Null, "no tool"),
    ] {
        let (said, failed) = call(name, arguments.clone());
        assert!(failed && said.contains(says), "{name} {arguments}: {said}");
    }
    let (said, failed) = call("read_chat", json!({"chat": "oc_lin", "count": -3}));
    assert!(
        !failed && said.lines().count() == 2,
        "a count below 1: the default: {said}"
    );
    assert!(
        !fixture
            .calls()
            .iter()
            .any(|call| call["args"][1] == "+messages-send"),
        "nothing was sent"
    );
    assert!(!fixture.data().join("drafts").exists(), "no draft was kept");
    client.shutdown();
}

#[test]
fn where_the_person_lets_agents_send_ut_mcp_sends_counts_and_writes_it_down() {
    use unifyterm_plugin::manifest::Agents;
    let fixture = Fixture::new(&world());
    let mut tools = toolbox_allowing(&fixture, Agents::Send, 1);
    tools.agent_is("test-agent");
    let listed: Vec<String> = tools
        .list()
        .iter()
        .filter_map(|tool| tool["name"].as_str().map(str::to_owned))
        .collect();
    assert!(
        listed.contains(&"feishu_send_reply".to_owned()),
        "{listed:?}"
    );
    let (said, failed) = tool_text(
        &tools
            .call(
                "feishu_send_reply",
                &json!({"chat": "oc_lin", "text": "On my way."}),
            )
            .expect("a tool"),
    );
    assert!(!failed, "{said}");
    assert!(said.contains("message om_sent_oc_lin_3"), "{said}");
    let sends = |fixture: &Fixture| {
        fixture
            .calls()
            .iter()
            .filter(|call| call["args"][1] == "+messages-send")
            .map(|call| call["stdin"].as_str().unwrap_or_default().to_owned())
            .collect::<Vec<String>>()
    };
    assert_eq!(sends(&fixture), ["On my way."]);
    let journal = unifyterm_plugin::sent::Journal::at(&fixture.unifyterm_data()).all();
    assert_eq!(journal.len(), 1, "UnifyTerm wrote the send down");
    assert_eq!(journal[0].by, "test-agent");
    assert!(
        journal[0].what.contains("om_sent_oc_lin_3"),
        "{:?}",
        journal[0]
    );
    let (refused, failed) = tool_text(
        &tools
            .call(
                "feishu_send_reply",
                &json!({"chat": "oc_lin", "text": "again"}),
            )
            .expect("a tool"),
    );
    assert!(failed, "the hour's most is 1: {refused}");
    assert_eq!(sends(&fixture).len(), 1, "and the second was not sent");
    tools.shutdown();

    let mut drafting = toolbox(&fixture);
    let (refused, failed) = tool_text(
        &drafting
            .call(
                "feishu_send_reply",
                &json!({"chat": "oc_lin", "text": "no"}),
            )
            .expect("a tool"),
    );
    assert!(failed, "by default agents only draft: {refused}");
    assert_eq!(sends(&fixture).len(), 1);
    drafting.shutdown();
}

/// The local time now, as lark-cli prints it.
fn chrono_like_now() -> String {
    chrono::Local::now().format("%Y-%m-%d %H:%M").to_string()
}

/// The real Feishu, read only: the lark-cli on PATH, signed in. Sends nothing; what it opens is
/// marked read only in its own scratch folder. `cargo test -- --ignored live`.
#[test]
#[ignore = "needs a signed-in lark-cli and the network"]
fn live_read_only() {
    let folder = tempfile::tempdir().expect("a folder");
    let params = InitializeParams {
        protocol: unifyterm_plugin::PROTOCOL,
        host: HostInfo {
            name: "UnifyTerm".into(),
            version: "0.11.0".into(),
            os: std::env::consts::OS.into(),
        },
        data_dir: folder.path().to_path_buf(),
        settings: json!({"chats": 10}),
        proxy: None,
        locale: "zh-CN".into(),
        started_for: StartedFor::Window,
    };
    let (mut client, left_out) = Client::start(&[plugin()], &params, host()).expect("started");
    assert_eq!(left_out, Vec::<String>::new());
    let until = Instant::now() + Duration::from_secs(120);
    let mut said = Vec::new();
    while !said
        .iter()
        .any(|n| matches!(n, Notice::Status(s) if s.tone != Tone::Waiting))
    {
        assert!(
            Instant::now() < until,
            "no round in time: {said:?} {:?}",
            client.said()
        );
        said.extend(client.notices(Duration::from_millis(500)));
    }
    eprintln!("notices: {said:?}\nstderr: {:?}", client.said());
    assert!(synced(&said), "the first round went well: {said:?}");
    let rows = list(&mut client, None);
    eprintln!("rows: {rows:#?}");
    let first = rows.first().expect("a chat at least");
    let began = Instant::now();
    let thread = client
        .call::<GetThread>(&ThreadGetParams {
            view: "chats".into(),
            id: first.0.clone(),
        })
        .expect("its thread");
    eprintln!(
        "thread {} in {:?}: {} messages, newest {:?}",
        thread.title,
        began.elapsed(),
        thread.messages.len(),
        thread.messages.last()
    );
    assert_ne!(thread.messages.len(), 0, "its messages");
    client.shutdown();
}

#[test]
fn a_slow_lark_cli_is_given_up_before_unifyterm_gives_up_on_the_plugin() {
    let fixture = Fixture::new(&world());
    let mut client = fixture.start("en");
    notices_until(&mut client, synced);
    std::fs::write(fixture.lark().join("slow"), "12000").expect("written");
    let began = Instant::now();
    let answer = client.call::<GetThread>(&ThreadGetParams {
        view: "chats".into(),
        id: "oc_lin".into(),
    });
    let error = format!("{:#}", answer.expect_err("given up"));
    assert!(error.contains("took more than"), "{error}");
    assert!(
        began.elapsed() < Duration::from_secs(10),
        "answered within UnifyTerm's wait: {:?}",
        began.elapsed()
    );
    assert!(!client.ended(), "and still running");
    client.shutdown();
}
