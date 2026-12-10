//! An XXL-Job admin through the HTTP API its own web page uses: the login form, the executors',
//! jobs' and runs' lists, a run's log (which the admin reads from the executor), and a job run
//! once. Checked against XXL-Job 3.2 and 2.4: the login is `auth/doLogin` in 3.x and `login` in
//! 2.x; logged out, 3.x answers code 203 and 2.x redirects to its login page.
//!
//! Everything a person's admin says is put on one line where it comes in (names, handlers,
//! strategies); the long texts (a job's parameter, a run's messages, a log) are kept as they are
//! and cleaned where they are shown.

use std::time::{Duration, Instant};

use anyhow::{Result, anyhow, bail};
use serde::{Deserialize, Deserializer};
use serde_json::Value;
use ut_plugin_kit::text::{one_line, shortened};

/// One request.
pub const REQUEST_WITHIN: Duration = Duration::from_secs(10);
/// The most jobs, executors and runs read from an admin.
pub const LIST_MOST: usize = 2000;
/// Rows asked for at once.
const PAGE: usize = 500;
/// The biggest answer read.
const ANSWER_MOST: u64 = 16 * 1024 * 1024;
/// The most of a run's log kept.
pub const LOG_MOST: usize = 1024 * 1024;
/// Characters of the admin's reason for a refusal shown.
const REASON_MOST: usize = 300;
/// The admin's code for "done", and 3.x's for "not logged in".
const DONE: i64 = 200;
const NOT_LOGGED_IN: i64 = 203;
/// A session that ends again within this of the last login was ended by another login.
pub const TAKEN_WITHIN: Duration = Duration::from_mins(10);
/// The login paths: 3.x's, then 2.x's.
const LOGINS: [&str; 2] = ["auth/doLogin", "login"];

/// Where an admin is and as whom.
#[derive(Debug, Clone, Default)]
pub struct Target {
    /// The admin's root, as its web page opens: `http://host:8080/xxl-job-admin`.
    pub address: String,
    pub user: String,
    pub password: Option<String>,
}

/// A text the admin may write as `null`.
fn text<'de, D: Deserializer<'de>>(from: D) -> std::result::Result<String, D::Error> {
    Ok(Option::<String>::deserialize(from)?.unwrap_or_default())
}

/// An executor: its app name, title and the addresses registered now.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Group {
    pub id: i64,
    #[serde(deserialize_with = "text")]
    pub appname: String,
    #[serde(deserialize_with = "text")]
    pub title: String,
    /// 0: its machines register themselves (the addresses are those online now); 1: written
    /// by hand (whether they are up is not known).
    pub address_type: i64,
    #[serde(deserialize_with = "text")]
    pub address_list: String,
}

impl Group {
    /// Its addresses were written by hand, not registered by the machines.
    pub fn by_hand(&self) -> bool {
        self.address_type == 1
    }

    /// The executor's addresses online now.
    pub fn addresses(&self) -> Vec<String> {
        self.address_list
            .split(',')
            .map(str::trim)
            .filter(|one| !one.is_empty())
            .map(ToOwned::to_owned)
            .collect()
    }
}

/// A job, as the admin's job list gives it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Job {
    pub id: i64,
    /// Its executor's id.
    #[serde(rename = "jobGroup")]
    pub group: i64,
    #[serde(rename = "jobDesc", deserialize_with = "text")]
    pub desc: String,
    #[serde(deserialize_with = "text")]
    pub author: String,
    #[serde(deserialize_with = "text")]
    pub alarm_email: String,
    #[serde(deserialize_with = "text")]
    pub schedule_type: String,
    #[serde(deserialize_with = "text")]
    pub schedule_conf: String,
    #[serde(deserialize_with = "text")]
    pub misfire_strategy: String,
    #[serde(deserialize_with = "text")]
    pub executor_route_strategy: String,
    #[serde(deserialize_with = "text")]
    pub executor_handler: String,
    /// Kept as written: it may span lines (and hold what only the person should see).
    #[serde(deserialize_with = "text")]
    pub executor_param: String,
    #[serde(deserialize_with = "text")]
    pub executor_block_strategy: String,
    pub executor_timeout: i64,
    pub executor_fail_retry_count: i64,
    #[serde(deserialize_with = "text")]
    pub glue_type: String,
    #[serde(deserialize_with = "text")]
    pub child_job_id: String,
    /// 1: running (scheduled), 0: stopped.
    pub trigger_status: i64,
    /// Milliseconds; 0: none.
    pub trigger_last_time: i64,
    pub trigger_next_time: i64,
}

