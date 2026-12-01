//! A program run as a child: found on PATH or named in the settings, run with a time limit, with
//! its output read on threads of their own (a child that writes before it reads never waits).

use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use anyhow::{Context as _, Result, bail};
use serde_json::Value;

/// How often a running child is looked at.
const LOOK_EVERY: Duration = Duration::from_millis(20);

/// A program to run, and the arguments before each call's own.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Program {
    pub program: PathBuf,
    pub before: Vec<String>,
}

/// What a run printed, and whether it succeeded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Output {
    pub out: String,
    pub err: String,
    pub succeeded: bool,
}

impl Program {
    /// The program the setting `key` names (a path, or a program and its arguments), else `name`
    /// found on PATH.
    pub fn from_setting(setting: Option<&Value>, key: &str, name: &str) -> Result<Self> {
        match setting {
            None | Some(Value::Null) => {
                let path = std::env::var_os("PATH").unwrap_or_default();
                let found =
                    std::env::split_paths(&path).find_map(|folder| in_folder(&folder, name));
                let Some(program) = found else {
                    bail!("{name} is not on PATH: install it or set {key} in the settings")
                };
                Ok(Self {
                    program,
                    before: Vec::new(),
                })
            }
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
                    bail!("{key} is an empty list")
                };
                Ok(Self {
                    program: PathBuf::from(program),
                    before: before.to_vec(),
                })
            }
            Some(Value::String(_)) => bail!("{key} is empty"),
            Some(other) => bail!("{key} is neither a path nor a list of words: {other}"),
        }
    }

    /// Runs the program with `args`, `input` on its standard input and `env` added to its
    /// environment, waiting at most `within` from before it starts to its output read.
    pub fn run(
        &self,
        args: &[&str],
        input: Option<&str>,
        env: &[(&str, &str)],
        within: Duration,
    ) -> Result<Output> {
        let until = Instant::now() + within;
        let mut command = Command::new(&self.program);
        command
            .args(&self.before)
            .args(args)
            .envs(env.iter().copied())
            .stdin(if input.is_some() {
                Stdio::piped()
            } else {
                Stdio::null()
            })
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        no_window(&mut command);
        let shown = self.program.display().to_string();
        let mut child = command
            .spawn()
            .with_context(|| format!("starting {shown}"))?;
        let out = drain(child.stdout.take());
        let err = drain(child.stderr.take());
        if let (Some(text), Some(mut stdin)) = (input.map(str::to_owned), child.stdin.take()) {
            // A failed write is the child's to say (it ended early, and says why).
            std::thread::spawn(move || {
                let _ = stdin.write_all(text.as_bytes());
            });
        }
        let what = args.iter().take(2).copied().collect::<Vec<_>>().join(" ");
        let status = loop {
            match child.try_wait() {
                Ok(Some(status)) => break status,
                Ok(None) if Instant::now() < until => std::thread::sleep(LOOK_EVERY),
                Ok(None) => {
                    end(&mut child);
                    bail!(
                        "{} {what} took more than {}s",
                        name_of(&self.program),
                        within.as_secs()
                    );
                }
                Err(error) => {
                    end(&mut child);
                    return Err(error).context(format!("waiting for {shown}"));
                }
            }
        };
        // A program it started may still hold its output open: what came by the limit is read.
        Ok(Output {
            out: joined(out, until),
            err: joined(err, until),
            succeeded: status.success(),
        })
    }
}

fn name_of(program: &Path) -> String {
    program.file_stem().map_or_else(
        || program.display().to_string(),
        |stem| stem.to_string_lossy().into_owned(),
    )
}

/// `name` (with `.exe` on Windows) in `folder`, if there.
fn in_folder(folder: &Path, name: &str) -> Option<PathBuf> {
    let file = folder.join(format!("{name}{}", std::env::consts::EXE_SUFFIX));
    file.is_file().then_some(file)
}

fn end(child: &mut std::process::Child) {
    let _ = child.kill();
    let _ = child.wait();
}

/// What a reader read, if it is done by `until`; what it has not is left to it.
fn joined(reader: std::thread::JoinHandle<String>, until: Instant) -> String {
    while !reader.is_finished() && Instant::now() < until {
        std::thread::sleep(LOOK_EVERY);
    }
    if reader.is_finished() {
        reader.join().unwrap_or_default()
    } else {
        String::new()
    }
}

#[cfg(windows)]
fn no_window(command: &mut Command) {
    use std::os::windows::process::CommandExt as _;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    command.creation_flags(CREATE_NO_WINDOW);
}

#[cfg(not(windows))]
fn no_window(_: &mut Command) {}

/// Reads a child's output to its end, on a thread of its own (so a full pipe never stops it).
fn drain(pipe: Option<impl std::io::Read + Send + 'static>) -> std::thread::JoinHandle<String> {
    std::thread::spawn(move || {
        let mut bytes = Vec::new();
        if let Some(mut pipe) = pipe {
            let _ = pipe.read_to_end(&mut bytes);
        }
        String::from_utf8_lossy(&bytes).into_owned()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn the_setting_names_the_program_or_says_why_not() {
        let named = Program::from_setting(Some(&json!("/bin/gh")), "gh", "gh").expect("a path");
        assert_eq!(named.program, PathBuf::from("/bin/gh"));
        let words =
            Program::from_setting(Some(&json!(["fake", "--dir", "d"])), "gh", "gh").expect("words");
        assert_eq!(words.before, ["--dir", "d"]);
        for bad in [json!(""), json!([]), json!(5)] {
            assert!(
                Program::from_setting(Some(&bad), "gh", "gh").is_err(),
                "{bad} taken"
            );
        }
        let none = Program::from_setting(None, "gh", "surely-no-such-program-here")
            .expect_err("not on PATH");
        assert!(format!("{none}").contains("set gh in the settings"));
    }

    #[test]
    fn a_program_that_is_not_there_says_so() {
        let program = Program {
            program: PathBuf::from("surely-no-such-program-here"),
            before: Vec::new(),
        };
        let error = program
            .run(&[], None, &[], Duration::from_secs(5))
            .expect_err("not started");
        assert!(format!("{error:#}").contains("starting"));
    }
}
