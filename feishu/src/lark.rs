//! lark-cli, run as a child program: finding it, running it with a time limit (`ut-plugin-kit`'s
//! `Program`), and reading what it prints. Every `im` call is `--as user --format json`, and lark-cli prints
//! `{"ok":true,"data":…}` or `{"ok":false,"error":{"message":…}}` on standard output;
//! `auth status` takes no `--format` and prints its JSON as it is.
//!
//! Message text never goes on the command line: `--text` reads a file for a value starting with
//! `@`, so what the person wrote is given on standard input (`--text -`).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context as _, Result, bail};
use chrono::{Local, NaiveDateTime, TimeZone as _};
use serde_json::Value;
use ut_plugin_kit::command::Program;

/// The most of an error message kept for the status line.
const ERROR_MOST: usize = 200;

/// The lark-cli to run: a program and the arguments before each call's own.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Lark {
    program: PathBuf,
    before: Vec<String>,
}

impl Lark {
    /// The lark-cli the settings name (`lark_cli`: a path, or a program and its arguments), or the
    /// one found on PATH.
    pub fn from_setting(setting: Option<&Value>) -> Result<Self> {
        match setting {
            None | Some(Value::Null) => Self::on_path(),
            Some(Value::String(program)) if !program.trim().is_empty() => Ok(Self {
                program: PathBuf::from(program),
                before: Vec::new(),
            }),
            Some(Value::Array(words)) => {
                let words: Vec<String> = words
                    .iter()
                    .filter_map(Value::as_str)
                    .map(str::to_owned)
                    .collect();
                let Some((program, before)) = words.split_first() else {
                    bail!("lark_cli is an empty list")
                };
                Ok(Self {
                    program: PathBuf::from(program),
                    before: before.to_vec(),
                })
            }
            Some(Value::String(_)) => bail!("lark_cli is empty"),
            Some(other) => bail!("lark_cli is neither a path nor a list of words: {other}"),
        }
    }

    /// lark-cli on PATH. On Windows npm puts only `lark-cli.cmd` and `lark-cli.ps1` there, which
    /// would need a shell (and a shell would read `&` and `|` in a message); the program they run
    /// is `node_modules/@larksuite/cli/bin/lark-cli.exe` beside them, and that is what is run.
    fn on_path() -> Result<Self> {
        let path = std::env::var_os("PATH").unwrap_or_default();
        for folder in std::env::split_paths(&path) {
            if let Some(program) = lark_in(&folder) {
                return Ok(Self {
                    program,
                    before: Vec::new(),
                });
            }
        }
        bail!(
            "lark-cli is not on PATH: install it (npm install -g @larksuite/cli) or set lark_cli in the settings"
        )
    }

    /// Runs lark-cli with `args` (and `input` on its standard input), waiting at most `within`;
    /// what it gives (`data`).
    pub fn run(&self, args: &[&str], input: Option<&str>, within: Duration) -> Result<Value> {
        let mut all = args.to_vec();
        all.extend(["--format", "json"]);
        let (out, err, succeeded) = self.output(&all, input, within)?;
        answer(&out, &err, succeeded)
    }

    /// `lark-cli auth status`: the whole JSON it prints (it takes no `--format`, and its answer
    /// has no `ok`).
    pub fn auth_status(&self, within: Duration) -> Result<Value> {
        let (out, err, _) = self.output(&["auth", "status"], None, within)?;
        serde_json::from_str(out.trim()).with_context(|| {
            format!(
                "lark-cli auth status printed no JSON: {}",
                shortened(if out.trim().is_empty() { &err } else { &out })
            )
        })
    }

    /// What lark-cli printed on standard output and error, and whether it succeeded. `within`
    /// counts from before it is started to its output read: all of the call.
    fn output(
        &self,
        args: &[&str],
        input: Option<&str>,
        within: Duration,
    ) -> Result<(String, String, bool)> {
        let program = Program {
            program: self.program.clone(),
            before: self.before.clone(),
        };
        let output = program.run(args, input, &[], within)?;
        Ok((output.out, output.err, output.succeeded))
    }
}
/// Feishu (or lark-cli before it asked) said no: nothing was done.
#[derive(Debug)]
pub struct Refused(String);

