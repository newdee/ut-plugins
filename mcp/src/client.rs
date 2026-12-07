//! A probe of one MCP server: connect, ask who it is and what tools it has, disconnect. Over stdio
//! (a command started and ended here) or Streamable HTTP. Both eras of the protocol: 2026-07-28
//! (`server/discover`, `_meta` on every request) first; a server that answers it with anything but
//! one of the modern errors is asked again as 2025-11-25 and before (`initialize`), as the
//! specification's versioning page says a client does.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::io::{BufRead, BufReader, Read as _, Write as _};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::configs::{Reach, Style, expand};

/// The era asked first.
pub const MODERN: &str = "2026-07-28";
/// The era offered in `initialize`; a server may answer with an older one it speaks.
pub const LEGACY: &str = "2025-11-25";
/// The modern errors (`-32020` header mismatch, `-32021` a capability missing, `-32022` a version
/// not spoken): a server that gives one speaks the modern era, and is not asked again as legacy.
const MODERN_ERRORS: [i64; 3] = [-32020, -32021, -32022];
/// The most tools kept of one server, pages of them read, and bytes of one tool's schema.
pub const TOOLS_MOST: usize = 1000;
const PAGES_MOST: usize = 50;
pub const SCHEMA_MOST: usize = 64 * 1024;
/// The most bytes of one answer (a line over stdio, a body over HTTP).
const ANSWER_MOST: u64 = 16 * 1024 * 1024;
/// The most of a name, title or version a server gives that is kept (characters); a tool's name
/// longer than this is no MCP name (the specification: at most 128), and the tool is left out.
const NAME_MOST: usize = 200;
/// The most of each of a server's own texts that is kept (characters): its description, its
/// instructions, a tool's description.
const WORDS_MOST: usize = 32 * 1024;
/// The most of a description's tools kept in all (bytes, their texts and schemas): the tools past
/// it are left out, as past [`TOOLS_MOST`]. What is kept is shown and given whole, and UnifyTerm
/// reads a plugin's line of 8 MiB at most.
const DESCRIPTION_MOST: usize = 2 * 1024 * 1024;
/// The last lines a command wrote to its errors, kept for a reason.
const SAID_LINES: usize = 20;
/// The most of one line of a command's errors that is kept (bytes): the rest is passed over.
const SAID_LINE_MOST: usize = 1000;
/// The lines of a command's output read ahead of the probe, at most.
const LINES_WAITING: usize = 4;
/// The longest the modern question waits before the legacy one is asked of a command that has
/// not answered it: a server of an older era may say nothing to a method it does not know.
const MODERN_WAIT: Duration = Duration::from_secs(5);
/// How long a command has to end once its input is closed, before it is ended.
const END_WAIT: Duration = Duration::from_secs(2);

/// The commands started and not yet ended, by process id: the plugin ends them all when it is
/// told to end ([`end_all`]), so a probe cut short leaves nothing behind.
static LIVE: Mutex<BTreeSet<u32>> = Mutex::new(BTreeSet::new());

/// Ends every command a probe started and has not ended.
pub fn end_all() {
    let live: Vec<u32> = std::mem::take(&mut *LIVE.lock().unwrap_or_else(PoisonError::into_inner))
        .into_iter()
        .collect();
    for pid in live {
        end_pid(pid);
    }
}

/// What a server said of itself.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Description {
    /// The protocol version it answered in.
    pub era: String,
    #[serde(default)]
    pub name: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub title: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub version: String,
    /// `serverInfo.description` (2025-11-25): the protocol's own name for it.
    #[allow(clippy::struct_field_names)]
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    /// What the server tells a client about using it.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub instructions: String,
    #[serde(default)]
    pub tools: Vec<Tool>,
    /// More tools than [`TOOLS_MOST`]: the rest left out.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub cut: bool,
}

/// One of its tools, as `tools/list` gave it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Tool {
    pub name: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub title: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    /// Its input schema; null when it was over [`SCHEMA_MOST`].
    #[serde(default)]
    pub schema: Value,
    /// The server's own hints, only when it gave them (untrusted).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub read_only: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub destructive: Option<bool>,
}

/// Why a probe failed: the plugin's words come from these ([`crate::words`]); a library's reason
/// is quoted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Failure {
    /// The command did not start.
    NotStarted(String),
    /// No answer in time.
    NoAnswer,
    /// The command ended: the last of what it wrote to its errors.
    Ended(String),
    /// It answered with an error: its message.
    Refused(String),
    /// HTTP: the status, and the start of the body.
    Status(u16, String),
    /// The address could not be reached.
    Network(String),
    /// It answered something that is not MCP.
    NotMcp(String),
    /// The configuration asks for something this plugin does not do: `sse`, `ws`, nothing to start.
    NotSpoken(String),
    /// Values the configuration names but the environment does not have.
    Missing(Vec<String>),
}

/// What a probe found.
#[derive(Debug, Clone, PartialEq)]
pub enum Probed {
    Ready(Description),
    Failed(Failure),
    /// HTTP 401: the server wants a sign-in the agent does its own way.
    SignIn,
}

