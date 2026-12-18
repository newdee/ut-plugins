//! A web run answers a request that takes longer than serve waits in time (a read asked before by
//! its last answer, anything else "still working"), goes on, and tells the view changed when it is
//! done; actions and the window's reads wait as before.

use std::io::{BufRead as _, BufReader, Write as _};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use ut_plugin_kit::rpc::{ASKED_WITHIN, WEB_ANSWER_WITHIN};

/// Longer than a web run waits for a read.
const SLOW_MS: u64 = 9_500;
/// The longest any answer or notice here is waited for.
const AT_MOST: Duration = Duration::from_secs(30);

/// The example built beside this test: in `examples` of the first folder above it that has one.
fn slow_reader() -> PathBuf {
    let name = format!("slow_reader{}", std::env::consts::EXE_SUFFIX);
    let test = std::env::current_exe().expect("this test");
    test.ancestors()
        .map(|folder| folder.join("examples").join(&name))
        .find(|path| path.is_file())
        .expect("the example slow_reader (built by cargo test)")
}

struct Run {
    child: Child,
    input: ChildStdin,
    lines: Receiver<Value>,
    next: u64,
}

impl Run {
    fn start(purpose: &str) -> Self {
        let mut child = Command::new(slow_reader())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .expect("started");
        let input = child.stdin.take().expect("input");
        let output = child.stdout.take().expect("output");
        let (send, lines) = channel();
        std::thread::spawn(move || {
            for line in BufReader::new(output).lines() {
                let Ok(line) = line else { break };
                let Ok(value) = serde_json::from_str::<Value>(&line) else {
                    continue;
                };
                if send.send(value).is_err() {
                    break;
                }
            }
        });
        let mut run = Self {
            child,
            input,
            lines,
            next: 0,
        };
        let id = run.send(
            "initialize",
            &json!({"protocol": 1, "host": {"name": "UnifyTerm", "version": "0.41.0", "os": "test"},
                    "settings": {}, "locale": "en", "startedFor": purpose}),
        );
        run.until_answer(id).expect("greeted");
        run
    }

    fn send(&mut self, method: &str, params: &Value) -> u64 {
        self.next += 1;
        let line = json!({"jsonrpc": "2.0", "id": self.next, "method": method, "params": params});
        writeln!(self.input, "{line}").expect("written");
        self.input.flush().expect("flushed");
        self.next
    }

    /// The answer to `id`: its result, or its error's message.
    fn until_answer(&mut self, id: u64) -> Result<Value, String> {
        let message = self
            .until(|message| message.get("id") == Some(&json!(id)))
            .expect("answered");
        match message.get("error") {
            Some(error) => Err(error["message"].as_str().unwrap_or_default().to_owned()),
            None => Ok(message["result"].clone()),
        }
    }

    /// The first line `wanted` holds for, within [`AT_MOST`].
    fn until(&mut self, wanted: impl Fn(&Value) -> bool) -> Option<Value> {
        let until = Instant::now() + AT_MOST;
        loop {
            let left = until.saturating_duration_since(Instant::now());
            let message = self.lines.recv_timeout(left).ok()?;
            if wanted(&message) {
                return Some(message);
            }
        }
    }
}