impl std::fmt::Display for Refused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Refused {}

/// lark-cli in `folder`, if there.
fn lark_in(folder: &Path) -> Option<PathBuf> {
    if cfg!(windows) {
        let exe = folder.join("lark-cli.exe");
        if exe.is_file() {
            return Some(exe);
        }
        let npm = folder
            .join("node_modules")
            .join("@larksuite")
            .join("cli")
            .join("bin")
            .join("lark-cli.exe");
        (folder.join("lark-cli.cmd").is_file() && npm.is_file()).then_some(npm)
    } else {
        // npm's `lark-cli` is a link to `scripts/run.js`, which starts `bin/lark-cli` and waits:
        // ended at its time limit, node would end and the program it started would not.
        let program = folder.join("lark-cli");
        if !program.is_file() {
            return None;
        }
        Some(
            program
                .canonicalize()
                .ok()
                .and_then(|script| native_beside(&script))
                .unwrap_or(program),
        )
    }
}

/// For npm's `…/@larksuite/cli/scripts/run.js`, the program it runs: `…/@larksuite/cli/bin/lark-cli`.
fn native_beside(script: &Path) -> Option<PathBuf> {
    if script.file_name()? != "run.js" || script.parent()?.file_name()? != "scripts" {
        return None;
    }
    let native = script
        .parent()?
        .parent()?
        .join("bin")
        .join(format!("lark-cli{}", std::env::consts::EXE_SUFFIX));
    native.is_file().then_some(native)
}

/// What lark-cli's output says: its `data`, or its error.
pub fn answer(out: &str, err: &str, succeeded: bool) -> Result<Value> {
    let parsed: Option<Value> = serde_json::from_str(out.trim()).ok();
    match parsed {
        Some(json) if json.get("ok").and_then(Value::as_bool) == Some(true) => {
            Ok(json.get("data").cloned().unwrap_or(Value::Null))
        }
        Some(json) => {
            let message = json
                .pointer("/error/message")
                .and_then(Value::as_str)
                .unwrap_or("an error with no message");
            let scopes: Vec<&str> = json
                .pointer("/error/missing_scopes")
                .and_then(Value::as_array)
                .map(|scopes| scopes.iter().filter_map(Value::as_str).collect())
                .unwrap_or_default();
            if scopes.is_empty() {
                bail!(Refused(shortened(message)))
            }
            bail!(Refused(format!(
                "{}; run: lark-cli auth login --scope \"{}\"",
                shortened(message),
                scopes.join(" ")
            )))
        }
        None if succeeded => bail!("lark-cli printed no JSON: {}", shortened(out)),
        None => bail!(
            "lark-cli failed: {}",
            shortened(if err.trim().is_empty() { out } else { err })
        ),
    }
}

fn shortened(text: &str) -> String {
    ut_plugin_kit::text::shortened(text, ERROR_MOST)
}

/// A chat the person is in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Chat {
    pub id: String,
    pub name: String,
    pub group: bool,
    pub external: bool,
    /// A one-to-one chat with a bot.
    pub bot: bool,
}

/// A message, as the plugin keeps it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Msg {
    pub id: String,
    pub chat: String,
    /// Its place in the chat: later messages have larger numbers.
    pub position: u64,
    pub author: String,
    pub author_id: String,
    /// Milliseconds since 1970.
    pub time: i64,
    pub text: String,
    /// A rich-text message (`post`): its words as lark-cli gives them, which are Markdown (bold,
    /// italic, strikethrough, links, code with its language), for UnifyTerm 0.24 to show as such
    /// ([`post_markdown`]). None: any other message, shown as `text`.
    pub markdown: Option<String>,
}

/// The chats of `+chat-list`, in its order.
pub fn chats(data: &Value) -> Vec<Chat> {
    let rows = data
        .get("chats")
        .and_then(Value::as_array)
        .map_or(&[][..], Vec::as_slice);
    rows.iter()
        .filter_map(|row| {
            let id = row.get("chat_id")?.as_str()?.to_owned();
            if row
                .get("chat_status")
                .and_then(Value::as_str)
                .is_some_and(|status| status != "normal")
            {
                return None;
            }
            let mode = row
                .get("chat_mode")
                .and_then(Value::as_str)
                .unwrap_or("group");
            Some(Chat {
                name: text_of(row, "name").unwrap_or_else(|| id.clone()),
                id,
                group: mode != "p2p",
                external: row
                    .get("external")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
                bot: row.get("p2p_target_type").and_then(Value::as_str) == Some("bot"),
            })
        })
        .collect()
}

