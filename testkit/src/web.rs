//! A plugin started as `ut plugin serve` starts it for the web page (`startedFor: "web"`),
//! spoken to line by line: UnifyTerm's client does not know `"web"` yet (0.40). See
//! `docs/design-web-mode.md`.

use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{Receiver, RecvTimeoutError, channel};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

/// How long an answer is waited for.
const ANSWER_WITHIN: Duration = Duration::from_secs(60);

/// A plugin's run for the web page.
pub struct WebRun {
    child: Child,
    input: ChildStdin,
    lines: Receiver<Value>,
    next_id: u64,
    /// Notices told while an answer was waited for, oldest first.
    told: Vec<Value>,
    /// The hello's answer.
    pub manifest: Value,
    /// Secrets the run is given when it asks (`secret/get`), by name: as the person keeps them.
    pub secrets: std::collections::BTreeMap<String, String>,
}

impl WebRun {
    /// `program` started for the web page with `data_dir` and `settings`, and greeted.
    ///
    /// # Panics
    /// When it cannot be started or does not answer the hello.
    #[must_use]
    pub fn start(program: &Path, data_dir: &Path, settings: &Value) -> Self {
        Self::start_for(program, "web", data_dir, settings)
    }

    /// As [`WebRun::start`], for another purpose (`"window"`, `"tools"`): to compare.
    ///
    /// # Panics
    /// When it cannot be started or does not answer the hello.
    #[must_use]
    pub fn start_for(program: &Path, purpose: &str, data_dir: &Path, settings: &Value) -> Self {
        Self::start_command(
            &[program.to_string_lossy().into_owned()],
            purpose,
            data_dir,
            settings,
        )
    }

    /// As [`WebRun::start_for`], the plugin started by `command` (its program, then arguments).
    ///
    /// # Panics
    /// When it cannot be started or does not answer the hello.
    #[must_use]
    pub fn start_command(
        command: &[String],
        purpose: &str,
        data_dir: &Path,
        settings: &Value,
    ) -> Self {
        let (program, args) = command.split_first().expect("a program");
        let mut child = Command::new(program)
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .expect("the plugin started");
        let input = child.stdin.take().expect("its input");
        let output = child.stdout.take().expect("its output");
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
            next_id: 0,
            told: Vec::new(),
            manifest: Value::Null,
            secrets: std::collections::BTreeMap::new(),
        };
        run.manifest = run
            .call(
                "initialize",
                &json!({
                    "protocol": 1,
                    "host": {"name": "UnifyTerm", "version": "0.41.0", "os": std::env::consts::OS},
                    "dataDir": PathBuf::from(data_dir),
                    "settings": settings,
                    "locale": "en",
                    "startedFor": purpose,
                }),
            )
            .expect("the hello answered");
        run
    }

    fn line(&mut self, value: &Value) {
        writeln!(self.input, "{value}").expect("written to the plugin");
        self.input.flush().expect("flushed");
    }

    /// The answer to `method`: its result, or its error.
    ///
    /// # Errors
    /// The plugin's error object.
    ///
    /// # Panics
    /// When the plugin ends or does not answer within a minute.
    pub fn call(&mut self, method: &str, params: &Value) -> Result<Value, Value> {
        self.next_id += 1;
        let id = self.next_id;
        self.line(&json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}));
        let until = Instant::now() + ANSWER_WITHIN;
        loop {
            let left = until.saturating_duration_since(Instant::now());
            let value = self
                .lines
                .recv_timeout(left)
                .unwrap_or_else(|why| panic!("{method} not answered: {why:?}"));
            if value.get("method").is_some() {
                self.asked_or_told(value);
                continue;
            }
            if value.get("id") == Some(&json!(id)) {
                return match value.get("error") {
                    Some(error) => Err(error.clone()),
                    None => Ok(value.get("result").cloned().unwrap_or(Value::Null)),
                };
            }
        }
    }

    /// A request of the plugin's is refused (no person is asked here), but a `secret/get` of one
    /// of [`WebRun::secrets`]; a notice is kept.
    fn asked_or_told(&mut self, value: Value) {
        let name = value["params"]["name"].as_str().unwrap_or_default();
        if let (Some(id), Some(secret)) = (value.get("id"), self.secrets.get(name))
            && value["method"] == "secret/get"
        {
            let answer = json!({"jsonrpc": "2.0", "id": id, "result": {"value": secret}});
            self.line(&answer);
        } else if let Some(id) = value.get("id") {
            let refusal = json!({"jsonrpc": "2.0", "id": id,
                "error": {"code": -32601, "message": "not in this test"}});
            self.line(&refusal);
        } else {
            self.told.push(value);
        }
    }

    /// The notices told so far and within `wait`.
    pub fn notices(&mut self, wait: Duration) -> Vec<Value> {
        let until = Instant::now() + wait;
        loop {
            let left = until.saturating_duration_since(Instant::now());
            match self.lines.recv_timeout(left) {
                Ok(value) if value.get("method").is_some() => self.asked_or_told(value),
                Ok(_) => {}
                Err(RecvTimeoutError::Timeout | RecvTimeoutError::Disconnected) => break,
            }
        }
        std::mem::take(&mut self.told)
    }
}

impl Drop for WebRun {
    fn drop(&mut self) {
        let _ = writeln!(
            self.input,
            r#"{{"jsonrpc":"2.0","id":0,"method":"shutdown"}}"#
        );
        let _ = self.input.flush();
        let until = Instant::now() + Duration::from_secs(5);
        while Instant::now() < until {
            if matches!(self.child.try_wait(), Ok(Some(_))) {
                return;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// The notices' methods, in order (`items/changed`, `log/lines`).
#[must_use]
pub fn methods(notices: &[Value]) -> Vec<String> {
    notices
        .iter()
        .filter_map(|notice| notice.get("method").and_then(Value::as_str))
        .map(str::to_owned)
        .collect()
}
