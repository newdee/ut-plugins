//! The person's own `cf` (Cloudflare's CLI), run with a time limit and read as JSON. Signing in is
//! cf's: the plugin names an account (and a profile, when the settings name one), and never sees a
//! token.
//!
//! cf prints a call's `result` as JSON on standard output, and its paging on standard error
//! (`result_info: {…}`); a failed call exits with another code than 0, its words on standard
//! error in a box (`│ [10000] Authentication error`).

use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Result, bail};
use serde_json::Value;
use ut_plugin_kit::command::{Following, Program};
use ut_plugin_kit::text::fill;

use crate::words::Words;

/// The most one call may take, from its start to its output read.
pub const CALL_WITHIN: Duration = Duration::from_secs(30);
/// Characters of cf's words kept in an error.
const SAID_MOST: usize = 400;

/// Why a call gave nothing to show.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Trouble {
    /// cf has no sign-in (`cf auth login`), or its sign-in ended.
    SignedOut,
    /// Cloudflare answered with an error: its words and code (`Authentication error (10000)`).
    Refused(String),
    /// cf failed otherwise (its words), took too long, or could not be started.
    Failed(String),
}

impl std::fmt::Display for Trouble {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::SignedOut => write!(formatter, "signed out"),
            Self::Refused(said) | Self::Failed(said) => write!(formatter, "{said}"),
        }
    }
}

impl std::error::Error for Trouble {}

/// A list as read: its items, and whether there were more than were read.
#[derive(Debug, Clone, Default)]
pub struct Listed {
    pub items: Vec<Value>,
    pub cut: bool,
}

/// The `cf` program, the profile it signs in with, and the proxy its HTTPS goes through.
#[derive(Debug, Clone)]
pub struct Cf {
    pub program: Program,
    /// The plugin's words, for what it says of cf itself.
    pub words: &'static Words,
    pub profile: Option<String>,
    pub proxy: Option<String>,
}

impl Cf {
    /// The environment of a call in `account` (none: one that is not of an account).
    fn env<'a>(&'a self, account: Option<&'a str>) -> Vec<(&'a str, &'a str)> {
        // No telemetry, and no colours in cf's words.
        // And the cf found, not one of a project in the folder UnifyTerm was started in: cf hands
        // a call to a project's own cf (as wrangler 2 did) unless told it was handed one already.
        let mut env = vec![
            ("CF_SEND_TELEMETRY", "false"),
            ("DO_NOT_TRACK", "1"),
            ("NO_COLOR", "1"),
            ("CF_DELEGATION", "1"),
        ];
        if let Some(account) = account {
            env.push(("CLOUDFLARE_ACCOUNT_ID", account));
        }
        if let Some(proxy) = self
            .proxy
            .as_deref()
            .filter(|proxy| proxy.starts_with("http://") || proxy.starts_with("https://"))
        {
            env.push(("HTTPS_PROXY", proxy));
        }
        env
    }

    /// `args`, and the profile bound to its option (`--profile=<name>`), whatever its name starts
    /// with.
    fn words(&self, args: &[&str]) -> Vec<String> {
        let mut words: Vec<String> = args.iter().map(|&arg| arg.to_owned()).collect();
        if let Some(profile) = &self.profile {
            words.push(format!("--profile={profile}"));
        }
        words
    }

    /// Runs `cf <args>` in `account`: its answer read as JSON (an empty answer is `null`), and
    /// what it said on standard error.
    pub fn json(
        &self,
        account: Option<&str>,
        args: &[&str],
        within: Duration,
    ) -> Result<(Value, String)> {
        let output = self
            .program
            .run(
                &as_strs(&self.words(args)),
                None,
                &self.env(account),
                within,
            )
            .map_err(|error| Trouble::Failed(hide_tokens(&format!("{error:#}"))))?;
        if !output.succeeded {
            bail!(trouble_of(self.words, &output.err));
        }
        if output.out.trim().is_empty() {
            return Ok((Value::Null, output.err));
        }
        let value = serde_json::from_str(&output.out).map_err(|_| {
            let command = args.iter().take(2).copied().collect::<Vec<_>>().join(" ");
            Trouble::Failed(fill(self.words.not_json, &[("command", &command)]))
        })?;
        Ok((value, output.err))
    }

    /// The list `cf <args>` gives in `account`, a page of `per_page` at a time, at most `most`
    /// items. Its pages are counted by what cf says of them (`result_info`): an API that gives
    /// fewer a page than asked is read to its end all the same.
    pub fn list(
        &self,
        account: Option<&str>,
        args: &[&str],
        per_page: usize,
        most: usize,
        within: Duration,
    ) -> Result<Listed> {
        let per_page_text = per_page.to_string();
        let mut items: Vec<Value> = Vec::new();
        let mut page: usize = 1;
        loop {
            let page_text = page.to_string();
            let mut asked = args.to_vec();
            asked.extend(["--per-page", &per_page_text, "--page", &page_text]);
            let (answer, said) = self.json(account, &asked, within)?;
            let got: Vec<Value> = match answer {
                Value::Array(got) => got,
                Value::Null => Vec::new(),
                other => vec![other],
            };
            let info = result_info(&said);
            let pages = info
                .as_ref()
                .and_then(|info| info.get("total_pages"))
                .and_then(Value::as_u64)
                .and_then(|pages| usize::try_from(pages).ok());
            let total = info
                .as_ref()
                .and_then(|info| info.get("total_count"))
                .and_then(Value::as_u64)
                .and_then(|total| usize::try_from(total).ok());
            let empty = got.is_empty();
            items.extend(got);
            let more = match (pages, total) {
                (Some(pages), _) => page < pages,
                (None, Some(total)) => items.len() < total,
                // Nothing said: a full page may have more after it.
                (None, None) => !empty && items.len().is_multiple_of(per_page),
            };
            if empty || !more {
                let cut = items.len() > most;
                items.truncate(most);
                return Ok(Listed { items, cut });
            }
            if items.len() >= most {
                items.truncate(most);
                return Ok(Listed { items, cut: true });
            }
            page += 1;
        }
    }

    /// Starts `cf <args>` in `account` and follows what it prints (`cf observability tail`).
    pub fn follow(&self, account: &str, args: &[&str]) -> Result<Following> {
        self.program
            .follow(&as_strs(&self.words(args)), &self.env(Some(account)))
    }

    /// The command line of `cf <args>`, for a tab of its own.
    pub fn command(&self, args: &[&str]) -> Vec<String> {
        let mut command = vec![self.program.program.to_string_lossy().into_owned()];
        command.extend(self.program.before.iter().cloned());
        command.extend(self.words(args));
        command
    }
}