impl Job {
    pub fn running(&self) -> bool {
        self.trigger_status == 1
    }

    /// Its schedule as the admin writes it (`CRON 0 0 2 * * ?`, `FIX_RATE 60`); empty: none.
    pub fn schedule(&self) -> String {
        match self.schedule_type.as_str() {
            "" | "NONE" => String::new(),
            kind if self.schedule_conf.is_empty() => kind.to_owned(),
            kind => format!("{kind} {}", self.schedule_conf),
        }
    }
}

/// A run (XXL-Job's log row).
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Run {
    pub id: i64,
    pub job_group: i64,
    pub job_id: i64,
    #[serde(deserialize_with = "text")]
    pub executor_address: String,
    #[serde(deserialize_with = "text")]
    pub executor_handler: String,
    #[serde(deserialize_with = "text")]
    pub executor_param: String,
    pub executor_fail_retry_count: i64,
    #[serde(deserialize_with = "text")]
    pub trigger_time: String,
    pub trigger_code: i64,
    /// HTML, as the admin's page shows it (see [`message_text`]).
    #[serde(deserialize_with = "text")]
    pub trigger_msg: String,
    #[serde(deserialize_with = "text")]
    pub handle_time: String,
    pub handle_code: i64,
    #[serde(deserialize_with = "text")]
    pub handle_msg: String,
    /// 0: none yet, 1: no alarm needed, 2: sent, 3: failed to send.
    pub alarm_status: i64,
}

/// How a run came out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    /// Not handed to an executor yet.
    Waiting,
    Running,
    Succeeded,
    Failed,
}

impl Run {
    /// The admin's own rule (its "failed" filter): a trigger or a handling that is neither none
    /// (0) nor done (200) failed.
    pub fn outcome(&self) -> Outcome {
        if self.trigger_code != 0 && self.trigger_code != DONE {
            Outcome::Failed
        } else if self.handle_code == DONE {
            Outcome::Succeeded
        } else if self.handle_code != 0 {
            Outcome::Failed
        } else if self.trigger_code == DONE {
            Outcome::Running
        } else {
            Outcome::Waiting
        }
    }

    pub fn triggered_at(&self) -> Option<i64> {
        millis(&self.trigger_time)
    }

    pub fn handled_at(&self) -> Option<i64> {
        millis(&self.handle_time)
    }
}

/// A time as the admin writes it (`2026-12-10T12:45:48.000+00:00`), in milliseconds; an admin
/// set to write `2026-12-10 20:45:48` is read in this machine's zone.
pub fn millis(text: &str) -> Option<i64> {
    if text.is_empty() {
        return None;
    }
    if let Ok(time) = chrono::DateTime::parse_from_rfc3339(text) {
        return Some(time.timestamp_millis());
    }
    let naive = chrono::NaiveDateTime::parse_from_str(text, "%Y-%m-%d %H:%M:%S").ok()?;
    naive
        .and_local_timezone(chrono::Local)
        .earliest()
        .map(|time| time.timestamp_millis())
}

/// Lines someone else wrote, kept as lines: each break `\n`, each line as [`one_line`] makes it (a
/// tab a space; an escape or other control character U+FFFD), so a log cannot move a terminal's
/// cursor or change its colors where it is printed.
pub fn plain_lines(text: &str) -> String {
    ut_plugin_kit::text::plain_breaks(text)
        .split('\n')
        .map(one_line)
        .collect::<Vec<_>>()
        .join("\n")
}

/// `text` with the entities XXL-Job writes (Spring's `HtmlUtils.htmlEscape`, and `&nbsp;`) read:
/// `&amp;` last, so that `&amp;lt;` (a log's own `&lt;`) stays `&lt;`.
pub fn unescaped(text: &str) -> String {
    text.replace("&nbsp;", " ")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&amp;", "&")
}