/// What a probe needs besides the configuration.
pub struct Context<'a> {
    pub style: Style,
    pub home: &'a Path,
    pub env: &'a dyn Fn(&str) -> Option<String>,
    pub within: Duration,
    pub client_version: &'a str,
    /// A proxy for HTTP, as UnifyTerm gives it.
    pub proxy: Option<&'a str>,
}

/// The values a reason must never show: every environment value and header value of the
/// configuration as filled in (a key is one of them), longest first.
pub fn secrets_of(reach: &Reach, context: &Context<'_>) -> Vec<String> {
    let mut missing = BTreeSet::new();
    let fill = |text: &str, missing: &mut BTreeSet<String>| {
        expand(text, context.style, context.home, context.env, missing)
    };
    let mut secrets: Vec<String> =
        match reach {
            Reach::Stdio { env, .. } => env
                .values()
                .map(|value| fill(value, &mut missing))
                .collect(),
            Reach::Http { url, headers } => {
                let mut values: Vec<String> = headers
                    .values()
                    .map(|value| fill(value, &mut missing))
                    .flat_map(|value| {
                        // `Bearer key`: the key alone too, should a reason quote only it.
                        let key = value.split_whitespace().last().map(str::to_owned);
                        [Some(value), key]
                    })
                    .flatten()
                    .collect();
                let url = fill(url, &mut missing);
                if let Some(query) = url.split_once('?').map(|(_, query)| query.to_owned()) {
                    values.extend(query.split('&').filter_map(|pair| {
                        pair.split_once('=').map(|(_, value)| value.to_owned())
                    }));
                }
                values.extend(crate::configs::key_parts(&url));
                values.push(url);
                values
            }
            Reach::Sse { .. } | Reach::Other { .. } | Reach::Missing => Vec::new(),
        };
    // A value of a few letters would cut ordinary words out of a reason.
    secrets.retain(|secret| secret.chars().count() >= 4);
    secrets.sort_by_key(|secret| std::cmp::Reverse(secret.len()));
    secrets.dedup();
    secrets
}

/// Probes the server `reach` names, taking at most `context.within` in all.
pub fn probe(reach: &Reach, context: &Context<'_>) -> Probed {
    let deadline = Instant::now() + context.within;
    let mut missing = BTreeSet::new();
    let mut fill =
        |text: &str| expand(text, context.style, context.home, context.env, &mut missing);
    let result = match reach {
        Reach::Stdio {
            command,
            args,
            env,
            cwd,
        } => {
            let command = fill(command);
            let args: Vec<String> = args.iter().map(|arg| fill(arg)).collect();
            let env: BTreeMap<String, String> = env
                .iter()
                .map(|(name, value)| (name.clone(), fill(value)))
                .collect();
            let cwd = cwd.as_ref().map(|cwd| fill(cwd));
            if !missing.is_empty() {
                return Probed::Failed(Failure::Missing(missing.into_iter().collect()));
            }
            let start = Start {
                command,
                args,
                env,
                cwd,
            };
            probe_stdio(&start, context, deadline)
        }
        Reach::Http { url, headers } => {
            let url = fill(url);
            let headers: Vec<(String, String)> = headers
                .iter()
                .map(|(name, value)| (name.clone(), fill(value)))
                .collect();
            if !missing.is_empty() {
                return Probed::Failed(Failure::Missing(missing.into_iter().collect()));
            }
            match Http::new(&url, headers, context) {
                Ok(http) => http.probe(context, deadline),
                Err(failure) => Err(failure),
            }
        }
        Reach::Sse { .. } => Err(Failure::NotSpoken("sse".to_owned())),
        Reach::Other { kind } => Err(Failure::NotSpoken(kind.clone())),
        Reach::Missing => Err(Failure::NotSpoken("?".to_owned())),
    };
    match result {
        Ok(description) => Probed::Ready(description),
        Err(Failure::Status(401, _)) => Probed::SignIn,
        Err(failure) => Probed::Failed(failure),
    }
}

fn client_info(version: &str) -> Value {
    json!({"name": "unifyterm-mcp", "title": "UnifyTerm MCP servers", "version": version})
}

/// The modern era's `_meta` of every request.
fn modern_meta(version: &str) -> Value {
    json!({
        "io.modelcontextprotocol/protocolVersion": MODERN,
        "io.modelcontextprotocol/clientCapabilities": {},
        "io.modelcontextprotocol/clientInfo": client_info(version)
    })
}

fn text_at(value: &Value, key: &str) -> String {
    value
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned()
}

/// A server's text at `key`, at most `most` characters (cut with `…`).
fn said_at(value: &Value, key: &str, most: usize) -> String {
    ut_plugin_kit::text::shortened(&text_at(value, key), most)
}

