//! gh, run as a child, and what its answers are read as. Every read is `gh api` (REST or GraphQL)
//! `gh pr|issue view --json` or `gh pr diff`; every write is a `gh` command the person (or nobody) asked for.
//! Text the person wrote goes on standard input (`--body-file -`), never on the command line.

use std::time::Duration;

use anyhow::{Context as _, Result, bail};
use chrono::DateTime;
use serde_json::Value;
use ut_plugin_kit::command::Program;
use ut_plugin_kit::text::shortened;

/// The most of an error kept for the status line.
const ERROR_MOST: usize = 200;
/// The open pull requests read: the newest made, as GitHub orders them.
const PRS_MOST: u32 = 30;
/// The latest reviews of each pull request read, to tell where its review stands.
const REVIEWS_MOST: u32 = 20;

/// gh, what its environment is given (the proxy), and the words that say it is not signed in.
#[derive(Debug, Clone)]
pub struct Gh {
    program: Program,
    env: Vec<(String, String)>,
    sign_in: &'static str,
}

/// gh is not signed in: nothing can be read until the person signs in. It says so in the
/// person's words, and how to sign in, wherever it is shown.
#[derive(Debug)]
pub struct SignedOut(pub &'static str);

impl std::fmt::Display for SignedOut {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.0)
    }
}

impl std::error::Error for SignedOut {}

impl Gh {
    pub fn new(program: Program, proxy: Option<&str>, sign_in: &'static str) -> Self {
        // gh (Go) takes its proxy from the environment, socks5:// too.
        let env = proxy
            .map(|proxy| {
                ["HTTPS_PROXY", "HTTP_PROXY"]
                    .map(|name| (name.to_owned(), proxy.to_owned()))
                    .to_vec()
            })
            .unwrap_or_default();
        Self {
            program,
            env,
            sign_in,
        }
    }

    /// Runs gh with `args` (and `input`), waiting at most `within`: what it printed, or why it
    /// failed.
    pub fn text(&self, args: &[&str], input: Option<&str>, within: Duration) -> Result<String> {
        let env: Vec<(&str, &str)> = self
            .env
            .iter()
            .map(|(name, value)| (name.as_str(), value.as_str()))
            .collect();
        let output = self.program.run(args, input, &env, within)?;
        if output.succeeded {
            return Ok(output.out);
        }
        let said = if output.err.trim().is_empty() {
            &output.out
        } else {
            &output.err
        };
        if said.contains("gh auth login") {
            return Err(anyhow::Error::new(SignedOut(self.sign_in)));
        }
        bail!(
            "gh {} failed: {}",
            args.iter().take(2).copied().collect::<Vec<_>>().join(" "),
            shortened(said, ERROR_MOST)
        )
    }

    /// Runs gh and reads its output as JSON.
    pub fn json(&self, args: &[&str], within: Duration) -> Result<Value> {
        let out = self.text(args, None, within)?;
        serde_json::from_str(out.trim()).with_context(|| {
            format!(
                "gh {} printed no JSON: {}",
                args.first().copied().unwrap_or_default(),
                shortened(&out, ERROR_MOST)
            )
        })
    }

    /// The person's notifications, newest first: unread and read, or only those they take part
    /// in.
    pub fn notifications(
        &self,
        participating: bool,
        most: u32,
        within: Duration,
    ) -> Result<Vec<Note>> {
        let path = format!("notifications?all=true&participating={participating}&per_page={most}");
        Ok(notes(&self.json(&["api", &path], within)?))
    }

    /// The person's login and open pull requests, with their checks and reviews.
    pub fn my_prs(&self, within: Duration) -> Result<(Option<String>, Vec<Pr>)> {
        // Not `search` with author:@me, and not `reviewDecision`: GitHub gave up on each after 12
        // seconds here, every time (the decision weighs every branch rule of the repository).
        // The viewer's own pull requests with their latest reviews take 2 to 5.
        let query = format!(
            "query{{viewer{{login pullRequests(states:OPEN,last:{PRS_MOST}){{nodes{{number title url updatedAt isDraft \
             repository{{nameWithOwner}} reviews(last:{REVIEWS_MOST}){{nodes{{state author{{login}}}}}} \
             commits(last:1){{nodes{{commit{{statusCheckRollup{{state}}}}}}}}}}}}}}}}"
        );
        let field = format!("query={query}");
        let data = self.json(&["api", "graphql", "-f", &field], within)?;
        if let Some(why) = data.pointer("/errors/0/message").and_then(Value::as_str) {
            bail!("GitHub said: {}", shortened(why, ERROR_MOST));
        }
        let login = data
            .pointer("/data/viewer/login")
            .and_then(Value::as_str)
            .map(str::to_owned);
        Ok((login, prs(&data)))
    }