/// The admin's HTML message as text: its line breaks kept, tags dropped, entities read, no
/// control character.
pub fn message_text(html: &str) -> String {
    let mut text = String::with_capacity(html.len());
    let mut rest = html;
    while let Some(start) = rest.find('<') {
        text.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        // A tag opens with a letter, `/` or `!`; any other `<` (`<<<<<<`) is the text's own.
        let opens = after
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_alphabetic() || c == '/' || c == '!');
        let end = after.find('>').filter(|_| opens);
        let Some(end) = end else {
            text.push('<');
            rest = after;
            continue;
        };
        let tag = after[..end].trim().to_ascii_lowercase();
        if tag == "br" || tag.starts_with("br ") || tag.starts_with("br/") {
            text.push('\n');
        }
        rest = &after[end + 1..];
    }
    text.push_str(rest);
    let text = unescaped(&text);
    let lines: Vec<String> = plain_lines(&text)
        .lines()
        .map(|line| line.trim().to_owned())
        .collect();
    let mut out = String::new();
    let mut blank = 0;
    for line in lines {
        if line.is_empty() {
            blank += 1;
            if blank > 1 {
                continue;
            }
        } else {
            blank = 0;
        }
        out.push_str(&line);
        out.push('\n');
    }
    out.trim().to_owned()
}

/// What one read of an admin found.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Read {
    pub groups: Vec<Group>,
    pub jobs: Vec<Job>,
    /// Newest first, back to the time asked.
    pub runs: Vec<Run>,
    /// More than [`LIST_MOST`] jobs or runs: the rest not read.
    pub cut: bool,
}

/// What the admin answered, before it is read.
struct Answer {
    status: u16,
    cookies: Vec<String>,
    body: Vec<u8>,
}

pub struct Client {
    agent: ureq::Agent,
    /// The root with a `/` at its end.
    base: String,
    loopback: bool,
    user: String,
    password: String,
    /// The session's cookies as sent back (`name=value; name=value`).
    cookie: String,
    /// When it last logged in again after its session ended.
    relogged: Option<Instant>,
}

/// The admin refused what was asked (no permission, a job not there): its reason.
#[derive(Debug)]
pub struct Refused(String);

impl std::fmt::Display for Refused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Refused {}

/// The session ended twice within [`TAKEN_WITHIN`]: another login of the same user ends it.
#[derive(Debug)]
pub struct SessionTaken {
    pub user: String,
}

impl std::fmt::Display for SessionTaken {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "another login of the user {} ends the plugin's session (XXL-Job 3.x keeps one session a user), so the plugin stopped logging in: give it a user of its own, then read again (R)",
            self.user
        )
    }
}

impl std::error::Error for SessionTaken {}

impl Client {
    /// Logs in to the admin at `target`.
    pub fn connect(target: &Target, until: Instant) -> Result<Self> {
        let address = target.address.trim().trim_end_matches('/');
        let lower = address.to_ascii_lowercase();
        if !lower.starts_with("http://") && !lower.starts_with("https://") {
            bail!("{address} is not an admin's address (http://host:port/xxl-job-admin)");
        }
        let agent = ureq::Agent::config_builder()
            .http_status_as_error(false)
            .max_redirects(0)
            .user_agent(concat!("unifyterm-jobs/", env!("CARGO_PKG_VERSION")))
            .build()
            .into();
        let mut client = Self {
            agent,
            base: format!("{address}/"),
            loopback: ut_plugin_kit::address::is_loopback(address),
            user: target.user.trim().to_owned(),
            password: target.password.clone().unwrap_or_default(),
            cookie: String::new(),
            relogged: None,
        };
        client.login(until)?;
        Ok(client)
    }

    fn shown(&self) -> &str {
        self.base.trim_end_matches('/')
    }