/// Reads a description from a modern `server/discover` result or a legacy `initialize` result.
fn described(result: &Value, era: &str) -> Description {
    let info = result
        .get("serverInfo")
        .or_else(|| {
            result
                .get("_meta")
                .and_then(|meta| meta.get("io.modelcontextprotocol/serverInfo"))
        })
        .cloned()
        .unwrap_or(Value::Null);
    Description {
        era: era.to_owned(),
        name: said_at(&info, "name", NAME_MOST),
        title: said_at(&info, "title", NAME_MOST),
        version: said_at(&info, "version", NAME_MOST),
        description: said_at(&info, "description", WORDS_MOST),
        instructions: said_at(result, "instructions", WORDS_MOST),
        tools: Vec::new(),
        cut: false,
    }
}

/// Adds a page of `tools/list` to `into`, `size` the bytes of its tools so far: its next cursor,
/// if any.
fn add_tools(
    page: &Value,
    into: &mut Description,
    size: &mut usize,
) -> Result<Option<String>, Failure> {
    let Some(tools) = page.get("tools").and_then(Value::as_array) else {
        return Err(Failure::NotMcp("tools/list".to_owned()));
    };
    for tool in tools {
        let name = text_at(tool, "name");
        if name.is_empty() {
            continue;
        }
        if name.chars().count() > NAME_MOST {
            into.cut = true;
            continue;
        }
        if into.tools.len() >= TOOLS_MOST {
            into.cut = true;
            return Ok(None);
        }
        let schema = tool.get("inputSchema").cloned().unwrap_or(Value::Null);
        let schema_size = schema.to_string().len();
        let (schema, schema_size) = if schema_size > SCHEMA_MOST {
            (Value::Null, 0)
        } else {
            (schema, schema_size)
        };
        let hint = |key: &str| {
            tool.get("annotations")
                .and_then(|notes| notes.get(key))
                .and_then(Value::as_bool)
        };
        let title = Some(said_at(tool, "title", NAME_MOST))
            .filter(|title| !title.is_empty())
            .or_else(|| {
                tool.get("annotations")
                    .map(|notes| said_at(notes, "title", NAME_MOST))
                    .filter(|title| !title.is_empty())
            })
            .unwrap_or_default();
        let description = said_at(tool, "description", WORDS_MOST);
        let tool_size = name.len() + title.len() + description.len() + schema_size;
        if *size + tool_size > DESCRIPTION_MOST {
            into.cut = true;
            return Ok(None);
        }
        *size += tool_size;
        into.tools.push(Tool {
            name,
            title,
            description,
            schema,
            read_only: hint("readOnlyHint"),
            destructive: hint("destructiveHint"),
        });
    }
    Ok(page
        .get("nextCursor")
        .and_then(Value::as_str)
        .filter(|cursor| !cursor.is_empty())
        .map(str::to_owned))
}

/// An error answer's code and message.
fn error_of(answer: &Value) -> Option<(i64, String)> {
    let error = answer.get("error")?;
    Some((
        error
            .get("code")
            .and_then(Value::as_i64)
            .unwrap_or_default(),
        text_at(error, "message"),
    ))
}

/// One of the two ways to ask a server: a JSON-RPC request answered, or why not.
trait Asker {
    /// Asks `method` and gives its whole answer (`result` or `error`).
    fn ask(&mut self, method: &str, params: Value, deadline: Instant) -> Result<Value, Failure>;
    /// Says `method` (no answer).
    fn tell(&mut self, method: &str, params: Value, deadline: Instant) -> Result<(), Failure>;
    /// The version `initialize` agreed on: the requests after it name it (HTTP's header).
    fn agreed(&mut self, _era: &str) {}
}

/// How it went with the modern era: spoken, not spoken (ask the legacy way), or failed.
enum Modern {
    Spoken(Description),
    NotSpoken,
}

/// `server/discover` and `tools/list` as 2026-07-28 asks them.
fn ask_modern(asker: &mut dyn Asker, version: &str, deadline: Instant) -> Result<Modern, Failure> {
    let meta = modern_meta(version);
    let answer = asker.ask("server/discover", json!({"_meta": meta}), deadline)?;
    if let Some((code, message)) = error_of(&answer) {
        return if MODERN_ERRORS.contains(&code) {
            Err(Failure::Refused(message))
        } else {
            Ok(Modern::NotSpoken)
        };
    }
    let Some(result) = answer.get("result") else {
        return Ok(Modern::NotSpoken);
    };
    let speaks = result
        .get("supportedVersions")
        .and_then(Value::as_array)
        .is_some_and(|versions| versions.iter().any(|v| v.as_str() == Some(MODERN)));
    if !speaks {
        return Ok(Modern::NotSpoken);
    }
    let mut description = described(result, MODERN);
    list_tools(asker, &mut description, Some(&meta), deadline)?;
    Ok(Modern::Spoken(description))
}

/// `initialize`, `notifications/initialized`, then `tools/list` as 2025-11-25 and before ask them.
fn ask_legacy(
    asker: &mut dyn Asker,
    version: &str,
    deadline: Instant,
) -> Result<Description, Failure> {
    let answer = asker.ask(
        "initialize",
        json!({"protocolVersion": LEGACY, "capabilities": {}, "clientInfo": client_info(version)}),
        deadline,
    )?;
    if let Some((_, message)) = error_of(&answer) {
        return Err(Failure::Refused(message));
    }
    let Some(result) = answer.get("result") else {
        return Err(Failure::NotMcp("initialize".to_owned()));
    };
    let era = text_at(result, "protocolVersion");
    if era.is_empty() {
        return Err(Failure::NotMcp("initialize".to_owned()));
    }
    let mut description = described(result, &era);
    asker.agreed(&era);
    asker.tell("notifications/initialized", json!({}), deadline)?;
    // A server with no tools may say so by leaving the capability out.
    if result
        .get("capabilities")
        .is_some_and(|capabilities| capabilities.get("tools").is_some())
    {
        list_tools(asker, &mut description, None, deadline)?;
    }
    Ok(description)
}