/// The messages of `+chat-messages-list` or `+messages-search`, as given.
pub fn messages(data: &Value) -> Vec<Msg> {
    let rows = data
        .get("messages")
        .and_then(Value::as_array)
        .map_or(&[][..], Vec::as_slice);
    rows.iter().filter_map(message).collect()
}

fn message(row: &Value) -> Option<Msg> {
    let id = row.get("message_id")?.as_str()?.to_owned();
    let chat = row.get("chat_id")?.as_str()?.to_owned();
    let position = match row.get("message_position") {
        Some(Value::String(text)) => text.parse().ok()?,
        Some(Value::Number(number)) => number.as_u64()?,
        _ => return None,
    };
    let sender = row.get("sender");
    let author_id = sender
        .and_then(|sender| text_of(sender, "id"))
        .unwrap_or_default();
    // A system message ("Lin joined the group") has no sender.
    let author = sender
        .and_then(|sender| text_of(sender, "name"))
        .or_else(|| (!author_id.is_empty()).then(|| author_id.clone()))
        .unwrap_or_else(|| "Feishu".to_owned());
    let deleted = row.get("deleted").and_then(Value::as_bool).unwrap_or(false);
    let text = if deleted {
        "[recalled]".to_owned()
    } else {
        text_of(row, "content").unwrap_or_else(|| {
            format!(
                "[{}]",
                row.get("msg_type")
                    .and_then(Value::as_str)
                    .unwrap_or("message")
            )
        })
    };
    let time = row
        .get("create_time")
        .and_then(Value::as_str)
        .and_then(millis)
        .unwrap_or_default();
    let post = !deleted && row.get("msg_type").and_then(Value::as_str) == Some("post");
    Some(Msg {
        id,
        chat,
        position,
        author,
        author_id,
        time,
        markdown: post.then(|| text.replace("\r\n", "\n")),
        text: tidy(&text),
    })
}

/// A message's text as lark-cli renders it, made plain: a card (`<card title="T">…</card>`) is
/// its title and its words, a mention (`@Name(ou_…)`) its name.
pub fn tidy(text: &str) -> String {
    let text = text.replace("\r\n", "\n");
    let card = text
        .trim()
        .strip_prefix("<card title=\"")
        .and_then(|rest| rest.split_once("\">"));
    let plain = match card {
        Some((title, body)) => {
            let body = body.trim();
            format!(
                "{title}\n{}",
                body.strip_suffix("</card>").unwrap_or(body).trim()
            )
            .trim()
            .to_owned()
        }
        None => text,
    };
    without_ids(&plain)
}

/// A rich-text message's Markdown as UnifyTerm 0.24 shows it: a mention (`@Name(ou_…)`) as
/// `**@Name**`, and an image (`![…](img_…)`, a Feishu key that only a signed-in client can fetch)
/// as `image`.
pub fn post_markdown(markdown: &str, image: &str) -> String {
    bold_mentions(&without_images(markdown, image))
}

/// Each `![…](img_…)` as `image`.
fn without_images(text: &str, image: &str) -> String {
    let mut kept = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find("![") {
        let after = &rest[at..];
        let marker = after.find("](img_").and_then(|close| {
            after[close..]
                .find(')')
                .map(|end| close + end + 1)
                .filter(|_| !after[..close].contains('\n'))
        });
        if let Some(end) = marker {
            kept.push_str(&rest[..at]);
            kept.push_str(image);
            rest = &after[end..];
        } else {
            kept.push_str(&rest[..at + 2]);
            rest = &rest[at + 2..];
        }
    }
    kept.push_str(rest);
    kept
}