    /// Posts `form` to `path` within the time left.
    fn post(&self, path: &str, form: &[(&str, String)], until: Instant) -> Result<Answer> {
        let left = until.saturating_duration_since(Instant::now());
        if left.is_zero() {
            bail!("{} did not answer in time", self.shown());
        }
        let within = left.min(REQUEST_WITHIN);
        let mut request = self
            .agent
            .post(format!("{}{path}", self.base))
            .header("accept", "application/json");
        if !self.cookie.is_empty() {
            request = request.header("cookie", &self.cookie);
        }
        let mut config = request.config().timeout_global(Some(within));
        if self.loopback {
            config = config.proxy(None);
        }
        let sent = form.iter().map(|(name, value)| (*name, value.as_str()));
        let mut response = config
            .build()
            .send_form(sent)
            .map_err(|error| self.unreached(&error, within))?;
        let status = response.status().as_u16();
        let cookies = response
            .headers()
            .get_all("set-cookie")
            .iter()
            .filter_map(|value| value.to_str().ok())
            .filter_map(|value| value.split(';').next())
            .map(|pair| pair.trim().to_owned())
            .filter(|pair| pair.contains('='))
            .collect();
        let body = response
            .body_mut()
            .with_config()
            .limit(ANSWER_MOST)
            .read_to_vec()
            .map_err(|error| self.unreached(&error, within))?;
        Ok(Answer {
            status,
            cookies,
            body,
        })
    }

    fn unreached(&self, error: &ureq::Error, within: Duration) -> anyhow::Error {
        use std::io::ErrorKind;
        let shown = self.shown();
        let seconds = within.as_secs() + u64::from(within.subsec_nanos() > 0);
        match error {
            ureq::Error::Timeout(_) => anyhow!("no answer from {shown} within {seconds} s"),
            ureq::Error::Io(io) if io.kind() == ErrorKind::TimedOut => {
                anyhow!("no answer from {shown} within {seconds} s")
            }
            ureq::Error::ConnectionFailed => anyhow!("nothing took the connection at {shown}"),
            ureq::Error::Io(io) if io.kind() == ErrorKind::ConnectionRefused => {
                anyhow!("nothing took the connection at {shown}")
            }
            ureq::Error::HostNotFound => anyhow!("the host of {shown} is not known"),
            ureq::Error::BodyExceedsLimit(_) => anyhow!(
                "the answer from {shown} is over {} MiB",
                ANSWER_MOST / (1024 * 1024)
            ),
            other => anyhow!("{shown}: {}", one_line(&other.to_string())),
        }
    }

    /// The admin's login: 3.x's path, then 2.x's.
    fn login(&mut self, until: Instant) -> Result<()> {
        self.cookie.clear();
        let form = [
            ("userName", self.user.clone()),
            ("password", self.password.clone()),
            ("ifRemember", "on".to_owned()),
        ];
        for path in LOGINS {
            let answer = self.post(path, &form, until)?;
            // Not this version's login: 3.x answers 404 to 2.x's; 2.x sends a path it does not
            // know to its login page.
            if answer.status == 404 || is_redirect(answer.status) {
                continue;
            }
            let said: Value = serde_json::from_slice(&answer.body)
                .map_err(|_| anyhow!("no XXL-Job admin at {}", self.shown()))?;
            let code = said.get("code").and_then(Value::as_i64).unwrap_or_default();
            if code != DONE {
                bail!(
                    "{} refused the login: {}",
                    self.shown(),
                    reason(&said, answer.status)
                );
            }
            if answer.cookies.is_empty() {
                bail!("{} let the user in but kept no session", self.shown());
            }
            self.cookie = answer.cookies.join("; ");
            return Ok(());
        }
        bail!(
            "no XXL-Job admin at {}: is it the admin's root, as its web page opens (…/xxl-job-admin)?",
            self.shown()
        )
    }