fn list_tools(
    asker: &mut dyn Asker,
    description: &mut Description,
    meta: Option<&Value>,
    deadline: Instant,
) -> Result<(), Failure> {
    let mut cursor: Option<String> = None;
    let mut size = 0;
    for _ in 0..PAGES_MOST {
        let mut params = json!({});
        if let Some(meta) = meta {
            params["_meta"] = meta.clone();
        }
        if let Some(cursor) = &cursor {
            params["cursor"] = json!(cursor);
        }
        let answer = asker.ask("tools/list", params, deadline)?;
        if let Some((_, message)) = error_of(&answer) {
            return Err(Failure::Refused(message));
        }
        let Some(page) = answer.get("result") else {
            return Err(Failure::NotMcp("tools/list".to_owned()));
        };
        cursor = add_tools(page, description, &mut size)?;
        if cursor.is_none() {
            return Ok(());
        }
    }
    description.cut = true;
    Ok(())
}

/// A command and how it is started.
#[derive(Debug, Clone)]
struct Start {
    command: String,
    args: Vec<String>,
    env: BTreeMap<String, String>,
    cwd: Option<String>,
}

/// A command found on `PATH` as Windows finds one: with each of `PATHEXT`'s endings (`npx` is
/// `npx.cmd`), which Rust's own search does not try. Elsewhere, and for a path, as it is.
fn program_path(command: &str, env: &BTreeMap<String, String>) -> PathBuf {
    let given = PathBuf::from(command);
    if !cfg!(windows) || given.components().count() > 1 || given.extension().is_some() {
        return given;
    }
    let path = env
        .get("PATH")
        .cloned()
        .or_else(|| std::env::var("PATH").ok())
        .unwrap_or_default();
    let endings = std::env::var("PATHEXT").unwrap_or_else(|_| ".COM;.EXE;.BAT;.CMD".to_owned());
    for dir in std::env::split_paths(&path) {
        for ending in endings.split(';').filter(|ending| !ending.is_empty()) {
            let candidate = dir.join(format!("{command}{}", ending.to_ascii_lowercase()));
            if candidate.is_file() {
                return candidate;
            }
        }
    }
    given
}

/// A started command: its input, its output's lines, the last of its errors.
struct Running {
    child: Child,
    input: Option<ChildStdin>,
    lines: Receiver<String>,
    said: Arc<Mutex<VecDeque<String>>>,
    /// Ends when the command's errors are all read.
    errors_read: Receiver<()>,
    next_id: i64,
}

impl Running {
    fn start(start: &Start) -> Result<Self, Failure> {
        let mut command = Command::new(program_path(&start.command, &start.env));
        command
            .args(&start.args)
            .envs(&start.env)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        if let Some(cwd) = &start.cwd {
            command.current_dir(cwd);
        }
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt as _;
            // No console window of its own.
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            command.creation_flags(CREATE_NO_WINDOW);
        }
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt as _;
            // A group of its own: its children end with it.
            command.process_group(0);
        }
        let mut child = command
            .spawn()
            .map_err(|error| Failure::NotStarted(format!("{}: {error}", start.command)))?;
        LIVE.lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(child.id());
        let input = child.stdin.take();
        let output = child.stdout.take();
        let errors = child.stderr.take();
        // At most LINES_WAITING lines read ahead: a command that writes faster than it is read
        // waits, and costs no more memory.
        let (send, lines) = std::sync::mpsc::sync_channel(LINES_WAITING);
        if let Some(output) = output {
            std::thread::spawn(move || {
                let mut reader = BufReader::new(output);
                loop {
                    let mut line = Vec::new();
                    match (&mut reader).take(ANSWER_MOST).read_until(b'\n', &mut line) {
                        Ok(0) | Err(_) => return,
                        Ok(_) => {
                            if line.last() != Some(&b'\n') && line.len() as u64 >= ANSWER_MOST {
                                // A line longer than any answer: not MCP; stop reading.
                                return;
                            }
                            if send
                                .send(String::from_utf8_lossy(&line).into_owned())
                                .is_err()
                            {
                                return;
                            }
                        }
                    }
                }
            });
        }
        let said = Arc::new(Mutex::new(VecDeque::new()));
        let (errors_done, errors_read) = std::sync::mpsc::channel::<()>();
        if let Some(errors) = errors {
            let said = Arc::clone(&said);
            std::thread::spawn(move || {
                // Dropped at the end: the errors are all read.
                let _done = errors_done;
                keep_said(errors, &said);
            });
        }
        Ok(Self {
            child,
            input,
            lines,
            said,
            errors_read,
            next_id: 1,
        })
    }

    /// The last of what it wrote to its errors: once it ended, all of it (the thread reading
    /// them may be a moment behind the end; a child of its own holding them open, not long).
    fn said(&self) -> String {
        let _ = self.errors_read.recv_timeout(Duration::from_millis(500));
        let said = self.said.lock().unwrap_or_else(PoisonError::into_inner);
        said.iter()
            .rev()
            .take(3)
            .rev()
            .cloned()
            .collect::<Vec<_>>()
            .join(" / ")
    }

    fn send(&mut self, message: &Value) -> Result<(), Failure> {
        let Some(input) = self.input.as_mut() else {
            return Err(Failure::Ended(String::new()));
        };
        let mut line = message.to_string();
        line.push('\n');
        if input
            .write_all(line.as_bytes())
            .and_then(|()| input.flush())
            .is_err()
        {
            return Err(Failure::Ended(self.said()));
        }
        Ok(())
    }

    /// Ends it and every process it started. On Windows at once, while it still runs: a process
    /// that ended takes the way to its children with it (`taskkill /T` finds them through it),
    /// so a server that ends by itself when its input closes would leave them. Elsewhere its
    /// input closed, [`END_WAIT`] to end, then its process group (which outlives it) ended.
    fn end(mut self) {
        if cfg!(windows) && matches!(self.child.try_wait(), Ok(None)) {
            end_pid(self.child.id());
        }
        self.input.take();
        let until = Instant::now() + END_WAIT;
        while Instant::now() < until {
            if matches!(self.child.try_wait(), Ok(Some(_))) {
                break;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        end_pid(self.child.id());
        let _ = self.child.kill();
        let _ = self.child.wait();
        LIVE.lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&self.child.id());
    }
}