/// `cf` as the setting `cf` names it, else as found on PATH. npm installs it as a script node
/// runs: on Windows a `cf.cmd` beside `node_modules/cf/bin/cf`, which is run with node itself, so
/// that ending a call at its time limit ends the program that does the work, not a `cmd` before
/// it.
pub fn program(setting: Option<&Value>) -> Result<Program> {
    if let Some(setting) = setting.filter(|setting| !setting.is_null()) {
        // npm's cf.cmd named: run as found on PATH, with node itself.
        let named = setting.as_str().map(Path::new);
        if let Some(found) = named
            .filter(|path| {
                path.file_name()
                    .is_some_and(|name| name.eq_ignore_ascii_case("cf.cmd"))
            })
            .and_then(Path::parent)
            .and_then(in_folder)
        {
            return Ok(found);
        }
        return Program::from_setting(Some(setting), "cf", "cf");
    }
    let path = std::env::var_os("PATH").unwrap_or_default();
    std::env::split_paths(&path)
        .find_map(|folder| in_folder(&folder))
        .ok_or_else(|| anyhow::anyhow!("cf is not on PATH"))
}

fn as_strs(words: &[String]) -> Vec<&str> {
    words.iter().map(String::as_str).collect()
}

fn in_folder(folder: &Path) -> Option<Program> {
    if cfg!(windows) {
        let exe = folder.join("cf.exe");
        if exe.is_file() {
            return Some(plain(exe));
        }
        if !folder.join("cf.cmd").is_file() {
            return None;
        }
        // npm's global folder holds `node_modules/cf`; a `node_modules/.bin` holds `../cf`.
        let script = [
            folder.join("node_modules").join("cf"),
            folder.join("..").join("cf"),
        ]
        .into_iter()
        .map(|package| package.join("bin").join("cf"))
        .find(|script| script.is_file())?;
        // The node beside it (as npm's own `cf.cmd` prefers), else the one on PATH.
        let beside = folder.join("node.exe");
        let node = if beside.is_file() {
            beside
        } else {
            let path = std::env::var_os("PATH").unwrap_or_default();
            std::env::split_paths(&path)
                .map(|one| one.join("node.exe"))
                .find(|node| node.is_file())?
        };
        Some(Program {
            program: node,
            before: vec![script.to_string_lossy().into_owned()],
        })
    } else {
        let program = folder.join("cf");
        program.is_file().then(|| plain(program))
    }
}