    /// One of the admin's calls, logged in again once when the session ended.
    fn ask(&mut self, path: &str, form: &[(&str, String)], until: Instant) -> Result<Value> {
        for again in [false, true] {
            let answer = self.post(path, form, until)?;
            let said: Option<Value> = serde_json::from_slice(&answer.body).ok();
            let code = said
                .as_ref()
                .and_then(|said| said.get("code"))
                .and_then(Value::as_i64);
            // 3.x says "not logged in" with code 203, and a refusal (no permission) with 203 too:
            // only its words tell them apart.
            let not_login = code == Some(NOT_LOGGED_IN)
                && said
                    .as_ref()
                    .and_then(|said| said.get("msg"))
                    .and_then(Value::as_str)
                    .is_some_and(|message| message.contains("not login"));
            let logged_out = is_redirect(answer.status)
                || not_login
                || (said.is_none() && answer.body.starts_with(b"<"));
            if logged_out {
                if again {
                    bail!("{} keeps asking to log in", self.shown());
                }
                // A session that ends again soon was ended by another login of the same user
                // (3.x keeps one session a user): logging in again would end that one in turn.
                if self.relogged.is_some_and(|at| at.elapsed() < TAKEN_WITHIN) {
                    return Err(SessionTaken {
                        user: self.user.clone(),
                    }
                    .into());
                }
                self.login(until)?;
                self.relogged = Some(Instant::now());
                continue;
            }
            if answer.status == 404 {
                bail!("{} has no {path}: is it an XXL-Job admin?", self.shown());
            }
            let Some(said) = said else {
                bail!("{} answered {} without JSON", self.shown(), answer.status);
            };
            if answer.status != 200 || code.is_some_and(|code| code != DONE) {
                return Err(Refused(format!(
                    "{} refused: {}",
                    self.shown(),
                    reason(&said, answer.status)
                ))
                .into());
            }
            return Ok(said);
        }
        bail!("{} keeps asking to log in", self.shown())
    }

    /// A paged list, newest or first first, until `keep` says stop, [`LIST_MOST`], or its end.
    ///
    /// Pages are asked by offset: a row added while they are read moves the rest down, and the
    /// next page begins with rows already read. Each id is kept once.
    fn list<T: for<'de> Deserialize<'de>>(
        &mut self,
        path: &str,
        form: &[(&str, String)],
        until: Instant,
        id: impl Fn(&T) -> i64,
        mut keep: impl FnMut(&T) -> bool,
    ) -> Result<(Vec<T>, bool)> {
        let mut all = Vec::new();
        let mut seen = std::collections::HashSet::new();
        let mut offset: u64 = 0;
        loop {
            let mut asked = vec![("start", offset.to_string()), ("length", PAGE.to_string())];
            asked.extend(form.iter().cloned());
            let said = self.ask(path, &asked, until)?;
            let total = said
                .get("recordsTotal")
                .and_then(Value::as_u64)
                .unwrap_or_default();
            let rows: Vec<T> = serde_json::from_value(
                said.get("data")
                    .cloned()
                    .unwrap_or(Value::Array(Vec::new())),
            )
            .map_err(|error| anyhow!("{}: {path} reads as no list ({error})", self.shown()))?;
            let page = rows.len();
            offset += page as u64;
            for row in rows {
                if !keep(&row) {
                    return Ok((all, false));
                }
                if !seen.insert(id(&row)) {
                    continue;
                }
                if all.len() == LIST_MOST {
                    return Ok((all, true));
                }
                all.push(row);
            }
            if page < PAGE || offset >= total {
                return Ok((all, false));
            }
        }
    }

    /// The executors, the jobs, and the runs triggered since `since` (milliseconds).
    pub fn read(&mut self, since: i64, until: Instant) -> Result<Read> {
        let blank = String::new;
        let (groups, _) = self.list::<Group>(
            "jobgroup/pageList",
            &[("appname", blank()), ("title", blank())],
            until,
            |group| group.id,
            |_| true,
        )
        .map_err(|error| match error.downcast::<Refused>() {
            // XXL-Job lists the executors, and every executor's jobs and runs, to admins only.
            Ok(refused) => anyhow!(
                "the user {} may not list the executors (XXL-Job lists them to admins only): give the plugin a user with the admin role. {refused}",
                self.user
            ),
            Err(error) => error,
        })?;
        let (jobs, jobs_cut) = self.list::<Job>(
            "jobinfo/pageList",
            &[
                ("jobGroup", "0".to_owned()),
                ("triggerStatus", "-1".to_owned()),
                ("jobDesc", blank()),
                ("executorHandler", blank()),
                ("author", blank()),
            ],
            until,
            |job| job.id,
            |_| true,
        )?;
        let (runs, runs_cut) = self.list::<Run>(
            "joblog/pageList",
            &[
                ("jobGroup", "0".to_owned()),
                ("jobId", "0".to_owned()),
                ("logStatus", "0".to_owned()),
                ("filterTime", blank()),
            ],
            until,
            |run| run.id,
            |run| run.triggered_at().is_none_or(|at| at >= since),
        )?;
        Ok(plain_read(Read {
            groups,
            jobs,
            runs,
            cut: jobs_cut || runs_cut,
        }))
    }

