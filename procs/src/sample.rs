//! The machine's processes, as sysinfo reads them: a sample is what each process uses since the
//! sample before (a process's CPU needs two looks), so samples are taken by one `Sampler` kept for
//! the whole run. The network and the disks are read the same way: what moved since the reading
//! before, over the time between them.

use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use sysinfo::{
    DiskRefreshKind, Disks, Networks, Pid, ProcessRefreshKind, ProcessStatus, ProcessesToUpdate,
    System, UpdateKind, Users,
};

use crate::kinfo;
use crate::net::{self, Net};

/// The second look of a run's first sample comes this long after the first (sysinfo needs 200 ms
/// at least between two readings of the CPU).
pub const SECOND_LOOK: Duration = Duration::from_millis(300);

/// Readings of the network and the disks closer than this give no rate: a few bytes over a few
/// milliseconds would read as a burst. The rate before is kept instead.
const IO_LEAST: Duration = Duration::from_millis(250);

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
    /// Its parent's id ([`Proc::id`]), when the parent runs and is its parent ([`is_parent`]): the
    /// row it is under in UnifyTerm 0.25's tree.
    pub parent_id: Option<String>,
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
    /// The network and the disks, a second; none before two readings far enough apart.
    pub io: Option<Io>,
    /// The sockets and the processes holding them.
    pub net: Net,
}

/// What the machine moved a second, in bytes.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Io {
    pub net_down: f64,
    pub net_up: f64,
    pub disk_read: f64,
    pub disk_write: f64,
}

/// What a network interface moved since the reading before.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NetMoved {
    /// Its every address is a loopback one (`lo`): the machine speaking to itself, not counted.
    pub loopback: bool,
    pub down: u64,
    pub up: u64,
}

/// What a disk moved since the reading before.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiskMoved {
    /// The device whose counts these are ([`disk_key`]).
    pub device: String,
    /// Not listed at the reading before (a drive plugged in, a volume mounted): sysinfo gives it
    /// all its device moved since it was attached (or, on macOS, the whole drive's since boot) as
    /// moved now. Not counted this once.
    pub new: bool,
    pub read: u64,
    pub written: u64,
}

/// The device a disk's counts are of. macOS gives each APFS volume its whole drive's counts, all
/// the volumes of a drive under its name ("Macintosh HD" for `/` and `/System/Volumes/Data`);
/// Linux names a partition by its device (`/dev/sda2`), the same when it is mounted twice. Windows
/// names a volume by its label, which may be empty or shared, and counts each volume apart: there
/// the mount point (`C:\`). A disk with no name: its mount point.
#[must_use]
pub fn disk_key(name: &str, mount: &str) -> String {
    if cfg!(windows) || name.is_empty() {
        mount.to_owned()
    } else {
        name.to_owned()
    }
}

/// The rates of what moved over `seconds`: each interface but loopback, and each device once, of
/// the disks listed before. (Not by the totals: a drive's volumes are read one after another, and
/// what it moved between two of them would make their totals differ.)
#[must_use]
pub fn rates(nets: &[NetMoved], disks: &[DiskMoved], seconds: f64) -> Option<Io> {
    if !(seconds.is_finite() && seconds > 0.0) {
        return None;
    }
    #[allow(clippy::cast_precision_loss)]
    let per_second = |bytes: u64| bytes as f64 / seconds;
    let counted = nets.iter().filter(|net| !net.loopback);
    let mut seen = HashSet::new();
    let once: Vec<&DiskMoved> = disks
        .iter()
        .filter(|disk| !disk.new && seen.insert(disk.device.as_str()))
        .collect();
    Some(Io {
        net_down: per_second(counted.clone().map(|net| net.down).sum()),
        net_up: per_second(counted.map(|net| net.up).sum()),
        disk_read: per_second(once.iter().map(|disk| disk.read).sum()),
        disk_write: per_second(once.iter().map(|disk| disk.written).sum()),
    })
}

/// What is read of the disks: only what they moved.
fn disk_kind() -> DiskRefreshKind {
    DiskRefreshKind::nothing().with_io_usage()
}

/// Reads the network and the disks; what moved since the reading before.
struct IoReader {
    networks: Networks,
    disks: Disks,
    /// When they were read last.
    at: Instant,
    /// The rate given last, kept for readings too close.
    last: Option<Io>,
    /// The disks listed at the reading before, by mount point.
    listed: HashSet<String>,
}

/// The mount points of `disks`.
fn mounts(disks: &Disks) -> HashSet<String> {
    disks
        .iter()
        .map(|disk| disk.mount_point().to_string_lossy().into_owned())
        .collect()
}