    /// Marks a notification read on GitHub.
    pub fn mark_read(&self, id: &str, within: Duration) -> Result<()> {
        let path = format!("notifications/threads/{}", digits(id)?);
        self.text(&["api", "-X", "PATCH", &path], None, within)
            .map(drop)
    }

    /// A pull request or an issue, as `gh pr|issue view --json` gives it.
    pub fn view(&self, target: &Target, within: Duration) -> Result<Value> {
        let number = target.number.to_string();
        let (kind, fields) = if target.pr {
            (
                "pr",
                "number,title,state,isDraft,author,body,url,createdAt,comments,reviews,\
                 statusCheckRollup,headRefName,headRefOid,baseRefName,additions,deletions,changedFiles",
            )
        } else {
            (
                "issue",
                "number,title,state,author,body,url,createdAt,comments",
            )
        };
        self.json(
            &[kind, "view", &number, "-R", &target.repo, "--json", fields],
            within,
        )
    }

    /// A pull request's changes, as a unified diff. gh sets off the terminal's codes in it.
    pub fn diff(&self, target: &Target, within: Duration) -> Result<String> {
        let number = target.number.to_string();
        self.text(
            &[
                "pr",
                "diff",
                &number,
                "-R",
                &target.repo,
                "--color",
                "never",
            ],
            None,
            within,
        )
    }

    /// Posts `body` as a comment on the pull request or issue.
    pub fn comment(&self, target: &Target, body: &str, within: Duration) -> Result<()> {
        let number = target.number.to_string();
        let kind = if target.pr { "pr" } else { "issue" };
        self.text(
            &[
                kind,
                "comment",
                &number,
                "-R",
                &target.repo,
                "--body-file",
                "-",
            ],
            Some(body),
            within,
        )
        .map(drop)
    }

    pub fn approve(&self, target: &Target, within: Duration) -> Result<()> {
        let number = target.number.to_string();
        self.text(
            &["pr", "review", &number, "-R", &target.repo, "--approve"],
            None,
            within,
        )
        .map(drop)
    }

    /// Reruns the failed workflow runs of the pull request's newest commit; how many.
    pub fn rerun_failed(&self, target: &Target, within: Duration) -> Result<usize> {
        let until = std::time::Instant::now() + within;
        let left = || until.saturating_duration_since(std::time::Instant::now());
        let number = target.number.to_string();
        let head = self.json(
            &[
                "pr",
                "view",
                &number,
                "-R",
                &target.repo,
                "--json",
                "headRefOid",
            ],
            left(),
        )?;
        let sha = head
            .get("headRefOid")
            .and_then(Value::as_str)
            .context("gh gave no head commit")?;
        let runs = self.json(
            &[
                "run",
                "list",
                "-R",
                &target.repo,
                "--commit",
                sha,
                "--json",
                "databaseId,conclusion,status",
            ],
            left(),
        )?;
        let failed: Vec<String> = runs
            .as_array()
            .into_iter()
            .flatten()
            .filter(|run| {
                matches!(
                    run.get("conclusion").and_then(Value::as_str),
                    Some("failure" | "timed_out" | "cancelled" | "startup_failure")
                )
            })
            .filter_map(|run| run.get("databaseId").and_then(Value::as_u64))
            .map(|id| id.to_string())
            .collect();
        for id in &failed {
            self.text(
                &["run", "rerun", id, "--failed", "-R", &target.repo],
                None,
                left(),
            )?;
        }
        Ok(failed.len())
    }
}

/// A notification's id is GitHub's number; nothing else goes into an address.
fn digits(id: &str) -> Result<&str> {
    if !id.is_empty() && id.bytes().all(|b| b.is_ascii_digit()) {
        Ok(id)
    } else {
        bail!("{id:?} is no notification")
    }
}

/// A notification, as the plugin keeps it.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Note {
    pub id: String,
    pub unread: bool,
    pub reason: String,
    pub updated: i64,
    pub title: String,
    /// GitHub's subject type: `PullRequest`, `Issue`, `Release`, `Discussion`, `CheckSuite`, …
    pub kind: String,
    pub repo: String,
    /// The subject's API address, when it has one.
    pub api_url: Option<String>,
}