    /// A run's log, read from its executor through the admin, up to [`LOG_MOST`]; and whether it
    /// was cut there.
    pub fn log(&mut self, run: i64, until: Instant) -> Result<(String, bool)> {
        let mut log = String::new();
        let mut from: i64 = 1;
        loop {
            let said = self.ask(
                "joblog/logDetailCat",
                &[
                    ("logId", run.to_string()),
                    ("fromLineNum", from.to_string()),
                ],
                until,
            )?;
            let content = said.get("content").cloned().unwrap_or(Value::Null);
            // Both versions give the log HTML-escaped, as their page shows it: read as written
            // (shown so, and a parameter it repeats found to be hidden).
            let part = unescaped(
                content
                    .get("logContent")
                    .and_then(Value::as_str)
                    .unwrap_or_default(),
            );
            let to = content
                .get("toLineNum")
                .and_then(Value::as_i64)
                .unwrap_or_default();
            let end = content
                .get("end")
                .or_else(|| content.get("isEnd"))
                .and_then(Value::as_bool)
                .unwrap_or(true);
            if log.len() + part.len() > LOG_MOST {
                let room = LOG_MOST - log.len();
                let mut cut = room;
                while !part.is_char_boundary(cut) {
                    cut -= 1;
                }
                log.push_str(&part[..cut]);
                return Ok((log, true));
            }
            log.push_str(&part);
            // A running run's log ends where it is now: no line further, no next request.
            if end || part.is_empty() || to < from {
                return Ok((log, false));
            }
            from = to + 1;
        }
    }

    /// Runs job `job` once with `parameter` (the admin uses it as given, even empty), on
    /// `addresses` (empty: the job's route strategy chooses).
    pub fn trigger(
        &mut self,
        job: i64,
        parameter: &str,
        addresses: &str,
        until: Instant,
    ) -> Result<()> {
        self.ask(
            "jobinfo/trigger",
            &[
                ("id", job.to_string()),
                ("executorParam", parameter.to_owned()),
                ("addressList", addresses.trim().to_owned()),
            ],
            until,
        )?;
        Ok(())
    }
}

/// A redirect: XXL-Job 2.x sends a request without a session to its login page.
fn is_redirect(status: u16) -> bool {
    matches!(status, 301 | 302 | 303 | 307 | 308)
}

/// The admin's reason, on one line, without the Java behind it (`### Error …`).
fn reason(said: &Value, status: u16) -> String {
    let message = said.get("msg").and_then(Value::as_str).unwrap_or_default();
    let first = message.split("###").next().unwrap_or_default();
    // `x.y.SomeException: what` says `what`; with nothing after it, the exception's name.
    let first = first
        .rsplit_once("Exception: ")
        .map(|(_, what)| what)
        .filter(|what| !what.trim().is_empty())
        .unwrap_or(first);
    let text = shortened(&one_line(first), REASON_MOST);
    if text.is_empty() {
        format!("answer {status}")
    } else {
        text
    }
}

fn plain(text: &mut String) {
    let cleaned = one_line(text);
    if cleaned != *text {
        *text = cleaned;
    }
}

