//! The MCP servers this machine's agents are set up with, read from the agents' own files (only
//! read, never written), and the servers the person added here. Each server is one row: two
//! configurations that reach the same thing (the same command with the same arguments, or the same
//! address) are one server with two sources. A file that is missing is nothing; a file that does
//! not read is told as such, and the other files still count.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use serde_json::Value;
use sha2::{Digest, Sha256};
use ut_plugin_kit::text::one_line;

/// Who a server's configuration belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Agent {
    ClaudeCode,
    ClaudeDesktop,
    Codex,
    Cursor,
    Windsurf,
    VsCode,
    Gemini,
    /// The person, in this plugin's own list.
    You,
}

impl Agent {
    /// Its name: a product's name, the same in every language (`you` is the caller's word).
    pub fn name(self, you: &'static str) -> &'static str {
        match self {
            Self::ClaudeCode => "Claude Code",
            Self::ClaudeDesktop => "Claude Desktop",
            Self::Codex => "Codex",
            Self::Cursor => "Cursor",
            Self::Windsurf => "Windsurf",
            Self::VsCode => "VS Code",
            Self::Gemini => "Gemini CLI",
            Self::You => you,
        }
    }
}

/// How a server is reached, as its configuration says (values as written: `${NAME}` is filled in
/// when it is started, [`expand`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reach {
    /// A command the client starts, spoken to over its input and output.
    Stdio {
        command: String,
        args: Vec<String>,
        env: BTreeMap<String, String>,
        cwd: Option<String>,
    },
    /// Streamable HTTP.
    Http {
        url: String,
        headers: BTreeMap<String, String>,
    },
    /// The HTTP+SSE transport of 2024-11-05: listed, not probed.
    Sse { url: String },
    /// A transport this plugin does not speak (`ws`, or a type it does not know).
    Other { kind: String },
    /// No way to reach it: the configuration gives no command and no address (a known type, or
    /// none, with its command or address missing or empty).
    Missing,
}

impl Reach {
    /// Its transport's word: `stdio`, `http`, `sse`, or what the configuration named.
    pub fn transport(&self) -> &str {
        match self {
            Self::Stdio { .. } => "stdio",
            Self::Http { .. } => "http",
            Self::Sse { .. } => "sse",
            Self::Other { kind } => kind,
            Self::Missing => "?",
        }
    }

    /// What a person may see of it: the command's program alone (its arguments may hold a key),
    /// or the address without its user, password, query and fragment.
    pub fn shown(&self) -> String {
        match self {
            Self::Stdio { command, .. } => Path::new(command).file_name().map_or_else(
                || command.clone(),
                |name| name.to_string_lossy().into_owned(),
            ),
            Self::Http { url, .. } | Self::Sse { url } => shown_address(url),
            Self::Other { .. } | Self::Missing => String::new(),
        }
    }

    /// What makes two configurations one server: the command, its arguments and folder, or the
    /// address. None: never the same as another (a transport not spoken).
    fn identity(&self) -> Option<String> {
        match self {
            Self::Stdio {
                command, args, cwd, ..
            } => {
                let mut parts = vec!["stdio", command.as_str()];
                parts.extend(args.iter().map(String::as_str));
                parts.push(cwd.as_deref().unwrap_or_default());
                Some(parts.join("\0"))
            }
            Self::Http { url, .. } | Self::Sse { url } => Some(format!(
                "{}\0{}",
                self.transport(),
                url.trim().trim_end_matches('/')
            )),
            Self::Other { .. } | Self::Missing => None,
        }
    }
}

/// The longest part of an address's path that is shown (characters): a longer one is shown as
/// `…`, as a key or token in the path is (`/api/mcp/s/<key>/mcp`); `mcp`, `sse`, `v1` are not.
const PATH_PART_MOST: usize = 16;

/// Whether a part of an address's path is too long to show ([`PATH_PART_MOST`]).
fn long_part(part: &str) -> bool {
    part.chars().count() > PATH_PART_MOST
}

/// The parts of an address that may hold a key and are never shown: its user and password, and
/// each long part of its path (the query is the caller's).
pub fn key_parts(url: &str) -> Vec<String> {
    let address = Address::of(url);
    let mut parts: Vec<String> = address
        .user
        .map(|user| user.split(':').map(str::to_owned).collect())
        .unwrap_or_default();
    parts.extend(
        address
            .path
            .split('/')
            .filter(|part| long_part(part))
            .map(str::to_owned),
    );
    parts
}

/// An address in its parts, with or without a scheme; its query and fragment left out. The one
/// reading of an address for what is shown ([`shown_address`]) and what is hidden ([`key_parts`]).
struct Address<'a> {
    /// `https://`, or nothing.
    scheme: &'a str,
    /// What is before the `@` of the authority: a user, and a password after a `:`.
    user: Option<&'a str>,
    host: &'a str,
    /// From the first `/` after the authority.
    path: &'a str,
}

impl<'a> Address<'a> {
    fn of(url: &'a str) -> Self {
        let url = url.trim();
        let cut = url.find(['?', '#']).map_or(url, |end| &url[..end]);
        let (scheme, rest) = cut
            .find("://")
            .map_or(("", cut), |at| (&cut[..at + 3], &cut[at + 3..]));
        let (authority, path) = rest.find('/').map_or((rest, ""), |at| rest.split_at(at));
        let (user, host) = authority
            .rsplit_once('@')
            .map_or((None, authority), |(user, host)| (Some(user), host));
        Self {
            scheme,
            user,
            host,
            path,
        }
    }
}