impl Drop for Run {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn changed(message: &Value) -> bool {
    message["method"] == "view/changed"
}

#[test]
fn a_slow_read_on_the_web_page_is_answered_in_time_then_told_and_kept() {
    let mut web = Run::start("web");
    let asked = Instant::now();
    let id = web.send("rows/list", &json!({"view": "things", "sleep_ms": SLOW_MS}));
    let answer = web.until_answer(id);
    let took = asked.elapsed();
    assert!(
        answer
            .as_ref()
            .is_err_and(|why| why.starts_with("Still working")),
        "{answer:?}"
    );
    assert!(
        took >= WEB_ANSWER_WITHIN && took < Duration::from_secs(10),
        "answered before serve's 10 s: {took:?}"
    );
    let told = web.until(changed).expect("told when read");
    assert_eq!(told["params"], json!({"view": "things"}));
    let id = web.send("rows/list", &json!({"view": "things"}));
    assert_eq!(
        web.until_answer(id).expect("listed")["lists"],
        2,
        "the slow read was finished, then this one"
    );
}

#[test]
fn a_quick_read_on_the_web_page_is_answered_and_tells_nothing() {
    let mut web = Run::start("web");
    let id = web.send("rows/list", &json!({"view": "things", "sleep_ms": 100}));
    assert_eq!(web.until_answer(id).expect("listed")["lists"], 1);
    let id = web.send("rows/list", &json!({"view": "things"}));
    let lines: Vec<Value> =
        std::iter::from_fn(|| web.lines.recv_timeout(Duration::from_secs(1)).ok())
            .take_while(|message| message.get("id") != Some(&json!(id)))
            .collect();
    assert!(lines.iter().all(|line| !changed(line)), "{lines:?}");
}

#[test]
fn an_action_on_the_web_page_and_a_read_in_the_window_wait_as_before() {
    let mut web = Run::start("web");
    let id = web.send(
        "action/run",
        &json!({"action": "slow", "view": "things", "sleep_ms": SLOW_MS}),
    );
    assert_eq!(web.until_answer(id).expect("done"), json!({"note": "done"}));
    let mut window = Run::start("window");
    let id = window.send("rows/list", &json!({"view": "things", "sleep_ms": SLOW_MS}));
    assert_eq!(window.until_answer(id).expect("listed")["lists"], 1);
}

/// The process's exit code once it ends, within [`AT_MOST`].
fn ended(run: &mut Run) -> Option<i32> {
    let until = Instant::now() + AT_MOST;
    while Instant::now() < until {
        if let Some(status) = run.child.try_wait().expect("asked") {
            return status.code();
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    None
}

#[test]
fn a_panic_ends_a_web_run_as_it_ends_a_window_run() {
    for purpose in ["web", "window"] {
        let mut run = Run::start(purpose);
        run.send("rows/list", &json!({"view": "things", "panic": true}));
        assert_eq!(ended(&mut run), Some(101), "{purpose}");
    }
}

#[test]
fn a_read_the_plugin_bounds_by_asked_within_answers_in_its_own_words() {
    let mut web = Run::start("web");
    let bounded = ASKED_WITHIN + Duration::from_millis(300);
    let millis = u64::try_from(bounded.as_millis()).expect("small");
    let id = web.send("rows/list", &json!({"view": "things", "sleep_ms": millis}));
    assert_eq!(web.until_answer(id).expect("listed")["lists"], 1);
}

/// Makes the plugin's next `rows/list` or `log/open` take longer than the web run waits.
fn slow_next(run: &mut Run) {
    let id = run.send(
        "action/run",
        &json!({"action": "slow", "view": "things", "sleep_next_ms": SLOW_MS}),
    );
    run.until_answer(id).expect("set");
}

#[test]
fn a_read_asked_again_and_slow_is_answered_what_it_read_before_then_told() {
    let mut web = Run::start("web");
    let things = json!({"view": "things"});
    let id = web.send("rows/list", &things);
    assert_eq!(web.until_answer(id).expect("listed")["lists"], 1);
    slow_next(&mut web);
    let asked = Instant::now();
    let id = web.send("rows/list", &things);
    let answer = web.until_answer(id).expect("the rows shown stay");
    let took = asked.elapsed();
    assert_eq!(answer["lists"], 1, "the last answer, given again");
    assert!(
        took >= WEB_ANSWER_WITHIN && took < Duration::from_secs(10),
        "{took:?}"
    );
    web.until(changed).expect("told when read");
    slow_next(&mut web);
    let id = web.send("rows/list", &things);
    assert_eq!(
        web.until_answer(id).expect("the rows shown stay")["lists"],
        2,
        "the slow read's own answer, kept when it came"
    );
}

#[test]
fn what_is_not_a_read_is_never_answered_from_before() {
    let mut web = Run::start("web");
    let open = json!({"view": "things"});
    let id = web.send("log/open", &open);
    assert_eq!(web.until_answer(id).expect("opened")["stream"], "1");
    slow_next(&mut web);
    let id = web.send("log/open", &open);
    let answer = web.until_answer(id);
    assert!(
        answer
            .as_ref()
            .is_err_and(|why| why.starts_with("Still working")),
        "{answer:?}"
    );
}

/// Each answer among `ids`, with how long after `sent` it came; notices are passed over.
fn answers_of(
    run: &mut Run,
    ids: &[u64],
    sent: Instant,
) -> std::collections::HashMap<u64, (Duration, Result<Value, String>)> {
    let mut got = std::collections::HashMap::new();
    while got.len() < ids.len() {
        let message = run
            .until(|message| {
                message
                    .get("id")
                    .and_then(Value::as_u64)
                    .is_some_and(|id| ids.contains(&id))
            })
            .expect("answered");
        let id = message["id"].as_u64().expect("an id");
        let answer = match message.get("error") {
            Some(error) => Err(error["message"].as_str().unwrap_or_default().to_owned()),
            None => Ok(message["result"].clone()),
        };
        got.insert(id, (sent.elapsed(), answer));
    }
    got
}

#[test]
fn requests_behind_slow_ones_are_each_answered_within_the_page_s_wait() {
    let mut web = Run::start("web");
    let sent = Instant::now();
    let first = web.send(
        "rows/list",
        &json!({"view": "things", "query": "a", "sleep_ms": SLOW_MS}),
    );
    let second = web.send(
        "rows/list",
        &json!({"view": "things", "query": "b", "sleep_ms": SLOW_MS}),
    );
    let third = web.send("rows/list", &json!({"view": "things", "query": "c"}));
    let got = answers_of(&mut web, &[first, second, third], sent);
    for id in [first, second, third] {
        let (took, answer) = &got[&id];
        assert!(*took < Duration::from_secs(10), "{id}: {took:?} {answer:?}");
    }
}

#[test]
fn a_read_behind_an_action_is_answered_within_the_page_s_wait() {
    let mut web = Run::start("web");
    let sent = Instant::now();
    let action = web.send(
        "action/run",
        &json!({"action": "slow", "view": "things", "sleep_ms": 12_000}),
    );
    let read = web.send("rows/list", &json!({"view": "things"}));
    let got = answers_of(&mut web, &[action, read], sent);
    let (took, answer) = &got[&read];
    assert!(*took < Duration::from_secs(10), "{took:?} {answer:?}");
    let (took, answer) = &got[&action];
    assert_eq!(answer, &Ok(json!({"note": "done"})));
    assert!(
        *took >= Duration::from_secs(12),
        "the action's own time: {took:?}"
    );
}