/// Reads a server's errors to their end, keeping the last [`SAID_LINES`] lines, each cut to
/// [`SAID_LINE_MOST`] bytes: a server that writes without a line break costs no more memory.
fn keep_said(errors: impl std::io::Read, said: &Mutex<VecDeque<String>>) {
    let mut reader = BufReader::new(errors);
    loop {
        let mut line = Vec::new();
        match (&mut reader)
            .take(SAID_LINE_MOST as u64)
            .read_until(b'\n', &mut line)
        {
            Ok(0) | Err(_) => return,
            Ok(_) => {}
        }
        if line.last() != Some(&b'\n') && line.len() >= SAID_LINE_MOST {
            // Cut: the rest of the line is passed over, not kept.
            if reader.skip_until(b'\n').is_err() {
                return;
            }
        }
        let line = String::from_utf8_lossy(&line).trim().to_owned();
        if line.is_empty() {
            continue;
        }
        let mut said = said.lock().unwrap_or_else(PoisonError::into_inner);
        if said.len() == SAID_LINES {
            said.pop_front();
        }
        said.push_back(line);
    }
}

/// Ends a command and every process it started (`npx` starts `node`): `taskkill /T` on Windows,
/// its process group elsewhere.
fn end_pid(pid: u32) {
    let pid = pid.to_string();
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt as _;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let _ = Command::new("taskkill")
            .args(["/T", "/F", "/PID", &pid])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW)
            .status();
    }
    #[cfg(unix)]
    {
        let _ = Command::new("kill")
            .args(["-KILL", "--", &format!("-{pid}")])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
}

impl Asker for Running {
    fn ask(&mut self, method: &str, params: Value, deadline: Instant) -> Result<Value, Failure> {
        let id = self.next_id;
        self.next_id += 1;
        self.send(&json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}))?;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            let line = match self.lines.recv_timeout(left) {
                Ok(line) => line,
                Err(RecvTimeoutError::Timeout) => return Err(Failure::NoAnswer),
                Err(RecvTimeoutError::Disconnected) => return Err(Failure::Ended(self.said())),
            };
            // A line that is not JSON (some servers print to their output): passed over.
            let Ok(message) = serde_json::from_str::<Value>(line.trim()) else {
                continue;
            };
            if let Some(answer) = answered(&message, id) {
                return Ok(answer);
            }
            if let Some(reply) = reply_to(&message) {
                self.send(&reply)?;
            }
        }
    }

    fn tell(&mut self, method: &str, params: Value, _deadline: Instant) -> Result<(), Failure> {
        self.send(&json!({"jsonrpc": "2.0", "method": method, "params": params}))
    }
}

/// The answer to request `id`, when `message` is it.
fn answered(message: &Value, id: i64) -> Option<Value> {
    let is_answer = message.get("result").is_some() || message.get("error").is_some();
    (is_answer && message.get("id").and_then(Value::as_i64) == Some(id)).then(|| message.clone())
}

/// What to say to a request the server asks of the client (`ping`: nothing wrong; anything else:
/// not something this client does). None for a notification or an answer.
fn reply_to(message: &Value) -> Option<Value> {
    let id = message.get("id")?;
    let method = message.get("method").and_then(Value::as_str)?;
    Some(if method == "ping" {
        json!({"jsonrpc": "2.0", "id": id, "result": {}})
    } else {
        json!({"jsonrpc": "2.0", "id": id, "error": {"code": -32601, "message": "not offered by this client"}})
    })
}