/// An address as it may be shown: scheme, host, port and path; no user, password, query or
/// fragment (a key is often in the query), and no long part of the path ([`PATH_PART_MOST`]).
pub fn shown_address(url: &str) -> String {
    let address = Address::of(url);
    let path: Vec<&str> = address
        .path
        .split('/')
        .map(|part| if long_part(part) { "…" } else { part })
        .collect();
    format!("{}{}{}", address.scheme, address.host, path.join("/"))
}

/// Whether the agent lets the server run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Trust {
    /// Set up to run.
    Yes,
    /// A project's server the agent has not approved: someone else's command, never started here.
    NotApproved,
    /// Turned off in the agent's file.
    Off,
}

/// How `${…}` is filled in, as the agent fills it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Style {
    /// `${NAME}`, `${NAME:-default}`, `${env:NAME}`, `${userHome}`; a name not set stays as written.
    Braces,
    /// Gemini CLI: also `$NAME` and, on Windows, `%NAME%`; a name not set is empty.
    Gemini,
    /// Codex: nothing is filled in.
    Literal,
}

/// One configuration of a server, where it was found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    pub agent: Agent,
    pub file: PathBuf,
    /// Where in the file: `mcpServers.docs`, `projects.<folder>.mcpServers.docs`, `mcp_servers.docs`.
    pub place: String,
    /// The server's name there.
    pub name: String,
    /// The project folder's name, for a server of one project (Claude Code's local and project
    /// servers): the same name in two projects is two servers, told apart by it.
    pub project: Option<String>,
    pub reach: Reach,
    pub trust: Trust,
    pub style: Style,
    /// The configuration's own notes on what this plugin cannot do with it (a header helper).
    pub unused: Vec<&'static str>,
}

/// A file of an agent's that does not read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unread {
    pub agent: Agent,
    pub file: PathBuf,
    pub why: String,
}

/// A server, once: its id (unique), name, how it is reached (its first source's), and every source.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Server {
    pub id: String,
    pub name: String,
    pub finds: Vec<Found>,
}

impl Server {
    /// The source it is reached by: the first the agent lets run, else the first.
    pub fn found(&self) -> &Found {
        self.finds
            .iter()
            .find(|found| found.trust == Trust::Yes)
            .unwrap_or(&self.finds[0])
    }

    pub fn reach(&self) -> &Reach {
        &self.found().reach
    }

    /// The most any source lets it run.
    pub fn trust(&self) -> Trust {
        self.finds
            .iter()
            .map(|found| found.trust)
            .min()
            .unwrap_or(Trust::Off)
    }

    /// The agents it is set up in, each once, in order.
    pub fn agents(&self) -> Vec<Agent> {
        let mut agents: Vec<Agent> = self.finds.iter().map(|found| found.agent).collect();
        agents.sort();
        agents.dedup();
        agents
    }

    /// What its configuration is, as a digest: a probe of another configuration is not this
    /// one's. Of how it is reached, not of its environment or headers (a new key is the same
    /// server); a digest, as the arguments may hold a key and the probes are kept in a file.
    /// Where it was found, each source as its agent, file and place: what a kept probe is matched
    /// by, as its id may pass to another server (one of the same name that comes before it).
    pub fn sources(&self) -> BTreeSet<String> {
        self.finds
            .iter()
            .map(|found| {
                format!(
                    "{:?}\0{}\0{}",
                    found.agent,
                    found.file.display(),
                    found.place
                )
            })
            .collect()
    }

    pub fn fingerprint(&self) -> String {
        let found = self.found();
        let identity = found.reach.identity().unwrap_or_else(|| {
            format!(
                "{:?}\0{}\0{}",
                found.agent,
                found.file.display(),
                found.place
            )
        });
        let digest = Sha256::digest(identity.as_bytes());
        digest.iter().take(12).fold(String::new(), |mut hex, byte| {
            use std::fmt::Write as _;
            let _ = write!(hex, "{byte:02x}");
            hex
        })
    }
}

/// Where the agents keep their files.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Folders {
    pub home: PathBuf,
    /// Windows' `%APPDATA%`.
    pub app_data: Option<PathBuf>,
    /// `windows`, `macos`, `linux`, … (`std::env::consts::OS`).
    pub os: String,
}

impl Folders {
    /// The user's own: `HOME` (`USERPROFILE` on Windows), `APPDATA`.
    pub fn own() -> Option<Self> {
        let os = std::env::consts::OS.to_owned();
        let home = if os == "windows" {
            std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME"))
        } else {
            std::env::var_os("HOME")
        }?;
        Some(Self {
            home: PathBuf::from(home),
            app_data: std::env::var_os("APPDATA").map(PathBuf::from),
            os,
        })
    }

    /// A folder of an application's settings: `%APPDATA%\<name>` on Windows, `~/Library/Application
    /// Support/<name>` on macOS, `~/.config/<name>` elsewhere.
    fn app(&self, name: &str) -> Option<PathBuf> {
        match self.os.as_str() {
            "windows" => self.app_data.as_ref().map(|data| data.join(name)),
            "macos" => Some(
                self.home
                    .join("Library")
                    .join("Application Support")
                    .join(name),
            ),
            _ => Some(self.home.join(".config").join(name)),
        }
    }
}

/// What was read: every configuration found, and the files that did not read.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Read {
    pub finds: Vec<Found>,
    pub unread: Vec<Unread>,
}

