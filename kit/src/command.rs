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
/// How long a followed program's last lines are waited for after it ended.
const LAST_LINES_WITHIN: Duration = Duration::from_millis(500);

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

/// What a program that is followed says, a line at a time: on its standard output, on its
/// standard error, and at last that it ended (with its exit code, when it has one).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Printed {
    Out(String),
    Err(String),
    Ended(Option<i32>),
}

/// A program running for as long as it is followed (`docker logs -f`, `docker stats`): its lines
/// come on `lines`; [`Following::stop`], or dropping it, ends it.
#[derive(Debug)]
pub struct Following {
    child: std::sync::Arc<std::sync::Mutex<std::process::Child>>,
    pub lines: std::sync::mpsc::Receiver<Printed>,
}

impl Following {
    /// Ends the program (its lines then end with [`Printed::Ended`]).
    pub fn stop(&self) {
        self.stopper().stop();
    }

    /// What ends the program, to keep where its lines are not read (another thread reads them).
    pub fn stopper(&self) -> Stopper {
        Stopper(std::sync::Arc::clone(&self.child))
    }
}

/// Ends a followed program; it may be copied and given to any thread.
#[derive(Debug, Clone)]
pub struct Stopper(std::sync::Arc<std::sync::Mutex<std::process::Child>>);

impl Stopper {
    pub fn stop(&self) {
        let mut child = self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let _ = child.kill();
    }
}