/// Each `@Name(ou_…)` as `**@Name**` (the name from the `@` before the id, on its line).
fn bold_mentions(text: &str) -> String {
    let mut kept = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find("(ou_") {
        let after = &rest[at + 1..];
        let end = after.find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'));
        let name_at = rest[..at]
            .rfind('@')
            .filter(|&name_at| !rest[name_at..at].contains('\n') && at > name_at + 1);
        match (end, name_at) {
            (Some(end), Some(name_at)) if after[end..].starts_with(')') => {
                kept.push_str(&rest[..name_at]);
                kept.push_str("**");
                kept.push_str(rest[name_at..at].trim_end());
                kept.push_str("**");
                rest = &after[end + 1..];
            }
            _ => {
                kept.push_str(&rest[..=at]);
                rest = &rest[at + 1..];
            }
        }
    }
    kept.push_str(rest);
    kept
}

/// The text without the `(ou_…)` after a mentioned name.
fn without_ids(text: &str) -> String {
    let mut kept = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find("(ou_") {
        let after = &rest[at + 1..];
        let end = after.find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'));
        match end {
            Some(end) if after[end..].starts_with(')') => {
                kept.push_str(&rest[..at]);
                rest = &after[end + 1..];
            }
            _ => {
                kept.push_str(&rest[..=at]);
                rest = after;
            }
        }
    }
    kept.push_str(rest);
    kept
}

/// A field's text, when it is there and not empty.
pub fn text_of(row: &Value, key: &str) -> Option<String> {
    row.get(key)
        .and_then(Value::as_str)
        .filter(|text| !text.is_empty())
        .map(str::to_owned)
}

/// A time as lark-cli prints it (`2026-11-30 09:43`, the machine's local time; or milliseconds),
/// as milliseconds since 1970.
pub fn millis(text: &str) -> Option<i64> {
    let text = text.trim();
    if !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit()) {
        return text.parse().ok();
    }
    let local = ["%Y-%m-%d %H:%M:%S", "%Y-%m-%d %H:%M"]
        .iter()
        .find_map(|format| NaiveDateTime::parse_from_str(text, format).ok())?;
    Local
        .from_local_datetime(&local)
        .earliest()
        .map(|time| time.timestamp_millis())
}

/// `+messages-read-status`: whether the person has read each message (by id).
pub fn read_status(data: &Value) -> HashMap<String, bool> {
    let rows = data
        .get("items")
        .and_then(Value::as_array)
        .map_or(&[][..], Vec::as_slice);
    rows.iter()
        .filter_map(|row| {
            Some((
                row.get("message_id")?.as_str()?.to_owned(),
                row.get("is_read")?.as_bool()?,
            ))
        })
        .collect()
}