impl Read {
    fn file(&mut self, agent: Agent, file: &Path) -> Option<Value> {
        let text = match std::fs::read_to_string(file) {
            Ok(text) => text,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return None,
            Err(error) => {
                self.unread.push(Unread {
                    agent,
                    file: file.to_owned(),
                    why: error.to_string(),
                });
                return None;
            }
        };
        // A byte order mark (Windows' editors write one) is not part of the text.
        let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
        let parsed = if file.extension().is_some_and(|ext| ext == "toml") {
            toml::from_str::<toml::Value>(text)
                .map_err(|error| error.message().to_owned())
                .and_then(|value| serde_json::to_value(value).map_err(|error| error.to_string()))
        } else {
            serde_json::from_str::<Value>(&strip_trailing_commas(&strip_comments(text)))
                .map_err(|error| error.to_string())
        };
        match parsed {
            Ok(value) => Some(value),
            Err(why) => {
                self.unread.push(Unread {
                    agent,
                    file: file.to_owned(),
                    why,
                });
                None
            }
        }
    }

    /// The servers of an object of them (`mcpServers`, `servers`), each read as `agent` writes one.
    fn servers(
        &mut self,
        agent: Agent,
        file: &Path,
        place: &str,
        project: Option<&Path>,
        servers: Option<&Value>,
        trust: impl Fn(&str, &Value) -> Trust,
    ) {
        let project = project
            .map(|folder| {
                folder.file_name().map_or_else(
                    || folder.display().to_string(),
                    |name| name.to_string_lossy().into_owned(),
                )
            })
            .filter(|project| !project.trim().is_empty());
        let Some(servers) = servers.and_then(Value::as_object) else {
            return;
        };
        for (name, entry) in servers {
            let (reach, unused) = if agent == Agent::Codex {
                (codex_entry(entry), Vec::new())
            } else {
                json_entry(agent, entry)
            };
            self.finds.push(Found {
                agent,
                file: file.to_owned(),
                place: format!("{place}.{name}"),
                name: name.clone(),
                project: project.clone(),
                reach,
                trust: trust(name, entry),
                style: match agent {
                    Agent::Gemini => Style::Gemini,
                    Agent::Codex => Style::Literal,
                    _ => Style::Braces,
                },
                unused,
            });
        }
    }
}

/// JSON with `//` and `/* */` comments (VS Code's files have them): the comments taken out,
/// strings left as they are.
fn strip_comments(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    let mut in_string = false;
    while let Some(c) = chars.next() {
        if in_string {
            out.push(c);
            if c == '\\' {
                if let Some(next) = chars.next() {
                    out.push(next);
                }
            } else if c == '"' {
                in_string = false;
            }
            continue;
        }
        match (c, chars.peek()) {
            ('"', _) => {
                in_string = true;
                out.push(c);
            }
            ('/', Some('/')) => {
                for next in chars.by_ref() {
                    if next == '\n' {
                        out.push('\n');
                        break;
                    }
                }
            }
            ('/', Some('*')) => {
                chars.next();
                let mut last = ' ';
                for next in chars.by_ref() {
                    if last == '*' && next == '/' {
                        break;
                    }
                    last = next;
                }
            }
            _ => out.push(c),
        }
    }
    out
}

/// JSON with a comma before a closing `}` or `]` (VS Code's files may have one): those commas
/// taken out, strings left as they are. Comments are taken out first ([`strip_comments`]).
fn strip_trailing_commas(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let mut in_string = false;
    let mut at = 0;
    while at < chars.len() {
        let c = chars[at];
        at += 1;
        if in_string {
            out.push(c);
            if c == '\\' {
                if let Some(&next) = chars.get(at) {
                    out.push(next);
                    at += 1;
                }
            } else if c == '"' {
                in_string = false;
            }
            continue;
        }
        if c == ',' {
            let next = chars[at..].iter().find(|next| !next.is_whitespace());
            if matches!(next, Some('}' | ']')) {
                continue;
            }
        }
        if c == '"' {
            in_string = true;
        }
        out.push(c);
    }
    out
}

fn text_of(value: &Value) -> Option<String> {
    match value {
        Value::String(text) => Some(text.clone()),
        Value::Number(number) => Some(number.to_string()),
        Value::Bool(flag) => Some(flag.to_string()),
        _ => None,
    }
}

fn texts(value: Option<&Value>) -> Vec<String> {
    value
        .and_then(Value::as_array)
        .map(|items| items.iter().filter_map(text_of).collect())
        .unwrap_or_default()
}

fn table(value: Option<&Value>) -> BTreeMap<String, String> {
    value
        .and_then(Value::as_object)
        .map(|items| {
            items
                .iter()
                .filter_map(|(key, value)| Some((key.clone(), text_of(value)?)))
                .collect()
        })
        .unwrap_or_default()
}