impl IoReader {
    fn new() -> Option<Self> {
        let disks = Disks::new_with_refreshed_list_specifics(disk_kind()).ok()?;
        Some(Self {
            networks: Networks::new_with_refreshed_list().ok()?,
            listed: mounts(&disks),
            disks,
            at: Instant::now(),
            last: None,
        })
    }

    fn read(&mut self) -> Option<Io> {
        let since = self.at.elapsed();
        if since < IO_LEAST {
            return self.last;
        }
        // Interfaces and disks gone are let go, new ones taken: each moved what it did since it
        // was read before. A new interface moved nothing yet; a new disk is not counted once.
        self.networks.refresh(true);
        self.disks.refresh_specifics(true, disk_kind());
        self.at = Instant::now();
        let nets: Vec<NetMoved> = self
            .networks
            .values()
            .map(|net| NetMoved {
                loopback: !net.ip_networks().is_empty()
                    && net.ip_networks().iter().all(|ip| ip.addr.is_loopback()),
                down: net.received(),
                up: net.transmitted(),
            })
            .collect();
        let disks: Vec<DiskMoved> = self
            .disks
            .iter()
            .map(|disk| {
                let usage = disk.usage();
                let mount = disk.mount_point().to_string_lossy();
                DiskMoved {
                    device: disk_key(&disk.name().to_string_lossy(), &mount),
                    new: !self.listed.contains(mount.as_ref()),
                    read: usage.read_bytes,
                    written: usage.written_bytes,
                }
            })
            .collect();
        self.listed = mounts(&self.disks);
        self.last = rates(&nets, &disks, since.as_secs_f64());
        self.last
    }
}

/// Takes samples.
pub struct Sampler {
    system: System,
    users: Users,
    /// None where the network and the disks cannot be read: the rest is read still.
    io: Option<IoReader>,
    /// The system was read once: the CPU has a reading to be measured from.
    looked: bool,
}

impl Sampler {
    /// A sampler, or the system's error.
    pub fn new() -> Result<Self, String> {
        Ok(Self {
            system: System::new().map_err(|error| error.to_string())?,
            users: Users::new_with_refreshed_list().map_err(|error| error.to_string())?,
            io: IoReader::new(),
            looked: false,
        })
    }

    /// The processes, the CPU and the memory read again.
    fn look(&mut self) {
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
    }

