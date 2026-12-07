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
/// The most a legacy session's end (`DELETE`) may take: within what a call leaves for ending
/// its server after the request (`ENDING` in `main.rs`).
const SESSION_END: Duration = Duration::from_secs(1);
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
    /// A call: the tool cannot be called this way (why, in the specification's terms).
    NotCallable(String),
    /// A call: the server asks for input this client does not give (`input_required`).
    WantsInput,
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

/// A configuration with its values filled in: what is started or reached.
enum Filled {
    Stdio(Start),
    Http {
        url: String,
        headers: Vec<(String, String)>,
    },
}

/// Fills in `reach`'s values as the agent does; why not when it cannot be spoken to, or names
/// values the environment does not have. The one place a probe and a call read a configuration.
fn filled(reach: &Reach, context: &Context<'_>) -> Result<Filled, Failure> {
    let mut missing = BTreeSet::new();
    let mut fill =
        |text: &str| expand(text, context.style, context.home, context.env, &mut missing);
    let filled = match reach {
        Reach::Stdio {
            command,
            args,
            env,
            cwd,
        } => Filled::Stdio(Start {
            command: fill(command),
            args: args.iter().map(|arg| fill(arg)).collect(),
            env: env
                .iter()
                .map(|(name, value)| (name.clone(), fill(value)))
                .collect(),
            cwd: cwd.as_ref().map(|cwd| fill(cwd)),
        }),
        Reach::Http { url, headers } => Filled::Http {
            url: fill(url),
            headers: headers
                .iter()
                .map(|(name, value)| (name.clone(), fill(value)))
                .collect(),
        },
        Reach::Sse { .. } => return Err(Failure::NotSpoken("sse".to_owned())),
        Reach::Other { kind } => return Err(Failure::NotSpoken(kind.clone())),
        Reach::Missing => return Err(Failure::NotSpoken("?".to_owned())),
    };
    if missing.is_empty() {
        Ok(filled)
    } else {
        Err(Failure::Missing(missing.into_iter().collect()))
    }
}

/// Probes the server `reach` names, taking at most `context.within` in all.
pub fn probe(reach: &Reach, context: &Context<'_>) -> Probed {
    let deadline = Instant::now() + context.within;
    let result = filled(reach, context).and_then(|filled| match filled {
        Filled::Stdio(start) => probe_stdio(&start, context, deadline),
        Filled::Http { url, headers } => {
            Http::new(&url, headers, context).and_then(|http| http.probe(context, deadline))
        }
    });
    match result {
        Ok(description) => Probed::Ready(description),
        Err(Failure::Status(401, _)) => Probed::SignIn,
        Err(failure) => Probed::Failed(failure),
    }
}

/// What a call of a tool brought back.
#[derive(Debug, Clone, PartialEq)]
pub enum Called {
    /// The server's `result`: its `content`, `structuredContent`, `isError`.
    Done(Value),
    /// Nothing done: the request did not go, or the server answered that it did not do it (a
    /// JSON-RPC error, an HTTP status under 500, wanting input).
    Failed(Failure),
    /// The request went, and no answer came that says what became of it: the tool may have
    /// run (no answer in time, the server ended, an answer that is not MCP, HTTP 5xx).
    Unsure(Failure),
    /// HTTP 401: the server wants a sign-in the agent does its own way.
    SignIn,
}

/// Calls `tool` (as the last probe kept it) of the server `reach` names with `arguments`, in
/// `era` (the one that probe found), taking at most `context.within` in all. Past it the request
/// is cancelled: `notifications/cancelled` over stdio, the request closed over HTTP.
pub fn call(
    reach: &Reach,
    context: &Context<'_>,
    era: &str,
    tool: &Tool,
    arguments: &Value,
) -> Called {
    let deadline = Instant::now() + context.within;
    let mut params = json!({"name": tool.name, "arguments": arguments});
    if era == MODERN {
        params["_meta"] = modern_meta(context.client_version);
    }
    // Set once `tools/call` is tried: from then on the tool may have run.
    let mut asked = false;
    let result = filled(reach, context).and_then(|filled| match filled {
        Filled::Stdio(start) => call_stdio(&start, context, era, params, deadline, &mut asked),
        Filled::Http { url, headers } => {
            let extra = if era == MODERN {
                call_headers(tool, arguments).map_err(Failure::NotCallable)?
            } else {
                Vec::new()
            };
            Http::new(&url, headers, context)
                .and_then(|http| http.call(context, era, params, extra, deadline, &mut asked))
        }
    });
    match result.and_then(|answer| call_result(&answer)) {
        Ok(result) => Called::Done(result),
        Err(Failure::Status(401, _)) => Called::SignIn,
        Err(failure) if asked && may_have_run(&failure) => Called::Unsure(failure),
        Err(failure) => Called::Failed(failure),
    }
}