fn plain(program: PathBuf) -> Program {
    Program {
        program,
        before: Vec::new(),
    }
}

/// What cf said of a list's pages: the `result_info: {…}` line of its standard error.
fn result_info(said: &str) -> Option<Value> {
    said.lines()
        .filter_map(|line| line.trim().strip_prefix("result_info:"))
        .find_map(|info| serde_json::from_str(info.trim()).ok())
}

/// The lines of cf's error output with words, the box it draws them in taken away.
fn said_lines(err: &str) -> Vec<String> {
    err.lines()
        .map(|line| {
            line.trim()
                .trim_start_matches(['┌', '│', '└', '→'])
                .trim()
                .to_owned()
        })
        .filter(|line| !line.is_empty())
        .collect()
}

/// What cf's error output means.
pub fn trouble_of(words: &Words, err: &str) -> Trouble {
    let lower = err.to_lowercase();
    let signed_out = lower.contains("no authentication token found")
        || lower.contains("not logged in")
        || lower.contains("cf auth login")
        || lower.contains("token has expired")
        || lower.contains("refresh token");
    if signed_out {
        return Trouble::SignedOut;
    }
    // cf 1.2 says it as JSON: `{"error":{"kind":"api","message":…,"errors":[{"code":10042,…}]}}`.
    if let Some(said) = json_error(err) {
        return said;
    }
    let lines = said_lines(err);
    // `[10000] Authentication error [code: 10000]`: Cloudflare's words and code.
    if let Some(line) = lines.iter().find(|line| line.starts_with('['))
        && let Some((code, words)) = line[1..].split_once(']')
        && !code.is_empty()
        && code.chars().all(|c| c.is_ascii_digit())
    {
        let words = words.trim();
        let words = words
            .rsplit_once(" [code:")
            .map_or(words, |(words, _)| words)
            .trim();
        return Trouble::Refused(shortened(&hide_tokens(&format!("{words} ({code})"))));
    }
    // The box's title (`Error`, `APIError`) says nothing: the first line after it.
    let line = lines
        .iter()
        .find(|line| !matches!(line.as_str(), "Error" | "APIError"))
        .map_or(words.cf_failed, String::as_str);
    Trouble::Failed(shortened(&hide_tokens(&ut_plugin_kit::text::one_line(
        line,
    ))))
}

/// cf 1.2's error, a JSON object on a line of its own: Cloudflare's first error with its code
/// (refused), else cf's own message's first line (`Unknown argument: x`).
fn json_error(err: &str) -> Option<Trouble> {
    let error = err.lines().find_map(|line| {
        serde_json::from_str::<serde_json::Value>(line.trim())
            .ok()
            .and_then(|value| value.get("error").cloned())
            .filter(serde_json::Value::is_object)
    })?;
    let message = error
        .get("message")
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default();
    let first = error
        .get("errors")
        .and_then(serde_json::Value::as_array)
        .and_then(|errors| errors.first());
    if let Some(first) = first
        && let Some(code) = first.get("code").and_then(serde_json::Value::as_i64)
    {
        let words = first
            .get("message")
            .and_then(serde_json::Value::as_str)
            .unwrap_or(message);
        let words = ut_plugin_kit::text::one_line(words);
        return Some(Trouble::Refused(shortened(&hide_tokens(&format!(
            "{} ({code})",
            words.trim()
        )))));
    }
    let line = message
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())?;
    Some(Trouble::Failed(shortened(&hide_tokens(
        &ut_plugin_kit::text::one_line(line),
    ))))
}

fn shortened(text: &str) -> String {
    ut_plugin_kit::text::shortened(text, SAID_MOST)
}

/// The length of Cloudflare's API tokens of the first form (no prefix).
const TOKEN_LENGTH: usize = 40;
/// The length of its Global API Key (hexadecimal). Account and zone ids are 32 long: kept.
const GLOBAL_KEY_LENGTH: usize = 37;
/// The prefixes of its later tokens and keys (user and account tokens, API keys).
const TOKEN_PREFIXES: [&str; 3] = ["cfut_", "cfat_", "cfk_"];

