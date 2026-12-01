//! The machine's processes, as sysinfo reads them: a sample is what each process uses since the
//! sample before (a process's CPU needs two looks), so samples are taken by one `Sampler` kept for
//! the whole run.

use std::collections::{HashMap, HashSet};

use sysinfo::{
    Pid, ProcessRefreshKind, ProcessStatus, ProcessesToUpdate, System, UpdateKind, Users,
};

/// A process, as the plugin shows it.
#[derive(Debug, Clone, PartialEq)]
pub struct Proc {
    pub pid: u32,
    /// When it started, in seconds since 1970: with the pid, it names this process and no later
    /// one given the same pid.
    pub start: u64,
    pub name: String,
    /// Of one core (150 is one and a half).
    pub cpu_percent: f32,
    pub memory: u64,
    pub user: String,
    pub exe: String,
    pub command: String,
    pub parent: Option<(u32, String)>,
    pub read: u64,
    pub written: u64,
    pub status: String,
    /// It no longer runs (a zombie, stopped, dead).
    pub idle: bool,
}

impl Proc {
    /// The plugin's id of it: its pid and when it started.
    pub fn id(&self) -> String {
        format!("{}:{}", self.pid, self.start)
    }
}

/// The whole machine at a sample.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Sample {
    pub procs: Vec<Proc>,
    pub cores: usize,
    /// Of the whole machine, 0 to 100.
    pub cpu_percent: f32,
    pub memory_used: u64,
    pub memory_total: u64,
    /// The user this plugin runs as.
    pub me: Option<String>,
    /// This plugin and every process above it (UnifyTerm, its shell, …).
    pub ours: HashSet<u32>,
}

/// Takes samples.
pub struct Sampler {
    system: System,
    users: Users,
}

impl Sampler {
    /// A sampler, or why the system cannot be read.
    pub fn new() -> Result<Self, String> {
        Ok(Self {
            system: System::new().map_err(|error| format!("reading the system: {error}"))?,
            users: Users::new_with_refreshed_list()
                .map_err(|error| format!("reading the users: {error}"))?,
        })
    }

    /// A sample now (the CPU of each process since the sample before; the first has none).
    pub fn sample(&mut self) -> Sample {
        let kind = ProcessRefreshKind::nothing()
            .with_cpu()
            .with_memory()
            .with_disk_usage()
            .with_user(UpdateKind::OnlyIfNotSet)
            .with_exe(UpdateKind::OnlyIfNotSet)
            .with_cmd(UpdateKind::OnlyIfNotSet);
        self.system
            .refresh_processes_specifics(ProcessesToUpdate::All, true, kind);
        self.system.refresh_cpu_usage();
        self.system.refresh_memory();
        let processes = self.system.processes();
        let names: HashMap<Pid, String> = processes
            .iter()
            .map(|(pid, process)| (*pid, process.name().to_string_lossy().into_owned()))
            .collect();
        let mut ours = HashSet::new();
        let mut me = None;
        if let Ok(pid) = sysinfo::get_current_pid() {
            let mut at = Some(pid);
            // Up the line of parents, once each (a loop of parents ends it too).
            while let Some(pid) = at {
                if !ours.insert(pid.as_u32()) {
                    break;
                }
                at = processes.get(&pid).and_then(sysinfo::Process::parent);
            }
            me = processes
                .get(&pid)
                .and_then(|process| process.user_id())
                .and_then(|uid| self.users.get_user_by_id(uid))
                .map(|user| user.name().to_owned());
        }
        let procs = processes
            .iter()
            .map(|(pid, process)| {
                let disk = process.disk_usage();
                let status = process.status();
                Proc {
                    pid: pid.as_u32(),
                    start: process.start_time(),
                    name: names.get(pid).cloned().unwrap_or_default(),
                    cpu_percent: process.cpu_usage(),
                    memory: process.memory(),
                    user: process
                        .user_id()
                        .and_then(|uid| self.users.get_user_by_id(uid))
                        .map(|user| user.name().to_owned())
                        .unwrap_or_default(),
                    exe: process
                        .exe()
                        .map(|exe| exe.to_string_lossy().into_owned())
                        .unwrap_or_default(),
                    command: process
                        .cmd()
                        .iter()
                        .map(|arg| arg.to_string_lossy().into_owned())
                        .collect::<Vec<_>>()
                        .join(" "),
                    parent: process.parent().map(|parent| {
                        (
                            parent.as_u32(),
                            names.get(&parent).cloned().unwrap_or_default(),
                        )
                    }),
                    read: disk.total_read_bytes,
                    written: disk.total_written_bytes,
                    status: status.to_string(),
                    idle: matches!(
                        status,
                        ProcessStatus::Zombie | ProcessStatus::Stop | ProcessStatus::Dead
                    ),
                }
            })
            .collect();
        Sample {
            procs: sorted(procs),
            cores: self.system.cpus().len().max(1),
            cpu_percent: self.system.global_cpu_usage(),
            memory_used: self.system.used_memory(),
            memory_total: self.system.total_memory(),
            me,
            ours,
        }
    }