/// Whether a tool may have run although its call failed this way, once the request went: not
/// when the server answered that it did not (a JSON-RPC error; a status under 500, as for a
/// request it would not take; wanting input before it goes on).
fn may_have_run(failure: &Failure) -> bool {
    !matches!(
        failure,
        Failure::Refused(_) | Failure::WantsInput | Failure::Status(..=499, _)
    )
}

/// The `result` of a `tools/call` answer; why not when it is an error, not MCP, or asks for
/// input this client does not give (`resultType: "input_required"`, 2026-07-28).
fn call_result(answer: &Value) -> Result<Value, Failure> {
    if let Some((_, message)) = error_of(answer) {
        return Err(Failure::Refused(message));
    }
    let result = answer
        .get("result")
        .filter(|result| result.is_object())
        .ok_or_else(|| Failure::NotMcp("tools/call".to_owned()))?;
    if result.get("resultType").and_then(Value::as_str) == Some("input_required") {
        return Err(Failure::WantsInput);
    }
    Ok(result.clone())
}

/// The bytes `text` takes inside a JSON string as serde_json writes it: `"`, `\`, and the
/// control characters `\b \t \n \f \r` two each, the other control characters six (`\u0001`),
/// the rest as in UTF-8. A bound on a server's words is a bound on the line they go in (UnifyTerm
/// reads 8 MiB at most); counted in UTF-8 bytes, a server's control characters (a terminal's
/// colours) would make it up to six times as long.
#[must_use]
pub fn json_size(text: &str) -> usize {
    text.chars()
        .map(|c| match c {
            '"' | '\\' | '\u{8}' | '\t' | '\n' | '\u{c}' | '\r' => 2,
            c if u32::from(c) < 0x20 => 6,
            c => c.len_utf8(),
        })
        .sum()
}

/// The headers a 2026-07-28 `tools/call` over HTTP carries besides the usual: `Mcp-Name`, and
/// `Mcp-Param-<name>` for each argument whose schema property says `x-mcp-header`. Why not when
/// the tool cannot be called over HTTP: its schema was too big to keep (its headers cannot be
/// known), or an `x-mcp-header` breaks the specification's rules (a client leaves such a tool
/// out).
fn call_headers(tool: &Tool, arguments: &Value) -> Result<Vec<(String, String)>, String> {
    let mut headers = vec![("Mcp-Name".to_owned(), header_value(&tool.name))];
    if tool.schema.is_null() {
        return Err("its input schema was too big to keep, so its headers are not known".into());
    }
    let mut names = BTreeSet::new();
    let mut reached = 0;
    param_headers(
        &tool.schema,
        Some(arguments),
        &mut names,
        &mut reached,
        &mut headers,
    )?;
    // Every `x-mcp-header` must be reached through `properties` alone.
    if reached != marks_in(&tool.schema) {
        return Err("an x-mcp-header is not reached through properties alone".into());
    }
    Ok(headers)
}

/// The `Mcp-Param-*` headers of `schema`'s properties (and theirs, through `properties`), the
/// values from `arguments` at the same place.
fn param_headers(
    schema: &Value,
    arguments: Option<&Value>,
    names: &mut BTreeSet<String>,
    reached: &mut usize,
    headers: &mut Vec<(String, String)>,
) -> Result<(), String> {
    let Some(properties) = schema.get("properties").and_then(Value::as_object) else {
        return Ok(());
    };
    for (key, property) in properties {
        let value = arguments.and_then(|arguments| arguments.get(key));
        if let Some(mark) = property.get("x-mcp-header") {
            *reached += 1;
            let name = mark.as_str().unwrap_or_default();
            if name.is_empty() || !name.chars().all(is_token_char) {
                return Err(format!("x-mcp-header {mark} is not a header name"));
            }
            if !names.insert(name.to_ascii_lowercase()) {
                return Err(format!("x-mcp-header {name:?} is given twice"));
            }
            let kind = property.get("type").and_then(Value::as_str);
            if !matches!(kind, Some("string" | "integer" | "boolean")) {
                return Err(format!(
                    "x-mcp-header {name:?} is on a property that is not a string, an integer or true or false"
                ));
            }
            let text = match value {
                None | Some(Value::Null) => None,
                Some(Value::String(text)) => Some(text.clone()),
                Some(Value::Number(number)) if number.is_i64() || number.is_u64() => {
                    Some(number.to_string())
                }
                Some(Value::Bool(flag)) => Some(flag.to_string()),
                Some(other) => {
                    return Err(format!(
                        "the argument {key:?} ({other}) is not what x-mcp-header {name:?} takes"
                    ));
                }
            };
            if let Some(text) = text {
                headers.push((format!("Mcp-Param-{name}"), header_value(&text)));
            }
        }
        param_headers(property, value, names, reached, headers)?;
    }
    Ok(())
}