/// A server as the JSON files write one: `type` when given (`stdio`, `local`, `http`,
/// `streamable-http`, `remote`, `sse`, …), else what is there: a command, `httpUrl` (Gemini's
/// streamable HTTP), `url` or `serverUrl` (Gemini's `url` is SSE). A command may be a list (its
/// first word the program). The things the plugin does not use, by name.
fn json_entry(agent: Agent, entry: &Value) -> (Reach, Vec<&'static str>) {
    let mut unused = Vec::new();
    if entry.get("headersHelper").is_some() {
        unused.push("headersHelper");
    }
    let kind = entry
        .get("type")
        .and_then(Value::as_str)
        .map(|kind| kind.trim().to_ascii_lowercase())
        .unwrap_or_default();
    let url_of = |keys: &[&str]| {
        keys.iter()
            .find_map(|key| entry.get(*key).and_then(Value::as_str))
            .map(|url| url.trim().to_owned())
            .filter(|url| !url.is_empty())
    };
    let headers = table(entry.get("headers"));
    let stdio = || {
        let (command, mut args) = match entry.get("command") {
            Some(Value::Array(words)) => {
                let mut words: Vec<String> = words.iter().filter_map(text_of).collect();
                if words.is_empty() {
                    return None;
                }
                let command = words.remove(0);
                (command, words)
            }
            Some(command) => (text_of(command)?, Vec::new()),
            None => return None,
        };
        if command.trim().is_empty() {
            return None;
        }
        args.extend(texts(entry.get("args")));
        let mut env = table(entry.get("env"));
        env.extend(table(entry.get("environment")));
        Some(Reach::Stdio {
            command,
            args,
            env,
            cwd: entry
                .get("cwd")
                .and_then(Value::as_str)
                .map(str::to_owned)
                .filter(|cwd| !cwd.is_empty()),
        })
    };
    let reach = match kind.as_str() {
        "stdio" | "local" => stdio(),
        "http" | "streamable-http" | "streamablehttp" | "remote" => {
            url_of(&["url", "httpUrl", "serverUrl"]).map(|url| Reach::Http {
                url,
                headers: headers.clone(),
            })
        }
        "sse" => url_of(&["url", "serverUrl"]).map(|url| Reach::Sse { url }),
        "" => stdio()
            .or_else(|| {
                url_of(&["httpUrl"]).map(|url| Reach::Http {
                    url,
                    headers: headers.clone(),
                })
            })
            .or_else(|| {
                url_of(&["url", "serverUrl"]).map(|url| {
                    if agent == Agent::Gemini {
                        Reach::Sse { url }
                    } else {
                        Reach::Http {
                            url,
                            headers: headers.clone(),
                        }
                    }
                })
            }),
        // A type it does not know: named as the configuration names it.
        _ => return (Reach::Other { kind: kind.clone() }, unused),
    };
    (reach.unwrap_or(Reach::Missing), unused)
}

/// A server as Codex writes one in `config.toml`: a command (`command`, `args`, `env`, `cwd`), or
/// an address (`url`, `http_headers`, `env_http_headers`, `bearer_token_env_var`). Codex fills in
/// nothing, so the headers taken from the environment are written as `${NAME}` here and filled in
/// when the server is probed.
fn codex_entry(entry: &Value) -> Reach {
    if let Some(command) = entry
        .get("command")
        .and_then(text_of)
        .filter(|command| !command.trim().is_empty())
    {
        return Reach::Stdio {
            command,
            args: texts(entry.get("args")),
            env: table(entry.get("env")),
            cwd: entry
                .get("cwd")
                .and_then(Value::as_str)
                .map(str::to_owned)
                .filter(|cwd| !cwd.is_empty()),
        };
    }
    if let Some(url) = entry
        .get("url")
        .and_then(Value::as_str)
        .filter(|url| !url.trim().is_empty())
    {
        let mut headers = table(entry.get("http_headers"));
        for (header, name) in table(entry.get("env_http_headers")) {
            headers.insert(header, format!("${{{name}}}"));
        }
        if let Some(name) = entry.get("bearer_token_env_var").and_then(Value::as_str) {
            headers.insert("Authorization".to_owned(), format!("Bearer ${{{name}}}"));
        }
        return Reach::Http {
            url: url.trim().to_owned(),
            headers,
        };
    }
    Reach::Missing
}

fn names(value: Option<&Value>) -> BTreeSet<String> {
    texts(value).into_iter().collect()
}

/// Claude Code's choices on a project's `.mcp.json`: the names approved, refused, and whether all
/// are approved, from `~/.claude.json`'s project and the settings files Claude Code reads.
#[derive(Debug, Default)]
struct Choices {
    approved: BTreeSet<String>,
    refused: BTreeSet<String>,
    all: bool,
}

impl Choices {
    fn take(&mut self, from: Option<&Value>) {
        let Some(from) = from else { return };
        self.approved
            .extend(names(from.get("enabledMcpjsonServers")));
        self.refused
            .extend(names(from.get("disabledMcpjsonServers")));
        self.all |= from
            .get("enableAllProjectMcpServers")
            .and_then(Value::as_bool)
            .unwrap_or(false);
    }

    fn trust(&self, name: &str) -> Trust {
        if self.refused.contains(name) {
            Trust::Off
        } else if self.all || self.approved.contains(name) {
            Trust::Yes
        } else {
            Trust::NotApproved
        }
    }
}