impl Note {
    /// The pull request or issue it is about, when it is about one.
    pub fn target(&self) -> Option<Target> {
        let url = self.api_url.as_deref()?;
        let rest = url.split("/repos/").nth(1)?;
        let parts: Vec<&str> = rest.split('/').collect();
        let [owner, repo, kind, number] = parts.as_slice() else {
            return None;
        };
        let pr = match *kind {
            "pulls" => true,
            "issues" => false,
            _ => return None,
        };
        Some(Target {
            repo: format!("{owner}/{repo}"),
            number: number.parse().ok()?,
            pr,
        })
    }

    /// Its page on github.com.
    pub fn page(&self) -> String {
        let repo = format!("https://github.com/{}", self.repo);
        if let Some(target) = self.target() {
            return target.page();
        }
        let tail = self
            .api_url
            .as_deref()
            .and_then(|url| url.split("/repos/").nth(1))
            .map(|rest| rest.split('/').skip(2).collect::<Vec<_>>());
        match (self.kind.as_str(), tail.as_deref()) {
            ("Commit", Some(["commits", sha])) => format!("{repo}/commit/{sha}"),
            ("Release", _) => format!("{repo}/releases"),
            ("Discussion", _) => format!("{repo}/discussions"),
            ("CheckSuite", _) => format!("{repo}/actions"),
            _ => repo,
        }
    }
}

/// A pull request or issue: its repository (`owner/name`) and number.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Target {
    pub repo: String,
    pub number: u64,
    pub pr: bool,
}

impl Target {
    /// `owner/name#12`, as the plugin names a pull request in its lists.
    pub fn named(id: &str, pr: bool) -> Option<Self> {
        let (repo, number) = id.rsplit_once('#')?;
        let (owner, name) = repo.split_once('/')?;
        // GitHub's names: letters, digits, - _ and dots, never only dots (`..` would climb out of
        // an address).
        let fine = |part: &str| {
            !part.is_empty()
                && !part.starts_with('-')
                && part.bytes().any(|b| b != b'.')
                && part
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
        };
        (fine(owner) && fine(name)).then_some(())?;
        Some(Self {
            repo: repo.to_owned(),
            number: number.parse().ok().filter(|n| *n > 0)?,
            pr,
        })
    }

    pub fn id(&self) -> String {
        format!("{}#{}", self.repo, self.number)
    }

    pub fn page(&self) -> String {
        let kind = if self.pr { "pull" } else { "issues" };
        format!("https://github.com/{}/{kind}/{}", self.repo, self.number)
    }
}

/// The checks of a commit, all together.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Ci {
    Passing,
    Failing,
    Pending,
}

/// One of the person's open pull requests.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Pr {
    pub target: (String, u64),
    pub title: String,
    pub updated: i64,
    pub draft: bool,
    pub ci: Option<Ci>,
    /// Where its reviews stand ([`review_of`]): `APPROVED`, `CHANGES_REQUESTED`, or none.
    pub review: Option<String>,
}

impl Pr {
    pub fn target(&self) -> Target {
        Target {
            repo: self.target.0.clone(),
            number: self.target.1,
            pr: true,
        }
    }
}

/// Milliseconds of an RFC 3339 time; 0 when unreadable.
pub fn millis(value: Option<&Value>) -> i64 {
    value
        .and_then(Value::as_str)
        .and_then(|text| DateTime::parse_from_rfc3339(text).ok())
        .map_or(0, |time| time.timestamp_millis())
}

fn string(value: &Value, pointer: &str) -> String {
    value
        .pointer(pointer)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned()
}

/// The notifications in `GET /notifications`' answer, newest first; rows with no id are skipped.
pub fn notes(data: &Value) -> Vec<Note> {
    let mut notes: Vec<Note> = data
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|row| {
            let id = row.get("id").and_then(Value::as_str)?.to_owned();
            digits(&id).ok()?;
            Some(Note {
                id,
                unread: row.get("unread").and_then(Value::as_bool).unwrap_or(false),
                reason: string(row, "/reason"),
                updated: millis(row.get("updated_at")),
                title: string(row, "/subject/title"),
                kind: string(row, "/subject/type"),
                repo: string(row, "/repository/full_name"),
                api_url: row
                    .pointer("/subject/url")
                    .and_then(Value::as_str)
                    .map(str::to_owned),
            })
        })
        .collect();
    notes.sort_by(|a, b| b.updated.cmp(&a.updated).then_with(|| a.id.cmp(&b.id)));
    notes
}

