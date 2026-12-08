//! The tunnels a host's config declares, started by the person: one `ssh -N` per host, owned by
//! the window's run and ended with it. Keys and the agent only (`BatchMode`); a forward that
//! cannot bind ends it at once (`ExitOnForwardFailure`).

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use anyhow::{Result, bail};
use serde::{Deserialize, Serialize};
use ut_plugin_kit::command::{Printed, Program, Stopper};

/// A tunnel alive this long is running (ssh says nothing when its forwards are up).
pub const STARTING_FOR: Duration = Duration::from_secs(3);
/// What ssh said last is cut to this.
const SAID_MOST: usize = 300;

/// A tunnel's state.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum State {
    Starting,
    Running,
    /// Stopped by the person.
    Stopped,
    /// Ended by itself: what ssh said last.
    Ended {
        said: String,
    },
}

/// One host's tunnel as shown and kept.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Tunnel {
    #[serde(flatten)]
    pub state: State,
    /// Milliseconds.
    pub since: i64,
}

/// What the window's run keeps for the runs for agents.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Kept {
    /// Milliseconds: a run for agents takes the file as current only when it is recent.
    pub written: i64,
    pub tunnels: BTreeMap<String, Tunnel>,
}

/// The tunnels of a window's run.
#[derive(Default)]
pub struct Tunnels {
    states: Mutex<BTreeMap<String, Tunnel>>,
    /// The running children by alias, with the number of the start they are of.
    children: Mutex<BTreeMap<String, (u64, Stopper)>>,
    starts: Mutex<u64>,
}

fn now() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

impl Tunnels {
    pub fn states(&self) -> MutexGuard<'_, BTreeMap<String, Tunnel>> {
        self.states.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn children(&self) -> MutexGuard<'_, BTreeMap<String, (u64, Stopper)>> {
        self.children.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn running(&self, alias: &str) -> bool {
        self.children().contains_key(alias)
    }

    /// Starts `alias`'s tunnel: `ssh [before] -N -o BatchMode=yes -o ExitOnForwardFailure=yes
    /// -- ALIAS`. `told` is called when its state changes.
    pub fn start(
        self: &Arc<Self>,
        ssh: &Program,
        before: &[String],
        alias: &str,
        told: impl Fn() + Send + 'static,
    ) -> Result<()> {
        let mut children = self.children();
        if children.contains_key(alias) {
            bail!("running");
        }
        let mut args: Vec<&str> = vec![
            "-N",
            "-o",
            "BatchMode=yes",
            "-o",
            "ExitOnForwardFailure=yes",
        ];
        args.extend(before.iter().map(String::as_str));
        // The alias is written in a file by someone: never where it could be read as an option.
        args.extend(["--", alias]);
        let following = ssh.follow(&args, &[])?;
        let number = {
            let mut starts = self.starts.lock().unwrap_or_else(PoisonError::into_inner);
            *starts += 1;
            *starts
        };
        children.insert(alias.to_owned(), (number, following.stopper()));
        self.states().insert(
            alias.to_owned(),
            Tunnel {
                state: State::Starting,
                since: now(),
            },
        );
        drop(children);
        let tunnels = Arc::clone(self);
        let alias = alias.to_owned();
        std::thread::spawn(move || {
            let mut said = String::new();
            let mut running = false;
            loop {
                let line = if running {
                    following.lines.recv().ok()
                } else {
                    match following.lines.recv_timeout(STARTING_FOR) {
                        Ok(line) => Some(line),
                        Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                            running = true;
                            tunnels.set(&alias, number, State::Running);
                            told();
                            continue;
                        }
                        Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => None,
                    }
                };
                match line {
                    Some(Printed::Out(text) | Printed::Err(text)) => {
                        if !text.trim().is_empty() {
                            said = text;
                        }
                    }
                    ended @ (Some(Printed::Ended(_)) | None) => {
                        let code = match ended {
                            Some(Printed::Ended(code)) => code,
                            _ => None,
                        };
                        let stopped = tunnels.ended(&alias, number);
                        let state = if stopped {
                            State::Stopped
                        } else {
                            let said = if said.trim().is_empty() {
                                code.map_or_else(String::new, |code| format!("exit {code}"))
                            } else {
                                said
                            };
                            State::Ended {
                                said: ut_plugin_kit::text::shortened(
                                    &ut_plugin_kit::text::one_line(said.trim()),
                                    SAID_MOST,
                                ),
                            }
                        };
                        tunnels.set_ended(&alias, number, state);
                        told();
                        return;
                    }
                }
            }
        });
        Ok(())
    }

    /// Sets a state of start `number`, unless another start took the alias since.
    fn set(&self, alias: &str, number: u64, state: State) {
        let children = self.children();
        if children.get(alias).is_some_and(|(of, _)| *of == number) {
            self.states().insert(
                alias.to_owned(),
                Tunnel {
                    state,
                    since: now(),
                },
            );
        }
    }

    /// Start `number` ended: whether the person stopped it (it was taken out of the children).
    fn ended(&self, alias: &str, number: u64) -> bool {
        let mut children = self.children();
        match children.get(alias) {
            Some((of, _)) if *of == number => {
                children.remove(alias);
                false
            }
            _ => true,
        }
    }

    /// The end of start `number`, unless the alias was started again since.
    fn set_ended(&self, alias: &str, number: u64, state: State) {
        let children = self.children();
        if children.get(alias).is_some_and(|(of, _)| *of != number) {
            return;
        }
        let mut states = self.states();
        let stopped_already = matches!(
            states.get(alias),
            Some(Tunnel {
                state: State::Stopped,
                ..
            })
        );
        if !(stopped_already && state == State::Stopped) {
            states.insert(
                alias.to_owned(),
                Tunnel {
                    state,
                    since: now(),
                },
            );
        }
    }

    /// Stops `alias`'s tunnel.
    pub fn stop(&self, alias: &str) -> Result<()> {
        let Some((_, stopper)) = self.children().remove(alias) else {
            bail!("not running");
        };
        self.states().insert(
            alias.to_owned(),
            Tunnel {
                state: State::Stopped,
                since: now(),
            },
        );
        stopper.stop();
        Ok(())
    }

    /// Ends every tunnel (the run ends).
    pub fn stop_all(&self) {
        let children = std::mem::take(&mut *self.children());
        for (alias, (_, stopper)) in children {
            stopper.stop();
            self.states().insert(
                alias,
                Tunnel {
                    state: State::Stopped,
                    since: now(),
                },
            );
        }
    }

    /// What a run for agents reads.
    pub fn kept(&self) -> Kept {
        Kept {
            written: now(),
            tunnels: self.states().clone(),
        }
    }
}