/// Reads every agent's files under `folders`: one agent after another, in a fixed order.
#[allow(clippy::too_many_lines)]
pub fn read(folders: &Folders) -> Read {
    let mut read = Read::default();
    let home = &folders.home;
    let on = |_: &str, _: &Value| Trust::Yes;
    // Claude Code: the user's servers and each project's own (`~/.claude.json`), and each
    // project's `.mcp.json`, approved or not.
    let claude = home.join(".claude.json");
    if let Some(value) = read.file(Agent::ClaudeCode, &claude) {
        read.servers(
            Agent::ClaudeCode,
            &claude,
            "mcpServers",
            None,
            value.get("mcpServers"),
            on,
        );
        let user_settings = read.file(
            Agent::ClaudeCode,
            &home.join(".claude").join("settings.json"),
        );
        if let Some(projects) = value.get("projects").and_then(Value::as_object) {
            for (folder, project) in projects {
                let dir = PathBuf::from(folder);
                read.servers(
                    Agent::ClaudeCode,
                    &claude,
                    &format!("projects.{folder}.mcpServers"),
                    Some(&dir),
                    project.get("mcpServers"),
                    on,
                );
                let file = dir.join(".mcp.json");
                if !file.is_file() {
                    continue;
                }
                let Some(shared) = read.file(Agent::ClaudeCode, &file) else {
                    continue;
                };
                let mut choices = Choices::default();
                choices.take(user_settings.as_ref());
                choices.take(Some(project));
                for name in ["settings.json", "settings.local.json"] {
                    let settings = dir.join(".claude").join(name);
                    if settings.is_file() {
                        choices.take(read.file(Agent::ClaudeCode, &settings).as_ref());
                    }
                }
                read.servers(
                    Agent::ClaudeCode,
                    &file,
                    "mcpServers",
                    Some(&dir),
                    shared.get("mcpServers"),
                    |name, _| choices.trust(name),
                );
            }
        }
    }
    // Claude Desktop.
    if let Some(dir) = folders.app("Claude") {
        let file = dir.join("claude_desktop_config.json");
        if let Some(value) = read.file(Agent::ClaudeDesktop, &file) {
            read.servers(
                Agent::ClaudeDesktop,
                &file,
                "mcpServers",
                None,
                value.get("mcpServers"),
                on,
            );
        }
    }
    // Codex: `enabled = false` turns one off.
    let codex = home.join(".codex").join("config.toml");
    if let Some(value) = read.file(Agent::Codex, &codex) {
        read.servers(
            Agent::Codex,
            &codex,
            "mcp_servers",
            None,
            value.get("mcp_servers"),
            |_, entry| {
                if entry.get("enabled").and_then(Value::as_bool) == Some(false) {
                    Trust::Off
                } else {
                    Trust::Yes
                }
            },
        );
    }
    // Cursor, Windsurf, Gemini CLI: `disabled: true` turns one off where the agent has it.
    let off_when_disabled = |_: &str, entry: &Value| {
        if entry.get("disabled").and_then(Value::as_bool) == Some(true) {
            Trust::Off
        } else {
            Trust::Yes
        }
    };
    for (agent, file) in [
        (Agent::Cursor, home.join(".cursor").join("mcp.json")),
        (
            Agent::Windsurf,
            home.join(".codeium")
                .join("windsurf")
                .join("mcp_config.json"),
        ),
        (Agent::Gemini, home.join(".gemini").join("settings.json")),
    ] {
        if let Some(value) = read.file(agent, &file) {
            read.servers(
                agent,
                &file,
                "mcpServers",
                None,
                value.get("mcpServers"),
                off_when_disabled,
            );
        }
    }
    // VS Code: the user's `mcp.json`, servers under `servers`.
    if let Some(dir) = folders.app("Code") {
        let file = dir.join("User").join("mcp.json");
        if let Some(value) = read.file(Agent::VsCode, &file) {
            read.servers(
                Agent::VsCode,
                &file,
                "servers",
                None,
                value.get("servers"),
                off_when_disabled,
            );
        }
    }
    read
}

/// The servers of what was read and of the person's list, each once: configurations that reach
/// the same thing made one, in the order found, each with an id of its own (its name; a name
/// taken: the name and " 2", " 3", …).
pub fn servers(finds: Vec<Found>) -> Vec<Server> {
    let mut merged: Vec<Server> = Vec::new();
    let mut by_identity: BTreeMap<String, usize> = BTreeMap::new();
    for found in finds {
        let identity = found.reach.identity().map(|identity| {
            if found.agent == Agent::You {
                // The person's own: its address is a secret the run for agents does not read.
                format!("you\0{}", found.name)
            } else {
                identity
            }
        });
        if let Some(at) = identity
            .as_ref()
            .and_then(|identity| by_identity.get(identity))
        {
            merged[*at].finds.push(found);
            continue;
        }
        if let Some(identity) = identity {
            by_identity.insert(identity, merged.len());
        }
        // A project's server is named with its project: `review · shop`. On one line: a name
        // someone else wrote makes no line of its own.
        let name = match &found.project {
            Some(project) => one_line(&format!("{} · {project}", found.name)),
            None => one_line(&found.name),
        };
        merged.push(Server {
            id: String::new(),
            name,
            finds: vec![found],
        });
    }
    unique(&mut merged);
    merged
}

/// Gives each server an id no other has: its name, else the name and " 2", " 3", ….
fn unique(servers: &mut [Server]) {
    let mut taken: BTreeSet<String> = BTreeSet::new();
    for server in servers.iter_mut() {
        // No control character in an id: the rows of unreadable files have ids that start with
        // one, so no server's id is ever one of theirs.
        let name: String = server
            .name
            .chars()
            .map(|c| if c.is_control() { ' ' } else { c })
            .collect();
        let base = if name.trim().is_empty() {
            "?".to_owned()
        } else {
            name.trim().to_owned()
        };
        let mut id = base.clone();
        let mut n = 2;
        while taken.contains(&id) {
            id = format!("{base} {n}");
            n += 1;
        }
        taken.insert(id.clone());
        server.id = id;
    }
}