impl Drop for Following {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Waits until every reader is done, or `within` has passed: a program's last lines are given
/// before its end, and a program it started that holds its output open delays the end no longer.
fn wait_for_readers(readers: &[std::thread::JoinHandle<()>], within: Duration) {
    let until = Instant::now() + within;
    while readers.iter().any(|reader| !reader.is_finished()) && Instant::now() < until {
        std::thread::sleep(LOOK_EVERY);
    }
}
/// Sends each line of `pipe` as `make` gives it, until the pipe closes.
fn send_lines(
    pipe: impl std::io::Read,
    make: fn(String) -> Printed,
    to: &std::sync::mpsc::Sender<Printed>,
) {
    use std::io::BufRead as _;
    let mut reader = std::io::BufReader::new(pipe);
    let mut bytes = Vec::new();
    loop {
        bytes.clear();
        match reader.read_until(b'\n', &mut bytes) {
            Ok(0) | Err(_) => return,
            Ok(_) => {}
        }
        let line = String::from_utf8_lossy(&bytes);
        let line = line.trim_end_matches(['\n', '\r']).to_owned();
        if to.send(make(line)).is_err() {
            return;
        }
    }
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

    /// Starts the program with `args` and `env`, and follows it: each line it prints comes on the
    /// answer's `lines` as it is printed, and at last [`Printed::Ended`].
    pub fn follow(&self, args: &[&str], env: &[(&str, &str)]) -> Result<Following> {
        let mut command = Command::new(&self.program);
        command
            .args(&self.before)
            .args(args)
            .envs(env.iter().copied())
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        no_window(&mut command);
        let mut child = command
            .spawn()
            .with_context(|| format!("starting {}", self.program.display()))?;
        let (send, lines) = std::sync::mpsc::channel();
        let readers: Vec<std::thread::JoinHandle<()>> = [
            child.stdout.take().map(|pipe| {
                let send = send.clone();
                std::thread::spawn(move || send_lines(pipe, Printed::Out, &send))
            }),
            child.stderr.take().map(|pipe| {
                let send = send.clone();
                std::thread::spawn(move || send_lines(pipe, Printed::Err, &send))
            }),
        ]
        .into_iter()
        .flatten()
        .collect();
        let child = std::sync::Arc::new(std::sync::Mutex::new(child));
        let waited = std::sync::Arc::clone(&child);
        std::thread::spawn(move || {
            // Looked at with the lock let go between looks, so `stop` is never kept waiting.
            let code = loop {
                let looked = waited
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .try_wait();
                match looked {
                    Ok(Some(status)) => break status.code(),
                    Ok(None) => std::thread::sleep(LOOK_EVERY),
                    Err(_) => break None,
                }
            };
            // Its last lines are given first. A program it started may hold its output open
            // after it ended: the end is told all the same, a moment later.
            wait_for_readers(&readers, LAST_LINES_WITHIN);
            let _ = send.send(Printed::Ended(code));
        });
        Ok(Following { child, lines })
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

    fn shell(script: &str) -> (Program, Vec<String>) {
        if cfg!(windows) {
            (
                Program {
                    program: PathBuf::from("cmd"),
                    before: vec!["/c".into()],
                },
                vec![script.to_owned()],
            )
        } else {
            (
                Program {
                    program: PathBuf::from("sh"),
                    before: vec!["-c".into()],
                },
                vec![script.to_owned()],
            )
        }
    }

    fn all_until_ended(following: &Following) -> Vec<Printed> {
        let mut got = Vec::new();
        while let Ok(printed) = following.lines.recv_timeout(Duration::from_secs(20)) {
            let ended = matches!(printed, Printed::Ended(_));
            got.push(printed);
            if ended {
                break;
            }
        }
        got
    }

    #[test]
    fn a_followed_program_gives_its_lines_as_they_come_and_its_end() {
        let (program, args) = shell("echo one& (echo two)1>&2& exit 3");
        let (program, args) = if cfg!(windows) {
            (program, args)
        } else {
            shell("echo one; echo two 1>&2; exit 3")
        };
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        let following = program.follow(&args, &[]).expect("started");
        let got = all_until_ended(&following);
        assert!(got.contains(&Printed::Out("one".into())), "{got:?}");
        assert!(got.contains(&Printed::Err("two".into())), "{got:?}");
        assert_eq!(got.last(), Some(&Printed::Ended(Some(3))));
    }

    #[test]
    fn the_end_waits_for_the_readers_but_not_for_ever() {
        let slow = std::thread::spawn(|| std::thread::sleep(Duration::from_millis(150)));
        wait_for_readers(std::slice::from_ref(&slow), Duration::from_secs(5));
        assert!(slow.is_finished(), "waited for the reader");
        let stuck = std::thread::spawn(|| std::thread::sleep(Duration::from_secs(30)));
        let began = Instant::now();
        wait_for_readers(std::slice::from_ref(&stuck), Duration::from_millis(200));
        assert!(
            began.elapsed() < Duration::from_secs(5),
            "and no longer than told"
        );
    }
    #[test]
    fn a_program_s_last_lines_come_before_its_end() {
        // Many lines printed at once and the program ends: its readers are still reading when
        // it has ended; the end is told after them.
        let (program, args) = if cfg!(windows) {
            shell("for /L %i in (1,1,3000) do @echo line%i")
        } else {
            shell("i=1; while [ $i -le 3000 ]; do echo line$i; i=$((i+1)); done")
        };
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        let following = program.follow(&args, &[]).expect("started");
        let got = all_until_ended(&following);
        let lines = got.iter().filter(|p| matches!(p, Printed::Out(_))).count();
        assert_eq!(lines, 3000, "every line, before the end");
        assert!(matches!(got.last(), Some(Printed::Ended(_))));
    }
    #[test]
    fn a_followed_program_is_ended_when_stopped() {
        let (program, args) = if cfg!(windows) {
            shell("ping -n 30 127.0.0.1 >nul")
        } else {
            shell("sleep 30")
        };
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        let began = Instant::now();
        let following = program.follow(&args, &[]).expect("started");
        std::thread::sleep(Duration::from_millis(300));
        following.stop();
        let got = all_until_ended(&following);
        assert!(matches!(got.last(), Some(Printed::Ended(_))), "{got:?}");
        assert!(
            began.elapsed() < Duration::from_secs(10),
            "ended by stop, not by itself"
        );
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