fn probe_stdio(
    start: &Start,
    context: &Context<'_>,
    deadline: Instant,
) -> Result<Description, Failure> {
    let mut running = Running::start(start)?;
    let version = context.client_version;
    let modern_until = deadline.min(Instant::now() + MODERN_WAIT);
    let outcome = match ask_modern(&mut running, version, modern_until) {
        Ok(Modern::Spoken(description)) => Ok(description),
        Err(Failure::Refused(message)) => Err(Failure::Refused(message)),
        Ok(Modern::NotSpoken) | Err(Failure::NoAnswer) => {
            ask_legacy(&mut running, version, deadline)
        }
        Err(Failure::Ended(_)) => {
            // Ended by a method it did not know: started again, asked the legacy way.
            running.end();
            running = Running::start(start)?;
            ask_legacy(&mut running, version, deadline)
        }
        Err(other) => Err(other),
    };
    running.end();
    outcome
}

/// A Streamable HTTP server.
struct Http {
    agent: ureq::Agent,
    url: String,
    headers: Vec<(String, String)>,
    /// The legacy era's session, once `initialize` gave one.
    session: Option<String>,
    /// The version every request names in its header.
    era: String,
    next_id: i64,
}

impl Http {
    fn new(
        url: &str,
        headers: Vec<(String, String)>,
        context: &Context<'_>,
    ) -> Result<Self, Failure> {
        let lower = url.trim().to_ascii_lowercase();
        if !(lower.starts_with("http://") || lower.starts_with("https://")) {
            return Err(Failure::NotSpoken(crate::configs::shown_address(url)));
        }
        let mut config = ureq::Agent::config_builder()
            .http_status_as_error(false)
            .user_agent(format!("unifyterm-mcp/{}", context.client_version));
        if let Some(proxy) = context.proxy {
            let proxy =
                ureq::Proxy::new(proxy).map_err(|error| Failure::Network(error.to_string()))?;
            config = config.proxy(Some(proxy));
        }
        Ok(Self {
            agent: config.build().into(),
            url: url.trim().to_owned(),
            headers,
            session: None,
            era: MODERN.to_owned(),
            next_id: 1,
        })
    }

    /// Posts one message; the answer to `id` when it is a request. (One exchange read in order:
    /// the request, the status, a JSON or an event-stream body.)
    #[allow(clippy::too_many_lines)]
    fn post(
        &mut self,
        message: &Value,
        method: &str,
        id: Option<i64>,
        deadline: Instant,
    ) -> Result<Option<Value>, Failure> {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(Failure::NoAnswer);
        }
        let mut request = self
            .agent
            .post(&self.url)
            .config()
            .timeout_global(Some(left))
            .build()
            .header("Content-Type", "application/json")
            .header("Accept", "application/json, text/event-stream")
            .header("MCP-Protocol-Version", &self.era);
        if self.era == MODERN {
            request = request.header("Mcp-Method", method);
        }
        if let Some(session) = &self.session {
            request = request.header("Mcp-Session-Id", session);
        }
        for (name, value) in &self.headers {
            request = request.header(name, value);
        }
        let mut response =
            request
                .send(message.to_string().as_bytes())
                .map_err(|error| match error {
                    ureq::Error::Timeout(_) => Failure::NoAnswer,
                    other => Failure::Network(other.to_string()),
                })?;
        let status = response.status().as_u16();
        if let Some(session) = response
            .headers()
            .get("mcp-session-id")
            .and_then(|value| value.to_str().ok())
        {
            self.session = Some(session.to_owned());
        }
        let kind = response
            .headers()
            .get("content-type")
            .and_then(|value| value.to_str().ok())
            .unwrap_or_default()
            .to_ascii_lowercase();
        let body = response.body_mut();
        if !(200..300).contains(&status) {
            let text = body
                .with_config()
                .limit(64 * 1024)
                .read_to_string()
                .unwrap_or_default();
            // A modern error is a JSON-RPC answer even on a 400.
            if let (Some(id), Ok(answer)) = (id, serde_json::from_str::<Value>(&text))
                && let Some((code, _)) = error_of(&answer)
                && MODERN_ERRORS.contains(&code)
                && answered(&answer, id).is_some()
            {
                return Ok(Some(answer));
            }
            return Err(Failure::Status(
                status,
                ut_plugin_kit::text::shortened(&ut_plugin_kit::text::one_line(&text), 200),
            ));
        }
        let Some(id) = id else {
            return Ok(None);
        };
        if kind.starts_with("text/event-stream") {
            // Events until the one that answers `id`.
            let reader = BufReader::new(body.with_config().limit(ANSWER_MOST).reader());
            let mut data = String::new();
            for line in reader.lines() {
                let line = line.map_err(|error| {
                    if error.kind() == std::io::ErrorKind::TimedOut {
                        Failure::NoAnswer
                    } else {
                        Failure::Network(error.to_string())
                    }
                })?;
                if let Some(more) = line.strip_prefix("data:") {
                    data.push_str(more.strip_prefix(' ').unwrap_or(more));
                    data.push('\n');
                } else if line.is_empty() && !data.is_empty() {
                    if let Ok(message) = serde_json::from_str::<Value>(data.trim())
                        && let Some(answer) = answered(&message, id)
                    {
                        return Ok(Some(answer));
                    }
                    data.clear();
                }
            }
            if let Ok(message) = serde_json::from_str::<Value>(data.trim())
                && let Some(answer) = answered(&message, id)
            {
                return Ok(Some(answer));
            }
            return Err(Failure::NotMcp(method.to_owned()));
        }
        let text = body
            .with_config()
            .limit(ANSWER_MOST)
            .read_to_string()
            .map_err(|error| Failure::Network(error.to_string()))?;
        let message: Value =
            serde_json::from_str(&text).map_err(|_| Failure::NotMcp(method.to_owned()))?;
        answered(&message, id)
            .map(Some)
            .ok_or_else(|| Failure::NotMcp(method.to_owned()))
    }

    fn probe(mut self, context: &Context<'_>, deadline: Instant) -> Result<Description, Failure> {
        let version = context.client_version;
        let outcome = match ask_modern(&mut self, version, deadline) {
            Ok(Modern::Spoken(description)) => Ok(description),
            // A legacy server refuses a request with no session: a status, not a modern error.
            Ok(Modern::NotSpoken)
            | Err(Failure::Status(400 | 404 | 405 | 406 | 415 | 422, _) | Failure::NotMcp(_)) => {
                LEGACY.clone_into(&mut self.era);
                self.session = None;
                ask_legacy(&mut self, version, deadline)
            }
            Err(other) => Err(other),
        };
        if let Some(session) = self.session.take() {
            // The session ended; a server that does not let a client end one says 405.
            let _ = self
                .agent
                .delete(&self.url)
                .header("Mcp-Session-Id", &session)
                .header("MCP-Protocol-Version", &self.era)
                .call();
        }
        outcome
    }
}