/// Fills in `${…}` as the agent does, with `env` for the environment. The names asked for that
/// are not set are added to `missing`.
pub fn expand(
    text: &str,
    style: Style,
    home: &Path,
    env: &dyn Fn(&str) -> Option<String>,
    missing: &mut BTreeSet<String>,
) -> String {
    if style == Style::Literal {
        return text.to_owned();
    }
    let windows = cfg!(windows);
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find(['$', '%']) {
        out.push_str(&rest[..at]);
        let tail = &rest[at..];
        if let Some(inner) = tail.strip_prefix("${") {
            if let Some(end) = inner.find('}') {
                let body = &inner[..end];
                let (name, default) = match body.split_once(":-") {
                    Some((name, default)) => (name, Some(default)),
                    None => (body, None),
                };
                let name = name.strip_prefix("env:").unwrap_or(name);
                let value = if name == "userHome" {
                    Some(home.to_string_lossy().into_owned())
                } else if name.contains(':') {
                    // `${input:…}`, `${workspaceFolder}`-like: what the agent asks or knows.
                    None
                } else {
                    env(name).filter(|value| !value.is_empty() || default.is_none())
                };
                match (value, default) {
                    (Some(value), _) => out.push_str(&value),
                    (None, Some(default)) => out.push_str(default),
                    (None, None) => {
                        missing.insert(name.to_owned());
                        if style != Style::Gemini {
                            out.push_str(&tail[..end + 3]);
                        }
                    }
                }
                rest = &inner[end + 1..];
                continue;
            }
        } else if style == Style::Gemini {
            let named = |from: &str| {
                from.char_indices()
                    .take_while(|(_, c)| c.is_ascii_alphanumeric() || *c == '_')
                    .last()
                    .map(|(at, c)| at + c.len_utf8())
            };
            if let Some(name_end) = tail.strip_prefix('$').and_then(named) {
                let name = &tail[1..=name_end];
                match env(name) {
                    Some(value) => out.push_str(&value),
                    None => {
                        missing.insert(name.to_owned());
                    }
                }
                rest = &tail[name_end + 1..];
                continue;
            }
            if windows
                && let Some(inner) = tail.strip_prefix('%')
                && let Some(end) = inner.find('%').filter(|end| {
                    *end > 0
                        && inner[..*end]
                            .chars()
                            .all(|c| c.is_ascii_alphanumeric() || c == '_')
                })
            {
                let name = &inner[..end];
                match env(name) {
                    Some(value) => out.push_str(&value),
                    None => {
                        missing.insert(name.to_owned());
                    }
                }
                rest = &inner[end + 1..];
                continue;
            }
        }
        out.push_str(&tail[..1]);
        rest = &tail[1..];
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn found(agent: Agent, name: &str, reach: Reach) -> Found {
        Found {
            agent,
            file: PathBuf::from("f"),
            place: format!("mcpServers.{name}"),
            name: name.to_owned(),
            project: None,
            reach,
            trust: Trust::Yes,
            style: Style::Braces,
            unused: Vec::new(),
        }
    }

    fn stdio(command: &str, args: &[&str]) -> Reach {
        Reach::Stdio {
            command: command.to_owned(),
            args: args.iter().map(|arg| (*arg).to_owned()).collect(),
            env: BTreeMap::new(),
            cwd: None,
        }
    }

    #[test]
    fn an_address_is_shown_without_its_keys() {
        assert_eq!(
            shown_address("https://me:pw@api.example.com:8443/mcp?key=s3cret#x"),
            "https://api.example.com:8443/mcp"
        );
        assert_eq!(shown_address("http://host"), "http://host");
        assert_eq!(
            shown_address("https://mcp.example.com/api/mcp/s/Zx9vQ2kLmN4pR7tY1wE3/mcp"),
            "https://mcp.example.com/api/mcp/s/…/mcp",
            "a key in the path"
        );
        assert_eq!(shown_address("https://h/v1/mcp/"), "https://h/v1/mcp/");
        // No scheme: read the same way (the user dropped, a long part hidden, an `@` in the path kept).
        assert_eq!(
            shown_address("key-1234@h.example/s/Zx9vQ2kLmN4pR7tY1wE3/a@b"),
            "h.example/s/…/a@b"
        );
        assert_eq!(
            key_parts("key-1234@h.example/s/Zx9vQ2kLmN4pR7tY1wE3/a@b"),
            ["key-1234", "Zx9vQ2kLmN4pR7tY1wE3"]
        );
        assert_eq!(shown_address(" host/path?k=1 "), "host/path");
        let reach = stdio("/usr/local/bin/docs-server", &["--key", "s3cret"]);
        assert_eq!(
            reach.shown(),
            "docs-server",
            "the program, not its arguments"
        );
    }

    #[test]
    fn the_same_server_in_two_agents_is_one_row_and_names_are_made_unique() {
        let servers = servers(vec![
            found(Agent::ClaudeCode, "docs", stdio("npx", &["-y", "docs"])),
            found(Agent::Codex, "documents", stdio("npx", &["-y", "docs"])),
            found(Agent::Cursor, "docs", stdio("npx", &["-y", "other"])),
            found(
                Agent::Windsurf,
                "web",
                Reach::Http {
                    url: "https://mcp.example.com/".into(),
                    headers: BTreeMap::new(),
                },
            ),
            found(
                Agent::VsCode,
                "web2",
                Reach::Http {
                    url: "https://mcp.example.com".into(),
                    headers: BTreeMap::new(),
                },
            ),
            found(Agent::Gemini, "x", Reach::Other { kind: "ws".into() }),
            found(Agent::Gemini, "x", Reach::Other { kind: "ws".into() }),
        ]);
        let ids: Vec<&str> = servers.iter().map(|server| server.id.as_str()).collect();
        assert_eq!(ids, ["docs", "docs 2", "web", "x", "x 2"]);
        assert_eq!(
            servers[0].agents(),
            [Agent::ClaudeCode, Agent::Codex],
            "one server, two agents"
        );
        assert_eq!(
            servers[2].finds.len(),
            2,
            "a slash at the end is the same address"
        );
    }

    #[test]
    fn a_projects_server_is_named_with_its_project() {
        let in_project = |project: &str, args: &[&str]| Found {
            project: Some(project.to_owned()),
            ..found(Agent::ClaudeCode, "review", stdio("review", args))
        };
        let servers = servers(vec![
            in_project("shop", &["--repo", "shop"]),
            in_project("blog", &["--repo", "blog"]),
            found(Agent::Codex, "review", stdio("review", &[])),
        ]);
        let ids: Vec<&str> = servers.iter().map(|server| server.id.as_str()).collect();
        assert_eq!(ids, ["review · shop", "review · blog", "review"]);
    }

    #[test]
    fn the_persons_servers_are_never_merged_by_address() {
        let mine = |name: &str| {
            found(
                Agent::You,
                name,
                Reach::Http {
                    url: String::new(),
                    headers: BTreeMap::new(),
                },
            )
        };
        let servers = servers(vec![mine("a"), mine("b")]);
        assert_eq!(servers.len(), 2);
    }

    #[test]
    fn a_fingerprint_follows_the_command_not_the_environment() {
        let mut one = found(Agent::ClaudeCode, "docs", stdio("npx", &["docs"]));
        let base = servers(vec![one.clone()])[0].fingerprint();
        if let Reach::Stdio { env, .. } = &mut one.reach {
            env.insert("KEY".into(), "new".into());
        }
        assert_eq!(
            servers(vec![one.clone()])[0].fingerprint(),
            base,
            "a new key"
        );
        one.reach = stdio("npx", &["docs", "--port", "1"]);
        assert_ne!(servers(vec![one])[0].fingerprint(), base, "another command");
        assert_eq!(base.len(), 24);
    }

    #[test]
    fn json_entries_of_each_kind() {
        let (reach, _) = json_entry(
            Agent::ClaudeCode,
            &json!({"type": "stdio", "command": "node", "args": ["s.js", 3], "env": {"A": "1"}}),
        );
        assert_eq!(
            reach,
            Reach::Stdio {
                command: "node".into(),
                args: vec!["s.js".into(), "3".into()],
                env: BTreeMap::from([("A".into(), "1".into())]),
                cwd: None
            }
        );
        let (reach, unused) = json_entry(
            Agent::ClaudeCode,
            &json!({"type": "http", "url": "https://x/mcp", "headers": {"Authorization": "Bearer ${T}"}, "headersHelper": "get"}),
        );
        assert!(
            matches!(&reach, Reach::Http { headers, .. } if headers["Authorization"] == "Bearer ${T}")
        );
        assert_eq!(unused, ["headersHelper"]);
        let (reach, _) = json_entry(Agent::Cursor, &json!({"url": "https://x/mcp"}));
        assert_eq!(
            reach.transport(),
            "http",
            "an address with no type: streamable HTTP"
        );
        let (reach, _) = json_entry(Agent::Gemini, &json!({"url": "https://x/sse"}));
        assert_eq!(reach.transport(), "sse", "Gemini's url is SSE");
        let (reach, _) = json_entry(Agent::Gemini, &json!({"httpUrl": "https://x/mcp"}));
        assert_eq!(reach.transport(), "http");
        let (reach, _) = json_entry(Agent::Windsurf, &json!({"serverUrl": "https://x/mcp"}));
        assert_eq!(reach.transport(), "http");
        let (reach, _) = json_entry(
            Agent::ClaudeCode,
            &json!({"type": "sse", "url": "https://x/sse"}),
        );
        assert_eq!(reach.transport(), "sse");
        let (reach, _) = json_entry(Agent::ClaudeCode, &json!({"type": "ws", "url": "wss://x"}));
        assert_eq!(reach, Reach::Other { kind: "ws".into() });
        let (reach, _) = json_entry(
            Agent::ClaudeCode,
            &json!({"command": ["uvx", "srv"], "args": ["--x"]}),
        );
        assert!(
            matches!(&reach, Reach::Stdio { command, args, .. } if command == "uvx" && args == &["srv", "--x"])
        );
        let (reach, _) = json_entry(Agent::ClaudeCode, &json!({"command": ""}));
        assert_eq!(reach, Reach::Missing, "nothing to start");
        let (reach, _) = json_entry(Agent::ClaudeCode, &json!(5));
        assert_eq!(reach, Reach::Missing);
        // A known type with its command or address missing is incomplete, not a type not known.
        for entry in [
            json!({"type": "stdio"}),
            json!({"type": "http"}),
            json!({"type": "sse", "url": " "}),
            json!({}),
            json!(null),
        ] {
            assert_eq!(
                json_entry(Agent::ClaudeCode, &entry).0,
                Reach::Missing,
                "{entry}"
            );
        }
        let (reach, _) = json_entry(Agent::ClaudeCode, &json!({"type": "zzz", "command": "x"}));
        assert_eq!(reach, Reach::Other { kind: "zzz".into() });
    }

    #[test]
    fn odd_files_read_as_their_agents_write_them() {
        // A byte order mark; comments and trailing commas (VS Code's files); commas in strings kept.
        let dir = tempfile::tempdir().expect("a folder");
        let file = dir.path().join("mcp.json");
        std::fs::write(
            &file,
            "\u{feff}{ // c\n \"servers\": { \"v\": { \"command\": \"x,}\", \"args\": [\"a\", ], }, }, /* e */ }",
        )
        .expect("written");
        let mut read = Read::default();
        let value = read.file(Agent::VsCode, &file).expect("read");
        assert_eq!(read.unread, []);
        assert_eq!(value["servers"]["v"]["command"], "x,}");
        assert_eq!(value["servers"]["v"]["args"], json!(["a"]));
        let toml = dir.path().join("config.toml");
        std::fs::write(&toml, "\u{feff}[mcp_servers.a]\ncommand = \"x\"\n").expect("written");
        assert_eq!(
            read.file(Agent::Codex, &toml).expect("read")["mcp_servers"]["a"]["command"],
            "x"
        );
    }

    #[test]
    fn ids_have_no_control_characters_and_names_one_line() {
        let servers = servers(vec![
            found(Agent::ClaudeCode, "\u{1}file:0", stdio("a", &[])),
            found(Agent::ClaudeCode, "line\nbreak", stdio("b", &[])),
        ]);
        let ids: Vec<&str> = servers.iter().map(|server| server.id.as_str()).collect();
        // kit's `one_line` shows a control character as U+FFFD: seen, and never a control.
        assert_eq!(ids, ["\u{fffd}file:0", "line break"]);
        assert_eq!(servers[1].name, "line break");
        // A project folder with no name (`""` in `projects`): no project in the name.
        let mut read = Read::default();
        read.servers(
            Agent::ClaudeCode,
            Path::new("f"),
            "projects..mcpServers",
            Some(Path::new("")),
            Some(&json!({"p": {"command": "c"}})),
            |_, _| Trust::Yes,
        );
        assert_eq!(read.finds[0].project, None);
        assert_eq!(super::servers(read.finds)[0].id, "p");
    }

    #[test]
    fn codex_entries_take_their_keys_from_the_environment_by_name() {
        let reach = codex_entry(
            &json!({"url": "https://x/mcp", "bearer_token_env_var": "TOKEN",
                                         "env_http_headers": {"X-Key": "KEY"}, "http_headers": {"X-A": "b"}}),
        );
        let Reach::Http { headers, .. } = reach else {
            panic!("http");
        };
        assert_eq!(headers["Authorization"], "Bearer ${TOKEN}");
        assert_eq!(headers["X-Key"], "${KEY}");
        assert_eq!(headers["X-A"], "b");
        assert_eq!(
            codex_entry(&json!({"command": "srv", "cwd": ""})).transport(),
            "stdio"
        );
        assert_eq!(codex_entry(&json!({})), Reach::Missing);
        assert_eq!(codex_entry(&json!({"command": " "})), Reach::Missing);
        assert_eq!(codex_entry(&json!({"url": ""})), Reach::Missing);
    }

    #[test]
    fn variables_are_filled_in_as_each_agent_does() {
        let env = |name: &str| match name {
            "KEY" => Some("k1".to_owned()),
            "EMPTY" => Some(String::new()),
            _ => None,
        };
        let home = Path::new("/home/lin");
        let mut missing = BTreeSet::new();
        let braces = |text: &str, missing: &mut BTreeSet<String>| {
            expand(text, Style::Braces, home, &env, missing)
        };
        assert_eq!(braces("Bearer ${KEY}", &mut missing), "Bearer k1");
        assert_eq!(
            braces("${env:KEY}/${userHome}", &mut missing),
            "k1//home/lin"
        );
        assert_eq!(braces("${NOPE:-d}", &mut missing), "d");
        assert_eq!(
            braces("${EMPTY:-d}", &mut missing),
            "d",
            "set but empty takes the default"
        );
        assert_eq!(
            braces("$KEY 50% ${", &mut missing),
            "$KEY 50% ${",
            "left as written"
        );
        assert!(missing.is_empty());
        assert_eq!(
            braces("a${NOPE}b", &mut missing),
            "a${NOPE}b",
            "kept as written"
        );
        assert_eq!(braces("${input:token}", &mut missing), "${input:token}");
        assert_eq!(
            missing,
            BTreeSet::from(["NOPE".to_owned(), "input:token".to_owned()])
        );
        let mut missing = BTreeSet::new();
        assert_eq!(
            expand(
                "$KEY-${KEY}-$NOPE.",
                Style::Gemini,
                home,
                &env,
                &mut missing
            ),
            "k1-k1-.",
            "Gemini: $NAME too, a name not set is empty"
        );
        assert_eq!(missing, BTreeSet::from(["NOPE".to_owned()]));
        if cfg!(windows) {
            assert_eq!(
                expand(
                    "%KEY%;100%",
                    Style::Gemini,
                    home,
                    &env,
                    &mut BTreeSet::new()
                ),
                "k1;100%"
            );
        }
        assert_eq!(
            expand("${KEY}", Style::Literal, home, &env, &mut missing),
            "${KEY}",
            "Codex fills in nothing"
        );
    }

    #[test]
    fn comments_in_json_are_taken_out_strings_are_not() {
        let text = "{\n // a note\n \"a\": \"http://x//y\", /* more */ \"b\": \"/*\\\"*/\"\n}";
        let value: Value = serde_json::from_str(&strip_comments(text)).expect("JSON");
        assert_eq!(value, json!({"a": "http://x//y", "b": "/*\"*/"}));
    }

    #[test]
    fn claude_codes_choices_on_a_project() {
        let mut choices = Choices::default();
        choices.take(Some(
            &json!({"enabledMcpjsonServers": ["a"], "disabledMcpjsonServers": ["b"]}),
        ));
        assert_eq!(choices.trust("a"), Trust::Yes);
        assert_eq!(choices.trust("b"), Trust::Off);
        assert_eq!(choices.trust("c"), Trust::NotApproved);
        choices.take(Some(&json!({"enableAllProjectMcpServers": true})));
        assert_eq!(choices.trust("c"), Trust::Yes);
        assert_eq!(choices.trust("b"), Trust::Off, "refused stays refused");
    }
}