/// `text` with each token cut to its first four characters: an error may quote one, and errors
/// are shown and given to agents. A token is a word of letters, digits, `-` and `_` that starts
/// with one of [`TOKEN_PREFIXES`], or is [`TOKEN_LENGTH`] long with a letter and a digit in it.
pub fn hide_tokens(text: &str) -> String {
    let is_token_char = |c: char| c.is_ascii_alphanumeric() || c == '-' || c == '_';
    let mut out = String::with_capacity(text.len());
    let mut word = String::new();
    let flush = |word: &mut String, out: &mut String| {
        let prefixed = TOKEN_PREFIXES
            .iter()
            .any(|prefix| word.starts_with(prefix) && word.len() > prefix.len() + 8);
        let long = word.len() == TOKEN_LENGTH
            && word.chars().any(|c| c.is_ascii_alphabetic())
            && word.chars().any(|c| c.is_ascii_digit());
        let global_key = word.len() == GLOBAL_KEY_LENGTH
            && word.chars().all(|c| c.is_ascii_hexdigit())
            && word.chars().any(|c| c.is_ascii_alphabetic())
            && word.chars().any(|c| c.is_ascii_digit());
        if prefixed || long || global_key {
            out.extend(word.chars().take(4));
            out.push('…');
        } else {
            out.push_str(word);
        }
        word.clear();
    };
    for c in text.chars() {
        if is_token_char(c) {
            word.push(c);
        } else {
            flush(&mut word, &mut out);
            out.push(c);
        }
    }
    flush(&mut word, &mut out);
    out
}

