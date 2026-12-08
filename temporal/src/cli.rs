//! The `temporal` command: every call names the connection's profile, namespace and address (each
//! only when set, so the CLI's own file and environment give the rest), asks for JSON, and is
//! bounded twice: the CLI's `--command-timeout`, and the plugin's own wait a second later. Values
//! go as `--flag=value`, one argument each, so a Workflow ID starting with `-` is never an option.

use std::time::Duration;

use anyhow::{Result, bail};
use serde_json::Value;
use ut_plugin_kit::command::Program;
use ut_plugin_kit::text::{one_line, shortened};

/// How much of what the CLI said a refusal quotes.
const SAID_MOST: usize = 300;
/// What the plugin's wait keeps over the CLI's own time limit.
const MARGIN: Duration = Duration::from_secs(1);

/// Where a call goes: empty fields are the CLI's (its profile, its environment).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Target {
    pub profile: String,
    pub namespace: String,
    pub address: String,
}

#[derive(Debug, Clone)]
pub struct Cli {
    program: Program,
}

impl Cli {
    pub fn new(program: Program) -> Self {
        Self { program }
    }

    /// The arguments of a call: the command's own, then where it goes and how it answers.
    pub fn arguments(target: &Target, args: &[String], within: Duration) -> Vec<String> {
        let mut all = args.to_vec();
        for (flag, value) in [
            ("--profile", &target.profile),
            ("--namespace", &target.namespace),
            ("--address", &target.address),
        ] {
            if !value.is_empty() {
                all.push(format!("{flag}={value}"));
            }
        }
        let seconds = within.saturating_sub(MARGIN).as_secs().max(1);
        all.extend([
            "--output=json".to_owned(),
            "--color=never".to_owned(),
            format!("--command-timeout={seconds}s"),
        ]);
        all
    }

    /// Runs a call; its standard output when it succeeded, else why not (the CLI's own words).
    pub fn text(&self, target: &Target, args: &[String], within: Duration) -> Result<String> {
        let all = Self::arguments(target, args, within);
        let words: Vec<&str> = all.iter().map(String::as_str).collect();
        let printed = self.program.run(&words, None, &[], within)?;
        if !printed.succeeded {
            bail!("{}", said(&printed.err, &printed.out));
        }
        Ok(printed.out)
    }

    /// Runs a call that answers JSON; nothing printed is `null`.
    pub fn json(&self, target: &Target, args: &[String], within: Duration) -> Result<Value> {
        let out = self.text(target, args, within)?;
        if out.trim().is_empty() {
            return Ok(Value::Null);
        }
        serde_json::from_str(&out).map_err(|error| {
            anyhow::anyhow!(
                "temporal answered what is not JSON ({error}): {}",
                shortened(&one_line(out.trim()), SAID_MOST)
            )
        })
    }
}

/// Why a call failed, as the CLI said it: its `Error:` line (without the word), else the first
/// line it wrote.
pub fn said(err: &str, out: &str) -> String {
    let lines = || err.lines().chain(out.lines()).map(str::trim);
    let line = lines()
        .find_map(|line| line.strip_prefix("Error:").map(str::trim))
        .or_else(|| lines().find(|line| !line.is_empty()))
        .unwrap_or("temporal failed and said nothing");
    shortened(&one_line(line), SAID_MOST)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_call_names_only_what_is_set_and_bounds_itself() {
        let target = Target {
            profile: "prod".into(),
            namespace: String::new(),
            address: "127.0.0.1:7233".into(),
        };
        let args = vec![
            "workflow".to_owned(),
            "describe".to_owned(),
            "--workflow-id=-x".to_owned(),
        ];
        assert_eq!(
            Cli::arguments(&target, &args, Duration::from_secs(8)),
            [
                "workflow",
                "describe",
                "--workflow-id=-x",
                "--profile=prod",
                "--address=127.0.0.1:7233",
                "--output=json",
                "--color=never",
                "--command-timeout=7s"
            ]
        );
        assert!(
            Cli::arguments(&Target::default(), &[], Duration::from_millis(500))
                .contains(&"--command-timeout=1s".to_owned()),
            "never less than a second"
        );
    }

    #[test]
    fn why_a_call_failed_is_the_cli_s_error_line() {
        assert_eq!(
            said(
                "Error: failed connecting to Temporal server at localhost:7233: context deadline exceeded\n  Namespace: default\n",
                ""
            ),
            "failed connecting to Temporal server at localhost:7233: context deadline exceeded"
        );
        assert_eq!(said("\n  first words\nmore", ""), "first words");
        assert_eq!(said("", ""), "temporal failed and said nothing");
    }
}