impl Asker for Http {
    fn ask(&mut self, method: &str, params: Value, deadline: Instant) -> Result<Value, Failure> {
        let id = self.next_id;
        self.next_id += 1;
        let message = json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params});
        self.post(&message, method, Some(id), deadline)?
            .ok_or_else(|| Failure::NotMcp(method.to_owned()))
    }

    fn tell(&mut self, method: &str, params: Value, deadline: Instant) -> Result<(), Failure> {
        let message = json!({"jsonrpc": "2.0", "method": method, "params": params});
        self.post(&message, method, None, deadline).map(|_| ())
    }

    fn agreed(&mut self, era: &str) {
        era.clone_into(&mut self.era);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_description_from_either_era() {
        let legacy = described(
            &json!({"protocolVersion": "2025-06-18", "serverInfo": {"name": "docs", "title": "Docs", "version": "1.2", "description": "d"},
                    "instructions": "Use search first."}),
            "2025-06-18",
        );
        assert_eq!(
            (
                legacy.name.as_str(),
                legacy.title.as_str(),
                legacy.version.as_str(),
                legacy.description.as_str(),
                legacy.instructions.as_str()
            ),
            ("docs", "Docs", "1.2", "d", "Use search first.")
        );
        let modern = described(
            &json!({"supportedVersions": [MODERN], "instructions": "i",
                    "_meta": {"io.modelcontextprotocol/serverInfo": {"name": "web", "version": "2"}}}),
            MODERN,
        );
        assert_eq!(
            (
                modern.name.as_str(),
                modern.version.as_str(),
                modern.instructions.as_str()
            ),
            ("web", "2", "i")
        );
    }

    #[test]
    fn tools_keep_their_hints_only_when_given_and_big_schemas_are_left_out() {
        let mut description = Description::default();
        let big = "x".repeat(SCHEMA_MOST + 1);
        let next = add_tools(
            &json!({"tools": [
                {"name": "search", "description": "Finds.", "inputSchema": {"type": "object"},
                 "annotations": {"readOnlyHint": true, "title": "Search"}},
                {"name": "drop", "inputSchema": {"type": "object", "description": big},
                 "annotations": {"destructiveHint": true}},
                {"description": "no name"}
            ], "nextCursor": "p2"}),
            &mut description,
            &mut 0,
        )
        .expect("a page");
        assert_eq!(next.as_deref(), Some("p2"));
        assert_eq!(
            description.tools.len(),
            2,
            "a tool with no name is passed over"
        );
        let search = &description.tools[0];
        assert_eq!(
            (search.title.as_str(), search.read_only, search.destructive),
            ("Search", Some(true), None)
        );
        assert_eq!(description.tools[1].schema, Value::Null, "over the most");
        assert_eq!(description.tools[1].destructive, Some(true));
        assert!(add_tools(&json!({"nope": 1}), &mut description, &mut 0).is_err());
    }

    #[test]
    fn requests_from_the_server_are_answered_and_others_passed_over() {
        let ping =
            reply_to(&json!({"jsonrpc": "2.0", "id": 7, "method": "ping"})).expect("a reply");
        assert_eq!(ping["result"], json!({}));
        let roots = reply_to(&json!({"jsonrpc": "2.0", "id": "r", "method": "roots/list"}))
            .expect("a reply");
        assert_eq!(roots["error"]["code"], -32601);
        assert_eq!(
            reply_to(&json!({"jsonrpc": "2.0", "method": "notifications/message"})),
            None
        );
        assert!(answered(&json!({"id": 3, "result": {}}), 3).is_some());
        assert!(answered(&json!({"id": 3, "result": {}}), 4).is_none());
        assert!(
            answered(&json!({"id": 3, "method": "x"}), 3).is_none(),
            "a request is no answer"
        );
    }

    #[test]
    fn the_secrets_of_a_configuration() {
        let env = |name: &str| (name == "TOKEN").then(|| "tok-12345".to_owned());
        let context = Context {
            style: Style::Braces,
            home: Path::new("/h"),
            env: &env,
            within: Duration::from_secs(1),
            client_version: "0",
            proxy: None,
        };
        let reach = Reach::Http {
            url: "https://me:pw-5678@x/s/Zx9vQ2kLmN4pR7tY1wE3/mcp?api_key=abcdef&x=1".into(),
            headers: BTreeMap::from([("Authorization".into(), "Bearer ${TOKEN}".into())]),
        };
        let secrets = secrets_of(&reach, &context);
        for wanted in [
            "Bearer tok-12345",
            "tok-12345",
            "abcdef",
            "pw-5678",
            "Zx9vQ2kLmN4pR7tY1wE3",
            "https://me:pw-5678@x/s/Zx9vQ2kLmN4pR7tY1wE3/mcp?api_key=abcdef&x=1",
        ] {
            assert!(
                secrets.iter().any(|secret| secret == wanted),
                "{wanted} in {secrets:?}"
            );
        }
        assert!(
            !secrets.iter().any(|secret| secret == "1"),
            "too short to hide"
        );
    }

    #[test]
    fn a_command_on_windows_is_found_with_its_ending() {
        if !cfg!(windows) {
            return;
        }
        let dir = tempfile::tempdir().expect("a folder");
        std::fs::write(dir.path().join("tool.cmd"), "@echo off").expect("written");
        let env = BTreeMap::from([("PATH".to_owned(), dir.path().to_string_lossy().into_owned())]);
        assert_eq!(program_path("tool", &env), dir.path().join("tool.cmd"));
        assert_eq!(program_path("missing", &env), PathBuf::from("missing"));
        assert_eq!(
            program_path("x.exe", &env),
            PathBuf::from("x.exe"),
            "an ending given is kept"
        );
    }

    #[test]
    fn errors_without_a_line_break_cost_no_more_than_a_line() {
        let mut errors = vec![b'x'; 5 * 1024 * 1024];
        errors.extend_from_slice(b"\nfirst\n\n  second  \r\nlast");
        let said = Mutex::new(VecDeque::new());
        keep_said(errors.as_slice(), &said);
        let said = said.into_inner().expect("kept");
        assert_eq!(said.len(), 4);
        assert_eq!(said[0], "x".repeat(SAID_LINE_MOST));
        assert_eq!(
            said.iter().skip(1).collect::<Vec<_>>(),
            ["first", "second", "last"]
        );
    }

    #[test]
    fn a_servers_words_are_kept_within_bounds() {
        let described = described(
            &json!({"protocolVersion": "2025-11-25", "serverInfo": {"name": "n".repeat(500), "version": "1"},
                    "instructions": "i".repeat(WORDS_MOST + 10)}),
            "2025-11-25",
        );
        assert_eq!(
            described.name.chars().count(),
            NAME_MOST + 1,
            "cut, and said so"
        );
        assert!(described.name.ends_with('…'));
        assert_eq!(described.instructions.chars().count(), WORDS_MOST + 1);
        // A name no MCP name is: left out. A long description: cut. Past the whole: left out.
        let mut into = Description::default();
        let mut size = 0;
        let page = json!({"tools": [
            {"name": "n".repeat(NAME_MOST + 1)},
            {"name": "long", "description": "d".repeat(WORDS_MOST * 2)}
        ]});
        assert_eq!(
            add_tools(&page, &mut into, &mut size).expect("a page"),
            None
        );
        assert_eq!(into.tools.len(), 1);
        assert_eq!(into.tools[0].description.chars().count(), WORDS_MOST + 1);
        assert!(
            into.cut,
            "the tool with the long name is left out, and said so"
        );
        let big = json!({"type": "object", "description": "s".repeat(SCHEMA_MOST - 100)});
        let many: Vec<Value> = (0..100)
            .map(|n| json!({"name": format!("t{n}"), "inputSchema": big}))
            .collect();
        let mut into = Description::default();
        let mut size = 0;
        add_tools(&json!({"tools": many}), &mut into, &mut size).expect("a page");
        assert!(into.cut);
        assert!(size <= DESCRIPTION_MOST, "{size}");
        assert_eq!(
            into.tools.len(),
            DESCRIPTION_MOST / (SCHEMA_MOST - 100 + 60)
        );
    }
}