/// How many `x-mcp-header` keys `schema` holds anywhere.
fn marks_in(schema: &Value) -> usize {
    match schema {
        Value::Object(map) => map
            .iter()
            .map(|(key, value)| usize::from(key == "x-mcp-header") + marks_in(value))
            .sum(),
        Value::Array(items) => items.iter().map(marks_in).sum(),
        _ => 0,
    }
}

/// A character of an HTTP token (RFC 9110).
fn is_token_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || "!#$%&'*+-.^_`|~".contains(c)
}

/// A value as a header carries it (2026-07-28's value encoding): as it is when it is plain
/// printable ASCII with no space at either end and does not look like the sentinel; else
/// `=?base64?<standard Base64 of its UTF-8>?=`.
fn header_value(text: &str) -> String {
    let plain = text.chars().all(|c| c == ' ' || c.is_ascii_graphic())
        && text.trim() == text
        && !(text.starts_with("=?base64?") && text.ends_with("?="));
    if plain {
        text.to_owned()
    } else {
        format!("=?base64?{}?=", base64(text.as_bytes()))
    }
}

/// Standard Base64 with padding (RFC 4648).
fn base64(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let n = chunk
            .iter()
            .enumerate()
            .fold(0u32, |n, (at, byte)| n | u32::from(*byte) << (16 - 8 * at));
        for at in 0..4 {
            if at <= chunk.len() {
                out.push(char::from(ALPHABET[(n >> (18 - 6 * at)) as usize & 63]));
            } else {
                out.push('=');
            }
        }
    }
    out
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
        let tool_size =
            json_size(&name) + json_size(&title) + json_size(&description) + schema_size;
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
    let (result, era) = greet_legacy(asker, version, deadline)?;
    let mut description = described(&result, &era);
    // A server with no tools may say so by leaving the capability out.
    if result
        .get("capabilities")
        .is_some_and(|capabilities| capabilities.get("tools").is_some())
    {
        list_tools(asker, &mut description, None, deadline)?;
    }
    Ok(description)
}

