//! The person's own `aws` (AWS CLI v2), run with a time limit and read as JSON. Signing in is the
//! CLI's: the plugin gives a profile and a region, and never sees a key or a token.

use std::time::Duration;

use anyhow::{Result, bail};
use serde_json::Value;
use ut_plugin_kit::command::{Following, Program};

/// The most one call may take, from its start to its output read.
pub const CALL_WITHIN: Duration = Duration::from_secs(30);
/// The CLI's own limits on one HTTP connection and one answer (seconds).
const CONNECT_SECONDS: &str = "5";
const READ_SECONDS: &str = "15";
/// Characters of the CLI's words kept in an error.
const SAID_MOST: usize = 400;

/// Why a call gave nothing to show.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Trouble {
    /// The profile signs in with IAM Identity Center and its token expired (`aws sso login`).
    SignedOut,
    /// The CLI found no credentials for the profile.
    NoCredentials,
    /// No region for the profile, and none in the settings.
    NoRegion,
    /// AWS answered with an error: its code and words (`AccessDenied: …`).
    Refused(String),
    /// The CLI failed otherwise (its words), took too long, or could not be started.
    Failed(String),
}

impl std::fmt::Display for Trouble {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::SignedOut => write!(formatter, "signed out (SSO)"),
            Self::NoCredentials => write!(formatter, "no credentials"),
            Self::NoRegion => write!(formatter, "no region"),
            Self::Refused(said) | Self::Failed(said) => write!(formatter, "{said}"),
        }
    }
}

impl std::error::Error for Trouble {}

/// Where a call goes: a profile, and a region (none: the profile's own).
#[derive(Debug, Clone, Copy)]
pub struct Place<'a> {
    pub profile: &'a str,
    pub region: Option<&'a str>,
}

/// The `aws` program, and the proxy its HTTPS goes through.
#[derive(Debug, Clone)]
pub struct Aws {
    pub program: Program,
    pub proxy: Option<String>,
}

impl Aws {
    fn env(&self) -> Vec<(&str, &str)> {
        // No pager (the CLI would wait for one) and no prompts.
        let mut env = vec![("AWS_PAGER", ""), ("AWS_CLI_AUTO_PROMPT", "off")];
        if let Some(proxy) = self
            .proxy
            .as_deref()
            .filter(|proxy| proxy.starts_with("http://") || proxy.starts_with("https://"))
        {
            env.push(("HTTPS_PROXY", proxy));
        }
        env
    }