/// A time as Cloudflare writes it (`2026-12-10T18:55:19.367Z`), in milliseconds since 1970.
pub fn millis_of(text: &str) -> Option<i64> {
    chrono::DateTime::parse_from_rfc3339(text)
        .ok()
        .map(|time| time.timestamp_millis())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cf_s_errors_say_what_they_mean() {
        assert_eq!(
            trouble_of(
                Words::of(false),
                "\n┌ Error\n│ No authentication token found.\n│\n│ Please set one of the following:\n│   2. Run 'cf auth login' to authenticate via OAuth\n└\n"
            ),
            Trouble::SignedOut
        );
        assert_eq!(
            trouble_of(
                Words::of(false),
                "\n┌ APIError\n│ [10000] Authentication error [code: 10000]\n│ 403 Forbidden · HTTP /zones\n└\n"
            ),
            Trouble::Refused("Authentication error (10000)".into())
        );
        assert_eq!(
            trouble_of(
                Words::of(false),
                "┌ APIError\n│ [7003] Could not route to /client/v4/zones/x/dns_records\n│ 404 Not Found\n└"
            ),
            Trouble::Refused("Could not route to /client/v4/zones/x/dns_records (7003)".into())
        );
        assert_eq!(
            trouble_of(
                Words::of(false),
                "\n┌ Error\n│ fetch failed: getaddrinfo ENOTFOUND api.cloudflare.com\n└\n"
            ),
            Trouble::Failed("fetch failed: getaddrinfo ENOTFOUND api.cloudflare.com".into())
        );
        // cf 1.2's forms (read from the real cf 1.2.0, 2026-12-20).
        assert_eq!(
            trouble_of(
                Words::of(false),
                "\n{\"error\":{\"kind\":\"command\",\"message\":\"No authentication token found.\\n\\nPlease set one of the following:\\n  2. Run 'cf auth login' to authenticate via OAuth\"}}\n"
            ),
            Trouble::SignedOut
        );
        assert_eq!(
            trouble_of(
                Words::of(false),
                "\n{\"error\":{\"kind\":\"api\",\"message\":\"Please enable R2 through the Cloudflare Dashboard.\",\"status\":403,\"errors\":[{\"code\":10042,\"message\":\"Please enable R2 through the Cloudflare Dashboard.\"}],\"messages\":[],\"hint\":\"Check your API token permissions\"}}\n"
            ),
            Trouble::Refused("Please enable R2 through the Cloudflare Dashboard. (10042)".into())
        );
        assert_eq!(
            trouble_of(
                Words::of(false),
                "\n{\"error\":{\"kind\":\"usage\",\"message\":\"Unknown argument: bogus\"}}\n"
            ),
            Trouble::Failed("Unknown argument: bogus".into())
        );
        assert_eq!(
            trouble_of(Words::of(false), ""),
            Trouble::Failed("the cf CLI failed".into())
        );
    }

    #[test]
    fn tokens_are_cut_and_other_words_kept() {
        let forty = "Ab3defghijklmnopqrstuvwxyz0123456789_-Zz";
        assert_eq!(forty.len(), 40);
        assert_eq!(
            hide_tokens(&format!(
                "token {forty} refused; cfut_made-up-token-value too"
            )),
            "token Ab3d… refused; cfut… too"
        );
        // A Global API Key: 37 hexadecimal digits.
        assert_eq!(
            hide_tokens("X-Auth-Key: 0123456789abcdef0123456789abcdef01234 refused"),
            "X-Auth-Key: 0123… refused"
        );
        // Not a token: an id of 32 hex digits, a word of 40 letters, a prefix alone, Chinese.
        for kept in [
            "zone 0123456789abcdef0123456789abcdef",
            "abcdefghijklmnopqrstuvwxyzabcdefghijklmn",
            "cfut_",
            "令牌 cfat_x",
        ] {
            assert_eq!(hide_tokens(kept), kept);
        }
    }

    #[test]
    fn cf_is_found_as_npm_installs_it() {
        let folder = tempfile::tempdir().expect("a folder");
        let bin = folder.path();
        assert!(in_folder(bin).is_none(), "nothing there");
        if cfg!(windows) {
            // npm's global folder: cf.cmd, node_modules/cf/bin/cf, and a node beside them.
            std::fs::write(bin.join("cf.cmd"), "@echo off").expect("written");
            assert!(in_folder(bin).is_none(), "a cf.cmd without its script");
            let script = bin.join("node_modules").join("cf").join("bin");
            std::fs::create_dir_all(&script).expect("made");
            std::fs::write(script.join("cf"), "// cf").expect("written");
            std::fs::write(bin.join("node.exe"), "").expect("written");
            let found = in_folder(bin).expect("found");
            assert_eq!(found.program, bin.join("node.exe"));
            assert_eq!(found.before, [script.join("cf").to_string_lossy()]);
            // The setting naming that cf.cmd: run the same way, with node itself.
            let named = Value::String(bin.join("cf.cmd").to_string_lossy().into_owned());
            let named = program(Some(&named)).expect("found");
            assert_eq!(named.program, bin.join("node.exe"));
            assert_eq!(named.before, found.before);
            // A project's node_modules/.bin: the script at ../cf.
            let dot_bin = bin.join("project").join("node_modules").join(".bin");
            let beside = bin
                .join("project")
                .join("node_modules")
                .join("cf")
                .join("bin");
            std::fs::create_dir_all(&dot_bin).expect("made");
            std::fs::create_dir_all(&beside).expect("made");
            std::fs::write(dot_bin.join("cf.cmd"), "@echo off").expect("written");
            std::fs::write(dot_bin.join("node.exe"), "").expect("written");
            std::fs::write(beside.join("cf"), "// cf").expect("written");
            let found = in_folder(&dot_bin).expect("found");
            assert!(
                found.before[0].ends_with(&format!("cf{0}bin{0}cf", std::path::MAIN_SEPARATOR)),
                "{found:?}"
            );
        } else {
            std::fs::write(bin.join("cf"), "#!/usr/bin/env node").expect("written");
            let found = in_folder(bin).expect("found");
            assert_eq!(found.program, bin.join("cf"));
            assert_eq!(found.before, Vec::<String>::new());
        }
    }

    #[test]
    fn the_paging_line_is_read() {
        let said = "result_info: {\"page\":1,\"per_page\":20,\"count\":1,\"total_count\":7,\"total_pages\":2}\n";
        let info = result_info(said).expect("read");
        assert_eq!(info["total_pages"], 2);
        assert_eq!(result_info("nothing here"), None);
    }

    #[test]
    fn times_are_read() {
        let at = millis_of("2026-12-10T18:55:19Z").expect("read");
        assert_eq!(millis_of("2026-12-10T18:55:19.000Z"), Some(at));
        assert_eq!(millis_of("yesterday"), None);
    }
}