/// `initialize` and `notifications/initialized`, as 2025-11-25 and before begin: the
/// initialize result and the version agreed on.
fn greet_legacy(
    asker: &mut dyn Asker,
    version: &str,
    deadline: Instant,
) -> Result<(Value, String), Failure> {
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
    asker.agreed(&era);
    asker.tell("notifications/initialized", json!({}), deadline)?;
    Ok((result.clone(), era))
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
        let tree_ended = cfg!(windows) && matches!(self.child.try_wait(), Ok(None));
        if tree_ended {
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
        // Its tree, or its group (which outlives it); on Windows once is enough.
        if !tree_ended {
            end_pid(self.child.id());
        }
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

/// A call over stdio: the command started, greeted the legacy way when `era` is not the modern
/// one, `tools/call` asked; cancelled when no answer came in time; the command ended.
fn call_stdio(
    start: &Start,
    context: &Context<'_>,
    era: &str,
    params: Value,
    deadline: Instant,
    asked: &mut bool,
) -> Result<Value, Failure> {
    let mut running = Running::start(start)?;
    let greeted = if era == MODERN {
        Ok(())
    } else {
        greet_legacy(&mut running, context.client_version, deadline).map(|_| ())
    };
    let outcome = greeted.and_then(|()| {
        *asked = true;
        let asked = running.ask("tools/call", params, deadline);
        if asked == Err(Failure::NoAnswer) {
            // The specification's way to say a request is no longer wanted.
            let request = running.next_id - 1;
            let _ = running.tell(
                "notifications/cancelled",
                json!({"requestId": request, "reason": "no answer in time"}),
                deadline,
            );
        }
        asked
    });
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
    /// Headers of the next request alone (a call's `Mcp-Name` and `Mcp-Param-*`).
    extra: Vec<(String, String)>,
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
        // No request without an end: each sets its own (the time left, or a session's end's);
        // this is the most any can take.
        let mut config = ureq::Agent::config_builder()
            .http_status_as_error(false)
            .timeout_global(Some(context.within))
            .user_agent(format!("unifyterm-mcp/{}", context.client_version));
        // A server on this machine: never through a proxy (UnifyTerm's or the environment's), where
        // `127.0.0.1` is the proxy's machine.
        if ut_plugin_kit::address::is_loopback(url) {
            config = config.proxy(None);
        } else if let Some(proxy) = context.proxy {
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
            extra: Vec::new(),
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
        for (name, value) in self.headers.iter().chain(&self.extra) {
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
        self.end_session();
        outcome
    }

    /// A call: greeted the legacy way when `era` is not the modern one (a session), `tools/call`
    /// posted with `extra` headers, the session ended. A request past `deadline` is closed: over
    /// HTTP that is the cancel.
    fn call(
        mut self,
        context: &Context<'_>,
        era: &str,
        params: Value,
        extra: Vec<(String, String)>,
        deadline: Instant,
        asked: &mut bool,
    ) -> Result<Value, Failure> {
        let greeted = if era == MODERN {
            Ok(())
        } else {
            LEGACY.clone_into(&mut self.era);
            greet_legacy(&mut self, context.client_version, deadline).map(|_| ())
        };
        let outcome = greeted.and_then(|()| {
            self.extra = extra;
            *asked = true;
            let asked = self.ask("tools/call", params, deadline);
            self.extra.clear();
            asked
        });
        self.end_session();
        outcome
    }

    /// Ends the legacy session, if one was given, within [`SESSION_END`] (a courtesy: the
    /// server ends it by itself in time); a server that does not let a client end one says 405.
    fn end_session(&mut self) {
        if let Some(session) = self.session.take() {
            let _ = self
                .agent
                .delete(&self.url)
                .config()
                .timeout_global(Some(SESSION_END))
                .build()
                .header("Mcp-Session-Id", &session)
                .header("MCP-Protocol-Version", &self.era)
                .call();
        }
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
    fn header_values_are_encoded_as_the_specification_says() {
        // RFC 4648's vectors.
        for (text, encoded) in [
            ("", ""),
            ("f", "Zg=="),
            ("fo", "Zm8="),
            ("foo", "Zm9v"),
            ("foobar", "Zm9vYmFy"),
        ] {
            assert_eq!(base64(text.as_bytes()), encoded);
        }
        assert_eq!(header_value("us-west 1"), "us-west 1");
        // A line break would end the header and start another: encoded.
        assert_eq!(
            header_value("a\r\nX-Injected: 1"),
            format!("=?base64?{}?=", base64(b"a\r\nX-Injected: 1"))
        );
        // The specification's own example.
        assert_eq!(
            header_value("Hello, 世界"),
            "=?base64?SGVsbG8sIOS4lueVjA==?="
        );
        assert_eq!(header_value(" padded"), "=?base64?IHBhZGRlZA==?=");
        assert_eq!(header_value("tab\there"), "=?base64?dGFiCWhlcmU=?=");
        assert_eq!(header_value("=?base64?x?="), "=?base64?PT9iYXNlNjQ/eD89?=");
    }

    #[test]
    fn a_calls_headers_and_the_tools_that_cannot_be_called_over_http() {
        let tool = |schema: Value| Tool {
            name: "tagged".into(),
            schema,
            ..Tool::default()
        };
        let good = tool(json!({"type": "object", "properties": {
            "region": {"type": "string", "x-mcp-header": "Region"},
            "count": {"type": "integer", "x-mcp-header": "Count"},
            "flag": {"type": "boolean", "x-mcp-header": "Flag"},
            "inner": {"type": "object", "properties": {"zone": {"type": "string", "x-mcp-header": "Zone"}}},
            "note": {"type": "string"}}}));
        let headers = call_headers(
            &good,
            &json!({"region": "Zürich", "count": 3, "flag": false, "inner": {"zone": "b"}, "note": "x"}),
        )
        .expect("callable");
        let headers: BTreeMap<String, String> = headers.into_iter().collect();
        assert_eq!(headers["Mcp-Name"], "tagged");
        assert_eq!(headers["Mcp-Param-Region"], "=?base64?WsO8cmljaA==?=");
        assert_eq!(headers["Mcp-Param-Count"], "3");
        assert_eq!(headers["Mcp-Param-Flag"], "false");
        assert_eq!(headers["Mcp-Param-Zone"], "b");
        assert_eq!(headers.len(), 5, "note carries none: {headers:?}");
        // Missing or null: no header.
        let headers = call_headers(&good, &json!({"region": null})).expect("callable");
        assert_eq!(headers.len(), 1, "{headers:?}");
        // Not callable over HTTP.
        let breaks = [
            json!({"properties": {"a": {"type": "string", "x-mcp-header": ""}}}),
            json!({"properties": {"a": {"type": "string", "x-mcp-header": "Two words"}}}),
            json!({"properties": {"a": {"type": "string", "x-mcp-header": "Same"}, "b": {"type": "string", "x-mcp-header": "same"}}}),
            json!({"properties": {"a": {"type": "number", "x-mcp-header": "N"}}}),
            json!({"properties": {"a": {"type": "array", "items": {"type": "string", "x-mcp-header": "I"}}}}),
            json!({"oneOf": [{"properties": {"a": {"type": "string", "x-mcp-header": "O"}}}]}),
            Value::Null,
        ];
        for schema in breaks {
            assert!(
                call_headers(&tool(schema.clone()), &json!({})).is_err(),
                "{schema}"
            );
        }
        let wrong_kind = call_headers(&good, &json!({"count": "three"}));
        assert!(
            wrong_kind.is_ok(),
            "a string for an integer goes as it is: {wrong_kind:?}"
        );
        assert!(
            call_headers(&good, &json!({"count": [3]})).is_err(),
            "a list cannot"
        );
    }

    #[test]
    fn a_texts_json_size_is_what_serde_json_writes() {
        let written = |text: &str| serde_json::to_string(text).expect("written").len() - 2;
        for code in 0..0x80_u32 {
            let text = char::from_u32(code).expect("a char").to_string();
            assert_eq!(json_size(&text), written(&text), "U+{code:04X}");
        }
        let mixed = "a\"\\\u{1}\u{1b}[31mred\u{1b}[0m\n\t\u{8}\u{c}\r\u{7f}é字😀";
        assert_eq!(json_size(mixed), written(mixed));
    }

    #[test]
    fn the_tools_bound_is_on_what_they_take_as_json() {
        // Descriptions of control characters (a terminal's colours) take six bytes a character.
        let colour = "\u{1b}".repeat(WORDS_MOST);
        let many: Vec<Value> = (0..100)
            .map(|n| json!({"name": format!("t{n}"), "description": colour}))
            .collect();
        let mut into = Description::default();
        let mut size = 0;
        add_tools(&json!({"tools": many}), &mut into, &mut size).expect("a page");
        assert!(into.cut);
        let written = serde_json::to_string(&into.tools).expect("written").len();
        assert!(
            written <= DESCRIPTION_MOST + into.tools.len() * 100,
            "{written} bytes for {} tools",
            into.tools.len()
        );
    }

    #[test]
    fn a_failed_call_may_have_run_unless_the_server_said_it_did_not() {
        for failure in [
            Failure::NoAnswer,
            Failure::Ended("gone".into()),
            Failure::Network("reset".into()),
            Failure::NotMcp("tools/call".into()),
            Failure::Status(500, String::new()),
            Failure::Status(503, String::new()),
        ] {
            assert!(may_have_run(&failure), "{failure:?}");
        }
        for failure in [
            Failure::Refused("no such tool".into()),
            Failure::WantsInput,
            Failure::Status(400, String::new()),
            Failure::Status(404, String::new()),
            Failure::Status(499, String::new()),
        ] {
            assert!(!may_have_run(&failure), "{failure:?}");
        }
    }

    #[test]
    fn a_calls_result_is_read_or_said_why_not() {
        let done = json!({"jsonrpc": "2.0", "id": 1, "result": {"content": []}});
        assert_eq!(call_result(&done), Ok(json!({"content": []})));
        let error = json!({"jsonrpc": "2.0", "id": 1, "error": {"code": -32602, "message": "no such tool"}});
        assert_eq!(
            call_result(&error),
            Err(Failure::Refused("no such tool".into()))
        );
        let input = json!({"jsonrpc": "2.0", "id": 1, "result": {"resultType": "input_required"}});
        assert_eq!(call_result(&input), Err(Failure::WantsInput));
        let odd = json!({"jsonrpc": "2.0", "id": 1, "result": "done"});
        assert_eq!(call_result(&odd), Err(Failure::NotMcp("tools/call".into())));
    }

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