    /// A sample now: the CPU (the machine's, each process's) since the sample before. The CPU is
    /// a difference of two readings, so the first sample looks twice, [`SECOND_LOOK`] apart: one
    /// look gives the machine 100% and every process 0%.
    pub fn sample(&mut self) -> Sample {
        if !self.looked {
            self.look();
            self.looked = true;
            std::thread::sleep(SECOND_LOOK);
        }
        self.look();
        let processes = self.system.processes();
        let names: HashMap<Pid, String> = processes
            .iter()
            .map(|(pid, process)| (*pid, process.name().to_string_lossy().into_owned()))
            .collect();
        // Each process's parent and start: sysinfo's, the kernel's where sysinfo gave none (macOS:
        // another user's process).
        let kernel = kinfo::read();
        let family = |pid: &Pid, process: &sysinfo::Process| family(*pid, process, &kernel);
        let mut ours = HashSet::new();
        let mut me = None;
        if let Ok(pid) = sysinfo::get_current_pid() {
            ours = ancestors(pid.as_u32(), |pid| {
                let pid = Pid::from_u32(pid);
                processes.get(&pid).map(|process| family(&pid, process))
            });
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
                let (parent, start) = family(pid, process);
                Proc {
                    pid: pid.as_u32(),
                    start,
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
                    parent: parent.map(|parent| {
                        (
                            parent,
                            names
                                .get(&Pid::from_u32(parent))
                                .cloned()
                                .unwrap_or_default(),
                        )
                    }),
                    parent_id: None,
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
        let procs = sorted(linked(procs));
        let net = match net::read() {
            Ok(reads) => Net::Read(net::owned(reads, &procs, |uid| self.user_named(uid))),
            Err(why) => Net::Failed(why),
        };
        Sample {
            net,
            procs,
            cores: self.system.cpus().len().max(1),
            cpu_percent: self.system.global_cpu_usage(),
            memory_used: self.system.used_memory(),
            memory_total: self.system.total_memory(),
            me,
            ours,
            io: self.io.as_mut().and_then(IoReader::read),
        }
    }

    /// The name of the user of this id, where the system gives sockets a user id (Linux).
    #[cfg(any(target_os = "linux", target_os = "android"))]
    fn user_named(&self, uid: u32) -> Option<String> {
        self.users
            .iter()
            .find(|user| **user.id() == uid)
            .map(|user| user.name().to_owned())
    }

    #[cfg(not(any(target_os = "linux", target_os = "android")))]
    #[allow(clippy::unused_self)]
    fn user_named(&self, _uid: u32) -> Option<String> {
        None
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
        // Its start as the table has it: the kernel's where sysinfo gives none (macOS).
        let kernel = if process.start_time() == 0 {
            kinfo::read()
        } else {
            kinfo::Table::new()
        };
        let (_, now) = family(pid, process, &kernel);
        // The same pid given to a process started later is not the one shown.
        if now != start {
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

/// A process's parent and start as the table shows them, the one place both are taken: sysinfo's,
/// and the kernel's where sysinfo gave none (macOS: another user's process).
fn family(pid: Pid, process: &sysinfo::Process, kernel: &kinfo::Table) -> (Option<u32>, u64) {
    kinfo::filled(
        process.parent().map(Pid::as_u32),
        process.start_time(),
        kernel.get(&pid.as_u32()),
    )
}

/// Why a process was not ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum End {
    Gone,
    Refused,
}

/// `me` and the processes above it, by pid: up the line of parents, once each (a loop of parents
/// ends it too). `look` gives a process's parent and its start (seconds). A parent that started
/// after its child is not its parent: the child's parent ended, and its pid was given to a newer
/// process (Windows keeps the old pid as the parent), so the line ends there.
pub fn ancestors(me: u32, look: impl Fn(u32) -> Option<(Option<u32>, u64)>) -> HashSet<u32> {
    let mut ours = HashSet::new();
    let mut at = Some(me);
    let mut child_start = u64::MAX;
    while let Some(pid) = at {
        let Some((parent, start)) = look(pid) else {
            // Gone, or not to be seen: it is ours only if it is the plugin itself.
            if pid == me {
                ours.insert(pid);
            }
            break;
        };
        if !is_parent(start, child_start) || !ours.insert(pid) {
            break;
        }
        child_start = start;
        at = parent;
    }
    ours
}

/// The process of a child's parent pid is its parent only if it started no later than the child
/// (seconds): one that started after it was given the pid of the child's parent, which ended
/// (Windows keeps the old pid as the parent).
pub fn is_parent(parent_start: u64, child_start: u64) -> bool {
    parent_start <= child_start
}

/// Each process with its parent's id: the process of its parent pid, if that one runs, is not the
/// process itself, and [`is_parent`].
fn linked(mut procs: Vec<Proc>) -> Vec<Proc> {
    let starts: HashMap<u32, u64> = procs.iter().map(|proc| (proc.pid, proc.start)).collect();
    for proc in &mut procs {
        proc.parent_id = proc
            .parent
            .as_ref()
            .map(|(pid, _)| *pid)
            .filter(|pid| *pid != proc.pid)
            .and_then(|pid| Some((pid, *starts.get(&pid)?)))
            .filter(|(_, start)| is_parent(*start, proc.start))
            .map(|(pid, start)| format!("{pid}:{start}"));
    }
    procs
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
        parent_id: None,
        read: 0,
        written: 0,
        status: String::new(),
        idle: false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_line_above_ends_at_a_parent_newer_than_its_child() {
        // me 50 (started 100) ← shell 40 (90) ← terminal 30 (80) ← 20, a pid given again (200).
        let table = HashMap::from([
            (50, (Some(40), 100)),
            (40, (Some(30), 90)),
            (30, (Some(20), 80)),
            (20, (Some(10), 200)),
            (10, (None, 1)),
        ]);
        let look = |pid: u32| table.get(&pid).copied();
        assert_eq!(
            ancestors(50, look),
            HashSet::from([50, 40, 30]),
            "20 started after 30: not its parent, nor 10 above it"
        );
        let same_second = HashMap::from([(5, (Some(4), 7)), (4, (None, 7))]);
        assert_eq!(
            ancestors(5, |pid| same_second.get(&pid).copied()),
            HashSet::from([5, 4]),
            "started in the same second: a parent still"
        );
        let looped = HashMap::from([(1, (Some(2), 5)), (2, (Some(1), 5))]);
        assert_eq!(
            ancestors(1, |pid| looped.get(&pid).copied()),
            HashSet::from([1, 2])
        );
        assert_eq!(
            ancestors(9, |_| None),
            HashSet::from([9]),
            "not seen: itself"
        );
        let parent_gone = HashMap::from([(9, (Some(8), 3))]);
        assert_eq!(
            ancestors(9, |pid| parent_gone.get(&pid).copied()),
            HashSet::from([9])
        );
    }

    #[test]
    fn a_process_is_under_its_parent_if_the_parent_runs_and_started_first() {
        let child = |pid: u32, start: u64, parent: Option<u32>| Proc {
            pid,
            start,
            parent: parent.map(|pid| (pid, String::new())),
            ..tests_proc()
        };
        let linked = linked(vec![
            child(10, 1, None),
            child(20, 5, Some(10)),
            child(30, 5, Some(20)),
            child(40, 9, Some(50)),
            child(50, 12, Some(10)),
            child(60, 3, Some(99)),
            child(70, 4, Some(70)),
        ]);
        let parents: Vec<(u32, Option<&str>)> = linked
            .iter()
            .map(|proc| (proc.pid, proc.parent_id.as_deref()))
            .collect();
        assert_eq!(
            parents,
            [
                (10, None),
                (20, Some("10:1")),
                (30, Some("20:5")),
                (40, None),
                (50, Some("10:1")),
                (60, None),
                (70, None),
            ],
            "the same second is a parent still; 50 started after 40: not its parent; 99 runs not; \
             70 is not its own"
        );
    }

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

    fn net(loopback: bool, down: u64, up: u64) -> NetMoved {
        NetMoved { loopback, down, up }
    }

    fn disk(device: &str, read: u64, written: u64) -> DiskMoved {
        DiskMoved {
            device: device.into(),
            new: false,
            read,
            written,
        }
    }

    #[test]
    fn a_disk_new_since_the_reading_before_is_not_counted_once() {
        let new = |device: &str, read: u64| DiskMoved {
            new: true,
            ..disk(device, read, read)
        };
        let io = rates(
            &[],
            &[
                // A snapshot mounted on macOS, listed first, with the drive's whole since boot.
                new("Macintosh HD", 300_000_000_000),
                disk("Macintosh HD", 4_000, 800),
                // A drive plugged in.
                new("/dev/sdc1", 9_000_000),
            ],
            2.0,
        )
        .expect("rates");
        assert_eq!(
            (io.disk_read, io.disk_write),
            (2_000.0, 400.0),
            "the drive listed before counts; nothing new"
        );
    }

    #[test]
    fn rates_count_each_interface_but_loopback_and_each_device_once() {
        let io = rates(
            &[
                net(false, 2_000, 400),
                net(true, 9_999, 9_999),
                net(false, 1_000, 0),
            ],
            &[
                // As macOS read them: the volumes of one drive, a moment apart.
                disk("Macintosh HD", 4_000, 800),
                disk("Macintosh HD", 3_900, 800),
                disk("/dev/sdb1", 2_000, 0),
            ],
            2.0,
        )
        .expect("rates");
        assert_eq!(
            io,
            Io {
                net_down: 1_500.0,
                net_up: 200.0,
                disk_read: 3_000.0,
                disk_write: 400.0,
            },
            "a drive's volumes once (the first read); loopback never"
        );
        assert_eq!(disk_key("", "/mnt/x"), "/mnt/x", "no name: its mount point");
        if cfg!(windows) {
            assert_eq!(disk_key("", "C:\\"), "C:\\");
            assert_eq!(
                disk_key("Data", "D:\\"),
                "D:\\",
                "a label may be shared: the mount"
            );
        } else {
            assert_eq!(
                disk_key("Macintosh HD", "/System/Volumes/Data"),
                "Macintosh HD"
            );
            assert_eq!(disk_key("/dev/sda2", "/home"), "/dev/sda2");
        }
        assert_eq!(
            rates(&[], &[], 1.0),
            Some(Io::default()),
            "nothing read: nothing moved"
        );
        for seconds in [0.0, -1.0, f64::NAN, f64::INFINITY] {
            assert_eq!(rates(&[net(false, 5, 5)], &[], seconds), None, "{seconds}");
        }
    }

    #[test]
    fn readings_too_close_keep_the_rate_before() {
        let mut reader = IoReader::new().expect("this machine's network and disks");
        assert_eq!(reader.read(), None, "at once: nothing yet");
        reader.at = Instant::now()
            .checked_sub(Duration::from_secs(1))
            .expect("a second ago");
        let first = reader.read().expect("a second apart");
        assert!(first.net_down >= 0.0 && first.disk_write >= 0.0);
        assert_eq!(reader.read(), Some(first), "at once again: the rate before");

        // Every disk taken as new (none listed before): none counted, and listed from now on.
        reader.listed.clear();
        reader.at = Instant::now()
            .checked_sub(Duration::from_secs(1))
            .expect("a second ago");
        let all_new = reader.read().expect("a second apart");
        assert_eq!((all_new.disk_read, all_new.disk_write), (0.0, 0.0));
        assert!(
            !reader.listed.is_empty() && reader.listed == mounts(&reader.disks),
            "the disks are listed: the next reading counts them"
        );
    }

    #[test]
    fn a_sample_holds_this_plugin_and_those_above_it() {
        let mut sampler = Sampler::new().expect("a sampler");
        let began = Instant::now();
        let sample = sampler.sample();
        assert!(
            began.elapsed() >= SECOND_LOOK && sample.io.is_some(),
            "the first sample looks twice: the CPU, the network and the disks measured"
        );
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