/// A read with every name and word on one line (see the module's words).
fn plain_read(mut read: Read) -> Read {
    for group in &mut read.groups {
        plain(&mut group.appname);
        plain(&mut group.title);
        plain(&mut group.address_list);
    }
    for job in &mut read.jobs {
        for text in [
            &mut job.desc,
            &mut job.author,
            &mut job.alarm_email,
            &mut job.schedule_type,
            &mut job.schedule_conf,
            &mut job.misfire_strategy,
            &mut job.executor_route_strategy,
            &mut job.executor_handler,
            &mut job.executor_block_strategy,
            &mut job.glue_type,
            &mut job.child_job_id,
        ] {
            plain(text);
        }
    }
    for run in &mut read.runs {
        plain(&mut run.executor_address);
        plain(&mut run.executor_handler);
    }
    read
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_run_comes_out_as_the_admin_says() {
        let run = |trigger_code, handle_code| Run {
            trigger_code,
            handle_code,
            ..Run::default()
        };
        assert_eq!(run(500, 0).outcome(), Outcome::Failed, "not triggered");
        assert_eq!(run(200, 0).outcome(), Outcome::Running);
        assert_eq!(run(200, 200).outcome(), Outcome::Succeeded);
        assert_eq!(run(200, 500).outcome(), Outcome::Failed);
        assert_eq!(run(200, 502).outcome(), Outcome::Failed, "timed out");
        assert_eq!(run(0, 0).outcome(), Outcome::Waiting);
    }

    #[test]
    fn times_as_the_admin_writes_them() {
        assert_eq!(
            millis("2026-12-10T12:45:48.000+00:00"),
            Some(1_796_906_748_000)
        );
        assert_eq!(millis(""), None);
        assert_eq!(millis("yesterday"), None);
        assert!(millis("2026-12-10 20:45:48").is_some());
    }

    #[test]
    fn a_trigger_message_reads_as_text() {
        let html = "任务触发类型：手动触发<br>调度机器：10.0.0.5<br><br><span style=\"color:#00c0ef;\" > >>>>>>触发调度<<<<<< </span><br>触发调度：<br>address：http://10.0.0.7:9999/<br>code：200<br>msg：null\u{1b}[2J";
        assert_eq!(
            message_text(html),
            "任务触发类型：手动触发\n调度机器：10.0.0.5\n\n>>>>>>触发调度<<<<<<\n触发调度：\naddress：http://10.0.0.7:9999/\ncode：200\nmsg：null\u{fffd}[2J"
        );
        assert_eq!(message_text("a &lt;b&gt; &amp; c"), "a <b> & c");
        assert_eq!(
            unescaped("a&lt;b &amp; &quot;c&quot; &#39;d&#39; &amp;lt;"),
            "a<b & \"c\" 'd' &lt;"
        );
        assert_eq!(message_text("1 < 2 > 0"), "1 < 2 > 0");
        assert_eq!(message_text("cut <span"), "cut <span");
    }

    #[test]
    fn the_admin_s_reason_comes_without_its_java() {
        let said = serde_json::json!({"code": 500, "msg": "org.springframework.dao.DataIntegrityViolationException:  ### Error updating database.  Cause: com.mysql..."});
        assert_eq!(
            reason(&said, 200),
            "org.springframework.dao.DataIntegrityViolationException:"
        );
        let said = serde_json::json!({"code": 203, "msg": "com.xxl.sso.core.exception.XxlSsoException: not login for path:/jobinfo/pageList"});
        assert_eq!(reason(&said, 200), "not login for path:/jobinfo/pageList");
        let said = serde_json::json!({"code": 500, "msg": "账号或密码错误"});
        assert_eq!(reason(&said, 200), "账号或密码错误");
        assert_eq!(reason(&serde_json::json!({}), 500), "answer 500");
    }

    #[test]
    fn lines_stay_lines_without_their_control_characters() {
        assert_eq!(
            plain_lines("a\r\nb\tc\u{1b}[31md\n"),
            "a\nb c\u{fffd}[31md\n"
        );
        assert_eq!(plain_lines(""), "");
    }

    #[test]
    fn a_job_s_schedule_as_the_admin_writes_it() {
        let job = |kind: &str, conf: &str| Job {
            schedule_type: kind.into(),
            schedule_conf: conf.into(),
            ..Job::default()
        };
        assert_eq!(job("CRON", "0 0 2 * * ?").schedule(), "CRON 0 0 2 * * ?");
        assert_eq!(job("FIX_RATE", "60").schedule(), "FIX_RATE 60");
        assert_eq!(job("NONE", "").schedule(), "");
    }

    #[test]
    fn names_from_the_admin_come_on_one_line() {
        let read = plain_read(Read {
            jobs: vec![Job {
                desc: "report\u{1b}]0;x\u{7}\nnight".into(),
                executor_param: "a\nb".into(),
                ..Job::default()
            }],
            ..Read::default()
        });
        assert_eq!(read.jobs[0].desc, "report\u{fffd}]0;x\u{fffd} night");
        assert_eq!(
            read.jobs[0].executor_param, "a\nb",
            "a parameter is kept as written"
        );
    }
}