/// `auth status`: the person's open_id.
pub fn open_id(status: &Value) -> Option<String> {
    status
        .pointer("/identities/user/openId")
        .and_then(Value::as_str)
        .map(str::to_owned)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn output_is_its_data_or_its_error() {
        let data = answer(r#"{"ok":true,"data":{"chats":[]}}"#, "", true).expect("data");
        assert_eq!(data, json!({"chats": []}));
        let refused = answer(
            r#"{"ok":false,"error":{"message":"invalid container_id"}}"#,
            "",
            false,
        );
        assert_eq!(
            format!("{:#}", refused.expect_err("error")),
            "invalid container_id"
        );
        let crashed = answer("", "panic: something", false).expect_err("no JSON");
        assert!(format!("{crashed:#}").contains("panic: something"));
        let odd = answer("hello", "", true).expect_err("not JSON");
        assert!(format!("{odd:#}").contains("no JSON"));
        let long = answer("", &"x".repeat(1000), false).expect_err("long");
        assert!(
            format!("{long:#}").chars().count() < 260,
            "an error is kept short"
        );
    }

    #[test]
    fn chats_are_read_in_order_and_dissolved_ones_left_out() {
        let read = chats(&json!({"chats": [
            {"chat_id": "oc_1", "name": "Helper Bot", "chat_mode": "p2p", "chat_status": "normal", "p2p_target_type": "bot"},
            {"chat_id": "oc_2", "name": "Team", "chat_mode": "group", "external": true},
            {"chat_id": "oc_3", "name": "Gone", "chat_mode": "group", "chat_status": "dissolved"},
            {"name": "no id"}
        ]}));
        let ids: Vec<&str> = read.iter().map(|chat| chat.id.as_str()).collect();
        assert_eq!(ids, ["oc_1", "oc_2"]);
        assert!(!read[0].group && read[0].bot && !read[0].external);
        assert!(read[1].group && !read[1].bot && read[1].external);
    }

    #[test]
    fn a_message_keeps_its_place_author_time_and_text() {
        let read = messages(&json!({"messages": [
            {"message_id": "om_1", "chat_id": "oc_1", "message_position": "315", "create_time": "2026-11-30 09:43",
             "content": "line one\r\nline two", "sender": {"id": "ou_a", "name": "Lin"}},
            {"message_id": "om_2", "chat_id": "oc_1", "message_position": 316, "deleted": true,
             "content": "secret", "sender": {"id": "ou_b"}},
            {"message_id": "om_3", "chat_id": "oc_1", "message_position": "x"},
            {"message_id": "om_4", "chat_id": "oc_1", "message_position": "317", "msg_type": "image"}
        ]}));
        assert_eq!(read.len(), 3, "a message with no place is left out");
        assert_eq!(
            (
                read[0].position,
                read[0].author.as_str(),
                read[0].text.as_str()
            ),
            (315, "Lin", "line one\nline two")
        );
        assert_eq!(read[0].time, millis("2026-11-30 09:43").expect("a time"));
        assert_eq!(
            (read[1].author.as_str(), read[1].text.as_str()),
            ("ou_b", "[recalled]"),
            "no name: the id"
        );
        assert_eq!(read[2].text, "[image]", "no text: its kind");
    }

    #[test]
    fn a_card_is_its_title_and_words_and_a_mention_its_name() {
        let card = "<card title=\"[发布申请] 自动审核通过\">\n@林(ou_1234abcd)修改并提交了“MyApp”\n[查看](https://x)\n</card>";
        assert_eq!(
            tidy(card),
            "[发布申请] 自动审核通过\n@林修改并提交了“MyApp”\n[查看](https://x)"
        );
        assert_eq!(
            tidy("<card title=\"Only a title\">\n</card>"),
            "Only a title"
        );
        assert_eq!(
            tidy("a (ou_ not closed"),
            "a (ou_ not closed",
            "not a mention: kept"
        );
        assert_eq!(tidy("x (ou_a b) y"), "x (ou_a b) y");
        assert_eq!(tidy("@A(ou_1) and @B(ou_2)."), "@A and @B.");
        assert_eq!(tidy("ends (ou_"), "ends (ou_");
        assert_eq!(
            tidy("<card title=\"broken"),
            "<card title=\"broken",
            "no end of the title: as it is"
        );
    }

    #[test]
    fn a_rich_text_message_is_markdown_with_mentions_bold_and_images_named() {
        assert_eq!(
            post_markdown("@A(ou_1) and @B(ou_2).", "[图片]"),
            "**@A** and **@B**."
        );
        assert_eq!(
            post_markdown(
                "see ![Image](img_v3_ab) and ![x](https://e.com/p.png)",
                "[图片]"
            ),
            "see [图片] and ![x](https://e.com/p.png)",
            "a Feishu key named; a web image left to UnifyTerm"
        );
        assert_eq!(
            post_markdown("```rust\nfn main() {}\n```\n~~old~~ *new*", "[图片]"),
            "```rust\nfn main() {}\n```\n~~old~~ *new*",
            "what is already Markdown stays as it is"
        );
        assert_eq!(
            post_markdown("a (ou_1) b, @\n(ou_2), ![no end](img_x", "[图片]"),
            "a (ou_1) b, @\n(ou_2), ![no end](img_x",
            "no name before an id, or a name on another line, or no end: as it is"
        );
        assert_eq!(post_markdown("", "[图片]"), "");

        // Only a rich-text message that is still there is Markdown.
        let read = messages(&json!({"messages": [
            {"message_id": "om_p", "chat_id": "oc_1", "message_position": "1", "msg_type": "post",
             "content": "**x**\r\ny"},
            {"message_id": "om_d", "chat_id": "oc_1", "message_position": "2", "msg_type": "post",
             "deleted": true, "content": "**gone**"},
            {"message_id": "om_t", "chat_id": "oc_1", "message_position": "3", "msg_type": "text",
             "content": "*not* markdown"}
        ]}));
        let markdown: Vec<Option<&str>> = read.iter().map(|msg| msg.markdown.as_deref()).collect();
        assert_eq!(markdown, [Some("**x**\ny"), None, None]);
    }

    #[test]
    fn npm_s_script_is_passed_over_for_the_program_it_runs() {
        let folder = tempfile::tempdir().expect("a folder");
        let cli = folder.path().join("@larksuite").join("cli");
        std::fs::create_dir_all(cli.join("scripts")).expect("scripts");
        std::fs::create_dir_all(cli.join("bin")).expect("bin");
        let script = cli.join("scripts").join("run.js");
        std::fs::write(&script, "").expect("written");
        assert_eq!(native_beside(&script), None, "no program beside it: none");
        let native = cli
            .join("bin")
            .join(format!("lark-cli{}", std::env::consts::EXE_SUFFIX));
        std::fs::write(&native, "").expect("written");
        assert_eq!(native_beside(&script), Some(native));
        assert_eq!(
            native_beside(&cli.join("bin").join("other.js")),
            None,
            "not npm's script"
        );
    }

    #[test]
    fn a_refusal_says_how_to_get_a_missing_scope() {
        let error = answer(
            r#"{"ok":false,"error":{"message":"missing required scope(s): im:message.send_as_user","missing_scopes":["im:message.send_as_user"]}}"#,
            "",
            false,
        )
        .expect_err("refused");
        assert!(
            error.downcast_ref::<Refused>().is_some(),
            "Feishu said no: nothing was done"
        );
        assert!(
            format!("{error:#}")
                .ends_with("run: lark-cli auth login --scope \"im:message.send_as_user\""),
            "{error:#}"
        );
        let crashed = answer("", "boom", false).expect_err("no JSON");
        assert!(
            crashed.downcast_ref::<Refused>().is_none(),
            "a crash is no refusal: it may have done it"
        );
    }

    #[test]
    fn times_are_local_minutes_seconds_or_milliseconds() {
        let minute = millis("2026-11-30 09:43").expect("minutes");
        assert_eq!(millis("2026-11-30 09:43:30"), Some(minute + 30_000));
        assert_eq!(millis("1764384120000"), Some(1_764_384_120_000));
        assert_eq!(millis("yesterday"), None);
        assert_eq!(millis(""), None);
    }

    #[test]
    fn read_status_and_open_id() {
        let read = read_status(
            &json!({"items": [{"message_id": "om_1", "is_read": true}, {"message_id": "om_2"}]}),
        );
        assert_eq!(read.len(), 1);
        assert_eq!(read.get("om_1"), Some(&true));
        let status = json!({"identities": {"user": {"openId": "ou_me"}}});
        assert_eq!(open_id(&status).as_deref(), Some("ou_me"));
        assert_eq!(open_id(&json!({})), None);
    }

    #[test]
    fn the_setting_names_a_program_or_a_program_and_its_words() {
        let one = Lark::from_setting(Some(&json!("C:/bin/lark-cli.exe"))).expect("a path");
        assert_eq!(
            (one.program, one.before.len()),
            (PathBuf::from("C:/bin/lark-cli.exe"), 0)
        );
        let words = Lark::from_setting(Some(&json!(["node", "run.js"]))).expect("words");
        assert_eq!(
            (words.program, words.before),
            (PathBuf::from("node"), vec!["run.js".to_owned()])
        );
        assert!(Lark::from_setting(Some(&json!([]))).is_err());
        assert!(Lark::from_setting(Some(&json!(3))).is_err());
        let empty = Lark::from_setting(Some(&json!("  "))).expect_err("empty");
        assert_eq!(format!("{empty:#}"), "lark_cli is empty");
    }

    #[test]
    fn a_message_with_no_sender_is_feishu_s() {
        let read = messages(&json!({"messages": [
            {"message_id": "om_s", "chat_id": "oc_1", "message_position": "1", "msg_type": "system",
             "content": "Lin joined the group"}
        ]}));
        assert_eq!(
            (read[0].author.as_str(), read[0].author_id.as_str()),
            ("Feishu", "")
        );
    }
}