    fn words<'a>(place: Option<Place<'a>>, args: &[&'a str]) -> Vec<&'a str> {
        let mut words = Vec::new();
        if let Some(place) = place {
            words.extend(["--profile", place.profile]);
            if let Some(region) = place.region {
                words.extend(["--region", region]);
            }
        }
        words.extend([
            "--output",
            "json",
            "--cli-connect-timeout",
            CONNECT_SECONDS,
            "--cli-read-timeout",
            READ_SECONDS,
        ]);
        words.extend_from_slice(args);
        words
    }

    /// Runs `aws <args>` at `place`, its answer read as JSON (an empty answer is `null`).
    pub fn json(&self, place: Place<'_>, args: &[&str], within: Duration) -> Result<Value> {
        let out = self.text(Some(place), args, within)?;
        if out.trim().is_empty() {
            return Ok(Value::Null);
        }
        serde_json::from_str(&out).map_err(|_| {
            Trouble::Failed(format!(
                "aws {}: the answer is not JSON",
                args.iter().take(2).copied().collect::<Vec<_>>().join(" ")
            ))
            .into()
        })
    }

    /// Runs `aws <args>` (at `place`, when given) and gives what it printed.
    pub fn text(
        &self,
        place: Option<Place<'_>>,
        args: &[&str],
        within: Duration,
    ) -> Result<String> {
        let words = Self::words(place, args);
        let output = self
            .program
            .run(&words, None, &self.env(), within)
            .map_err(|error| Trouble::Failed(hide_keys(&format!("{error:#}"))))?;
        if !output.succeeded {
            bail!(trouble_of(&output.err));
        }
        Ok(output.out)
    }

    /// Starts `aws <args>` at `place` and follows what it prints (`aws logs tail --follow`).
    pub fn follow(&self, place: Place<'_>, args: &[&str]) -> Result<Following> {
        let mut words = vec!["--profile", place.profile];
        if let Some(region) = place.region {
            words.extend(["--region", region]);
        }
        words.extend_from_slice(args);
        self.program.follow(&words, &self.env())
    }

    /// The command line of `aws <args>` at `place`, for a tab of its own.
    pub fn command(&self, place: Place<'_>, args: &[&str]) -> Vec<String> {
        let mut command = vec![self.program.program.to_string_lossy().into_owned()];
        command.extend(self.program.before.iter().cloned());
        command.extend(["--profile", place.profile].map(str::to_owned));
        if let Some(region) = place.region {
            command.extend(["--region", region].map(str::to_owned));
        }
        command.extend(args.iter().map(|&arg| arg.to_owned()));
        command
    }
}

/// What the CLI's error output means.
pub fn trouble_of(err: &str) -> Trouble {
    let lower = err.to_lowercase();
    let sso_ended = lower.contains("token has expired")
        || lower.contains("error loading sso token")
        || lower.contains("sso session associated with this profile has expired")
        || (lower.contains("sso") && lower.contains("expired"))
        || lower.contains("aws sso login");
    if sso_ended {
        return Trouble::SignedOut;
    }
    if lower.contains("unable to locate credentials") {
        return Trouble::NoCredentials;
    }
    if lower.contains("you must specify a region") {
        return Trouble::NoRegion;
    }
    let said = said_line(err);
    // `An error occurred (AccessDenied) when calling the X operation: words`.
    if let Some(after) = said
        .split_once("An error occurred (")
        .map(|(_, after)| after)
        && let Some((code, rest)) = after.split_once(')')
    {
        let words = rest.split_once(": ").map_or("", |(_, words)| words).trim();
        let refused = if words.is_empty() {
            code.to_owned()
        } else {
            format!("{code}: {words}")
        };
        return Trouble::Refused(shortened(&hide_keys(&refused)));
    }
    Trouble::Failed(shortened(&hide_keys(&said)))
}

/// The CLI's message: its `aws: [ERROR]: ` line, else its last line with words.
fn said_line(err: &str) -> String {
    let lines: Vec<&str> = err
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect();
    let line = lines
        .iter()
        .rev()
        .find(|line| line.contains("An error occurred ("))
        .or_else(|| lines.iter().rev().find(|line| line.starts_with("aws: ")))
        .or_else(|| lines.last())
        .copied()
        .unwrap_or("the aws CLI failed");
    let line = line.strip_prefix("aws: ").unwrap_or(line);
    let line = line.strip_prefix("[ERROR]: ").unwrap_or(line);
    ut_plugin_kit::text::one_line(line)
}

fn shortened(text: &str) -> String {
    ut_plugin_kit::text::shortened(text, SAID_MOST)
}

/// `text` with each AWS access key id (`AKIA…`, `ASIA…`: 20 capitals and digits) cut to its
/// first four characters: an error may quote one, and errors are shown and given to agents.
pub fn hide_keys(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let mut at = 0;
    while at < chars.len() {
        let starts_word = at == 0 || !chars[at - 1].is_ascii_alphanumeric();
        let prefix: String = chars[at..chars.len().min(at + 4)].iter().collect();
        let key_end = at + 20;
        let is_key = starts_word
            && (prefix == "AKIA" || prefix == "ASIA")
            && key_end <= chars.len()
            && chars[at + 4..key_end]
                .iter()
                .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit())
            && chars
                .get(key_end)
                .is_none_or(|c| !c.is_ascii_alphanumeric());
        if is_key {
            out.push_str(&prefix);
            out.push('…');
            at = key_end;
        } else {
            out.push(chars[at]);
            at += 1;
        }
    }
    out
}