    /// Ends the process named by `id` (its pid and start): asked to end (SIGTERM where there is
    /// such a thing), or `force`d (SIGKILL; Windows has only this).
    pub fn end(&mut self, id: &str, force: bool) -> Result<(), End> {
        let (pid, start) = id
            .split_once(':')
            .and_then(|(pid, start)| Some((pid.parse::<u32>().ok()?, start.parse::<u64>().ok()?)))
            .ok_or(End::Gone)?;
        let pid = Pid::from_u32(pid);
        self.system.refresh_processes_specifics(
            ProcessesToUpdate::Some(&[pid]),
            true,
            ProcessRefreshKind::nothing(),
        );
        let process = self.system.process(pid).ok_or(End::Gone)?;
        // The same pid given to a process started later is not the one shown.
        if process.start_time() != start {
            return Err(End::Gone);
        }
        let ended = if force {
            process.kill()
        } else {
            process
                .kill_with(sysinfo::Signal::Term)
                .unwrap_or_else(|| process.kill())
        };
        if ended { Ok(()) } else { Err(End::Refused) }
    }
}

/// Why a process was not ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum End {
    Gone,
    Refused,
}

/// Most CPU first, then most memory, then by pid.
fn sorted(mut procs: Vec<Proc>) -> Vec<Proc> {
    procs.sort_by(|a, b| {
        b.cpu_percent
            .total_cmp(&a.cpu_percent)
            .then_with(|| b.memory.cmp(&a.memory))
            .then_with(|| a.pid.cmp(&b.pid))
    });
    procs
}

/// A process of nothing, for tests to fill in.
#[cfg(test)]
pub fn tests_proc() -> Proc {
    Proc {
        pid: 0,
        start: 0,
        name: String::new(),
        cpu_percent: 0.0,
        memory: 0,
        user: String::new(),
        exe: String::new(),
        command: String::new(),
        parent: None,
        read: 0,
        written: 0,
        status: String::new(),
        idle: false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn proc(pid: u32, cpu: f32, memory: u64) -> Proc {
        Proc {
            pid,
            cpu_percent: cpu,
            memory,
            ..tests_proc()
        }
    }

    #[test]
    fn the_busiest_come_first() {
        let order: Vec<u32> = sorted(vec![
            proc(3, 1.0, 10),
            proc(1, 50.0, 5),
            proc(2, 1.0, 99),
            proc(4, 1.0, 10),
        ])
        .iter()
        .map(|p| p.pid)
        .collect();
        assert_eq!(order, [1, 2, 3, 4]);
    }

    #[test]
    fn a_sample_holds_this_plugin_and_those_above_it() {
        let mut sampler = Sampler::new().expect("a sampler");
        let sample = sampler.sample();
        let me = std::process::id();
        assert!(sample.ours.contains(&me));
        assert!(sample.procs.iter().any(|p| p.pid == me));
        assert!(sample.cores >= 1 && sample.memory_total > 0);
        assert_eq!(sampler.end("nonsense", false), Err(End::Gone));
        let mine = sample
            .procs
            .iter()
            .find(|p| p.pid == me)
            .expect("this test");
        assert_eq!(
            sampler.end(&format!("{me}:{}", mine.start + 1), false),
            Err(End::Gone),
            "another start: not this one"
        );
    }
}