/// The pull requests in the viewer query's answer, most lately changed first.
pub fn prs(data: &Value) -> Vec<Pr> {
    let mut prs: Vec<Pr> = data
        .pointer("/data/viewer/pullRequests/nodes")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|node| {
            let repo = node
                .pointer("/repository/nameWithOwner")?
                .as_str()?
                .to_owned();
            let number = node.get("number")?.as_u64()?;
            let ci = match node
                .pointer("/commits/nodes/0/commit/statusCheckRollup/state")
                .and_then(Value::as_str)
            {
                Some("SUCCESS") => Some(Ci::Passing),
                Some("FAILURE" | "ERROR") => Some(Ci::Failing),
                Some("PENDING" | "EXPECTED") => Some(Ci::Pending),
                _ => None,
            };
            Some(Pr {
                target: (repo, number),
                title: string(node, "/title"),
                updated: millis(node.get("updatedAt")),
                draft: node
                    .get("isDraft")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
                ci,
                review: review_of(node),
            })
        })
        .collect();
    prs.sort_by(|a, b| {
        b.updated
            .cmp(&a.updated)
            .then_with(|| a.target.cmp(&b.target))
    });
    prs
}

/// Where a pull request's reviews stand, from each reviewer's latest that decides
/// (`APPROVED`, `CHANGES_REQUESTED`, `DISMISSED`): changes asked by anyone, else approved by
/// anyone, else nothing. Not GitHub's own decision, which also weighs the branch's rules.
fn review_of(node: &Value) -> Option<String> {
    let mut latest: Vec<(&str, &str)> = Vec::new();
    for review in node
        .pointer("/reviews/nodes")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let state = review
            .get("state")
            .and_then(Value::as_str)
            .unwrap_or_default();
        if !matches!(state, "APPROVED" | "CHANGES_REQUESTED" | "DISMISSED") {
            continue;
        }
        let author = review
            .pointer("/author/login")
            .and_then(Value::as_str)
            .unwrap_or("ghost");
        latest.retain(|(who, _)| *who != author);
        latest.push((author, state));
    }
    let any = |wanted: &str| latest.iter().any(|(_, state)| *state == wanted);
    if any("CHANGES_REQUESTED") {
        Some("CHANGES_REQUESTED".to_owned())
    } else if any("APPROVED") {
        Some("APPROVED".to_owned())
    } else {
        None
    }
}

/// A pull request's or issue's text with the HTML comments of its template left out.
pub fn without_comments(text: &str) -> String {
    let mut kept = String::new();
    let mut rest = text;
    while let Some(start) = rest.find("<!--") {
        kept.push_str(&rest[..start]);
        match rest[start..].find("-->") {
            Some(end) => rest = &rest[start + end + 3..],
            None => {
                rest = "";
            }
        }
    }
    kept.push_str(rest);
    kept.trim().to_owned()
}