/// A time as the CLI prints it (`2026-12-10T18:55:19+00:00`, Lambda's
/// `2026-12-10T18:55:19.367+0000`), in milliseconds since 1970.
pub fn millis_of(text: &str) -> Option<i64> {
    chrono::DateTime::parse_from_rfc3339(text)
        .or_else(|_| chrono::DateTime::parse_from_str(text, "%Y-%m-%dT%H:%M:%S%.f%z"))
        .ok()
        .map(|time| time.timestamp_millis())
}

/// A time as the CLI takes it (`--start-time`): UTC, to the second.
pub fn iso_of(millis: i64) -> String {
    chrono::DateTime::from_timestamp_millis(millis)
        .map(|time| time.format("%Y-%m-%dT%H:%M:%SZ").to_string())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_cli_s_errors_say_what_they_mean() {
        assert_eq!(
            trouble_of(
                "\nError when retrieving token from sso: Token has expired and refresh failed\n"
            ),
            Trouble::SignedOut
        );
        assert_eq!(
            trouble_of(
                "The SSO session associated with this profile has expired or is otherwise invalid. To refresh this SSO session run aws sso login with the corresponding profile."
            ),
            Trouble::SignedOut
        );
        assert_eq!(
            trouble_of(
                "\nUnable to locate credentials. You can configure credentials by running \"aws configure\".\n"
            ),
            Trouble::NoCredentials
        );
        assert_eq!(
            trouble_of(
                "\nYou must specify a region. You can also configure your region by running \"aws configure\".\n"
            ),
            Trouble::NoRegion
        );
        assert_eq!(
            trouble_of(
                "\naws: [ERROR]: An error occurred (UnauthorizedOperation) when calling the DescribeInstances operation: You are not authorized to perform this operation. User: arn:aws:iam::123456789012:user/made-up\n"
            ),
            Trouble::Refused("UnauthorizedOperation: You are not authorized to perform this operation. User: arn:aws:iam::123456789012:user/made-up".into())
        );
        assert_eq!(
            trouble_of(
                "\naws: [ERROR]: Could not connect to the endpoint URL: \"https://ec2.eu-west-1.amazonaws.com/\"\n"
            ),
            Trouble::Failed(
                "Could not connect to the endpoint URL: \"https://ec2.eu-west-1.amazonaws.com/\""
                    .into()
            )
        );
        assert_eq!(trouble_of(""), Trouble::Failed("the aws CLI failed".into()));
    }

    #[test]
    fn key_ids_are_cut_and_other_words_kept() {
        assert_eq!(
            hide_keys("The key AKIAIOSFODNN7EXAMPLE is invalid; ASIAABCDEFGHIJKLMNOP too."),
            "The key AKIA… is invalid; ASIA… too."
        );
        // Not a key: too short, too long, part of a word, small letters.
        for kept in [
            "AKIA123",
            "AKIAIOSFODNN7EXAMPLEX",
            "XAKIAIOSFODNN7EXAMPLE",
            "AKIAiosfodnn7example",
            "日本 AKIA",
        ] {
            assert_eq!(hide_keys(kept), kept);
        }
    }

    #[test]
    fn the_cli_s_times_are_read_in_both_forms() {
        let utc = millis_of("2026-12-10T18:55:19+00:00").expect("rfc3339");
        assert_eq!(millis_of("2026-12-11T02:55:19+08:00"), Some(utc));
        assert_eq!(millis_of("2026-12-10T18:55:19.000+0000"), Some(utc));
        assert_eq!(millis_of("2026-12-10T18:55:19.000000000Z"), Some(utc));
        assert_eq!(millis_of("yesterday"), None);
        assert_eq!(iso_of(utc), "2026-12-10T18:55:19Z");
    }
}