/// A check's mark: passed, failed, or neither yet.
pub fn check_mark(check: &Value) -> &'static str {
    let conclusion = check
        .get("conclusion")
        .or_else(|| check.get("state"))
        .and_then(Value::as_str)
        .unwrap_or_default();
    match conclusion.to_ascii_uppercase().as_str() {
        "SUCCESS" | "NEUTRAL" | "SKIPPED" => "✓",
        "FAILURE" | "ERROR" | "TIMED_OUT" | "CANCELLED" | "ACTION_REQUIRED" | "STARTUP_FAILURE" => {
            "✗"
        }
        _ => "●",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// A stand-in for a row of what `gh api notifications` gives.
    fn note_row(id: &str, unread: bool, reason: &str, url: &str) -> Value {
        json!({"id": id, "unread": unread, "reason": reason, "updated_at": "2026-12-01T08:00:00Z",
               "subject": {"title": "T", "type": "PullRequest", "url": url},
               "repository": {"full_name": "o/r"}})
    }

    #[test]
    fn a_notification_names_its_pull_request_and_its_page() {
        let rows = json!([
            note_row("2", true, "review_requested", "https://api.github.com/repos/o/r/pulls/12"),
            note_row("1", false, "mention", "https://api.github.com/repos/o/r/issues/7"),
            {"id": "x9", "subject": {}},
            {"subject": {}}
        ]);
        let notes = notes(&rows);
        assert_eq!(notes.len(), 2, "rows with no number id are skipped");
        assert_eq!(notes[0].id, "1", "the same time: by id");
        let pr = notes[1].target().expect("a pull request");
        assert_eq!((pr.repo.as_str(), pr.number, pr.pr), ("o/r", 12, true));
        assert_eq!(pr.page(), "https://github.com/o/r/pull/12");
        assert_eq!(notes[0].page(), "https://github.com/o/r/issues/7");
        let release = Note {
            kind: "Release".into(),
            api_url: Some("https://api.github.com/repos/o/r/releases/5".into()),
            ..notes[0].clone()
        };
        assert_eq!(release.target(), None);
        assert_eq!(release.page(), "https://github.com/o/r/releases");
        let commit = Note {
            kind: "Commit".into(),
            api_url: Some("https://api.github.com/repos/o/r/commits/abc".into()),
            ..notes[0].clone()
        };
        assert_eq!(commit.page(), "https://github.com/o/r/commit/abc");
    }

    #[test]
    fn a_pull_request_is_named_only_by_a_repository_and_a_number() {
        let target = Target::named("o-1/r.x#5", true).expect("named");
        assert_eq!(target.id(), "o-1/r.x#5");
        for bad in [
            "o/r", "o#5", "o/r#0", "o/r#x", "-o/r#1", "o/r;x#1", "/r#1", "o/r/s#1", "../x#1",
            "o/..#1", "./r#1",
        ] {
            assert_eq!(Target::named(bad, true), None, "{bad} taken");
        }
    }

    #[test]
    fn the_pull_requests_carry_their_checks_and_reviews() {
        let node = |number: u64, state: Value, updated: &str| {
            json!({"number": number, "title": "t", "updatedAt": updated, "isDraft": number == 3,
                   "repository": {"nameWithOwner": "o/r"},
                   "commits": {"nodes": [{"commit": {"statusCheckRollup": state}}]}})
        };
        let data = json!({"data": {"viewer": {"pullRequests": {"nodes": [
            node(1, json!({"state": "SUCCESS"}), "2026-12-01T01:00:00Z"),
            node(2, json!({"state": "ERROR"}), "2026-12-01T03:00:00Z"),
            node(3, json!(null), "2026-12-01T02:00:00Z"),
            node(4, json!({"state": "EXPECTED"}), "2026-11-01T02:00:00Z"),
            {"title": "no number"}
        ]}}}});
        let prs = prs(&data);
        let order: Vec<u64> = prs.iter().map(|pr| pr.target.1).collect();
        assert_eq!(order, [2, 3, 1, 4], "lately changed first");
        assert_eq!(prs[0].ci, Some(Ci::Failing));
        assert_eq!(prs[1].ci, None, "no checks");
        assert!(prs[1].draft);
        assert_eq!(prs[2].ci, Some(Ci::Passing));
        assert_eq!(prs[3].ci, Some(Ci::Pending));
    }

    #[test]
    fn a_review_stands_by_each_reviewer_s_latest() {
        let review =
            |author: &str, state: &str| json!({"state": state, "author": {"login": author}});
        let of = |reviews: Vec<Value>| review_of(&json!({"reviews": {"nodes": reviews}}));
        assert_eq!(of(vec![]), None);
        assert_eq!(
            of(vec![review("a", "COMMENTED")]),
            None,
            "a comment decides nothing"
        );
        assert_eq!(
            of(vec![review("a", "APPROVED")]).as_deref(),
            Some("APPROVED")
        );
        assert_eq!(
            of(vec![
                review("a", "APPROVED"),
                review("b", "CHANGES_REQUESTED")
            ])
            .as_deref(),
            Some("CHANGES_REQUESTED"),
            "changes asked by anyone"
        );
        assert_eq!(
            of(vec![
                review("b", "CHANGES_REQUESTED"),
                review("b", "APPROVED")
            ])
            .as_deref(),
            Some("APPROVED"),
            "b's latest"
        );
        assert_eq!(
            of(vec![review("b", "APPROVED"), review("b", "COMMENTED")]).as_deref(),
            Some("APPROVED"),
            "a later comment keeps the approval"
        );
        assert_eq!(
            of(vec![review("b", "APPROVED"), review("b", "DISMISSED")]),
            None
        );
    }

    #[test]
    fn a_template_s_comments_are_left_out() {
        assert_eq!(
            without_comments("<!-- fill -->Fixes it.\n<!-- x -->"),
            "Fixes it."
        );
        assert_eq!(without_comments("a <!-- open"), "a");
        assert_eq!(without_comments("plain"), "plain");
    }

    #[test]
    fn a_notification_s_id_is_only_digits() {
        assert!(digits("123").is_ok());
        for bad in ["", "1/2", "../x", "1?all=1"] {
            assert!(digits(bad).is_err(), "{bad} taken");
        }
    }
}
