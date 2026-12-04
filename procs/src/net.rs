//! The machine's sockets, as the system's own tables give them (the library netstat2: Windows's
//! TCP and UDP tables, Linux's sock_diag and `/proc/<pid>/fd`, macOS's libproc), and the processes
//! holding them. No packet is read: no rates, no contents, nothing that needs the administrator.
//!
//! What a person who is not the administrator is given differs: Windows gives every socket and its
//! process; Linux every socket, but not the process of another user's (its user, though); macOS
//! only the sockets of processes it may look into (the person's own).
//!
//! netstat2 gives a UDP socket no remote end: they are listed with the listening ones.

use std::collections::{BTreeMap, HashMap};
use std::net::{IpAddr, SocketAddr};

use netstat2::{AddressFamilyFlags, ProtocolFlags, ProtocolSocketInfo, SocketInfo, TcpState};

use crate::sample::Proc;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Proto {
    Tcp,
    Udp,
}

impl Proto {
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Tcp => "TCP",
            Self::Udp => "UDP",
        }
    }
}

/// A socket as the system's tables give it.
#[derive(Debug, Clone, PartialEq)]
pub struct Read {
    pub proto: Proto,
    pub local: SocketAddr,
    /// A TCP socket's other end; none listening, none for UDP.
    pub remote: Option<SocketAddr>,
    /// TCP only.
    pub state: Option<TcpState>,
    /// The processes holding it (0, the system's idle process on Windows, is none).
    pub pids: Vec<u32>,
    /// Its user's id, where the system says (Linux): known even when its process is not.
    pub uid: Option<u32>,
}

impl From<SocketInfo> for Read {
    fn from(info: SocketInfo) -> Self {
        // A socket no one holds (inode 0: a connection closing, in TIME_WAIT) is given uid 0,
        // which is no one's, not root's.
        #[cfg(any(target_os = "linux", target_os = "android"))]
        let uid = (info.inode != 0).then_some(info.uid);
        #[cfg(not(any(target_os = "linux", target_os = "android")))]
        let uid = None;
        match info.protocol_socket_info {
            ProtocolSocketInfo::Tcp(tcp) => Self {
                proto: Proto::Tcp,
                local: SocketAddr::new(tcp.local_addr, tcp.local_port),
                remote: (tcp.state != TcpState::Listen)
                    .then(|| SocketAddr::new(tcp.remote_addr, tcp.remote_port)),
                state: Some(tcp.state),
                pids: info.associated_pids,
                uid,
            },
            ProtocolSocketInfo::Udp(udp) => Self {
                proto: Proto::Udp,
                local: SocketAddr::new(udp.local_addr, udp.local_port),
                remote: None,
                state: None,
                pids: info.associated_pids,
                uid,
            },
        }
    }
}

impl Read {
    /// Listening for others: a TCP socket listening, or any UDP one (bound; these tables give UDP
    /// no other end).
    #[must_use]
    pub fn listening(&self) -> bool {
        self.proto == Proto::Udp || self.state == Some(TcpState::Listen)
    }

    /// The plugin's id of it: its protocol and ends. The same socket read again has the same id;
    /// two read apart (macOS gives one a process; a port shared by several sockets) are one.
    #[must_use]
    pub fn id(&self) -> String {
        let proto = match self.proto {
            Proto::Tcp => "tcp",
            Proto::Udp => "udp",
        };
        match self.remote {
            Some(remote) if !self.listening() => format!("{proto}:{}-{remote}", self.local),
            _ => format!("{proto}:{}", self.local),
        }
    }
}

/// The machine's sockets now, or the system's error. A socket the system fails to describe
/// is left out (on macOS, one closed between two calls), not the whole table.
pub fn read() -> Result<Vec<Read>, String> {
    let all = netstat2::iterate_sockets_info(
        AddressFamilyFlags::IPV4 | AddressFamilyFlags::IPV6,
        ProtocolFlags::TCP | ProtocolFlags::UDP,
    )
    .map_err(|error| error.to_string())?;
    Ok(all.filter_map(Result::ok).map(Read::from).collect())
}

/// A process holding a socket.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Owner {
    /// The process's id in the plugin (pid and start), as the processes view names it.
    pub id: String,
    pub pid: u32,
    pub name: String,
}

/// A socket as the plugin shows it.
#[derive(Debug, Clone, PartialEq)]
pub struct Socket {
    pub id: String,
    pub proto: Proto,
    pub local: SocketAddr,
    pub remote: Option<SocketAddr>,
    pub state: Option<TcpState>,
    /// The processes holding it, by pid; none the system does not say (another user's, or a
    /// connection closing).
    pub owners: Vec<Owner>,
    /// The user of its first process, else the user the system says it is of; empty if neither.
    pub user: String,
    pub listening: bool,
}

/// Neither a loopback address nor "every address": another machine's.
fn elsewhere(ip: IpAddr) -> bool {
    let ip = ip.to_canonical();
    !ip.is_loopback() && !ip.is_unspecified()
}

impl Socket {
    /// A connection to another machine (not the machine speaking to itself).
    #[must_use]
    pub fn outside(&self) -> bool {
        self.remote.is_some_and(|remote| elsewhere(remote.ip()))
    }

    /// Listening on an address other machines reach: every address, or one not loopback.
    #[must_use]
    pub fn open(&self) -> bool {
        let ip = self.local.ip().to_canonical();
        !ip.is_loopback()
    }

    /// Its processes, as a cell: the first one's name, and how many more.
    #[must_use]
    pub fn owner_text(&self) -> String {
        match self.owners.as_slice() {
            [] => String::new(),
            [one] => one.name.clone(),
            [first, rest @ ..] => format!("{} +{}", first.name, rest.len()),
        }
    }

    /// Its first process's pid.
    #[must_use]
    pub fn first_pid(&self) -> Option<u32> {
        self.owners.first().map(|owner| owner.pid)
    }
}

/// The order of a connection's state in the table: the open ones first, the closing ones last.
fn state_rank(state: Option<TcpState>) -> u8 {
    match state {
        Some(TcpState::Established) => 0,
        Some(TcpState::SynSent | TcpState::SynReceived) => 1,
        Some(TcpState::CloseWait) => 2,
        Some(TcpState::FinWait1 | TcpState::FinWait2 | TcpState::Closing | TcpState::LastAck) => 3,
        Some(TcpState::TimeWait) => 4,
        _ => 5,
    }
}

/// The sockets read, each once (by [`Read::id`], their processes together), with their processes
/// from `procs` (a pid not there, or 0, is none: it ended between the two readings) and their
/// users (`user_of` names a user id). The connections come first, the open ones first, then by
/// process; then the listening ones by port.
pub fn owned(
    reads: Vec<Read>,
    procs: &[Proc],
    user_of: impl Fn(u32) -> Option<String>,
) -> Vec<Socket> {
    let by_pid: HashMap<u32, &Proc> = procs.iter().map(|proc| (proc.pid, proc)).collect();
    let mut once: BTreeMap<String, Read> = BTreeMap::new();
    for read in reads {
        once.entry(read.id())
            .and_modify(|kept| {
                kept.pids.extend(&read.pids);
                kept.uid = kept.uid.or(read.uid);
            })
            .or_insert(read);
    }
    let mut sockets: Vec<Socket> = once
        .into_iter()
        .map(|(id, mut read)| {
            read.pids.sort_unstable();
            read.pids.dedup();
            let found: Vec<&Proc> = read
                .pids
                .iter()
                .filter(|pid| **pid != 0)
                .filter_map(|pid| by_pid.get(pid).copied())
                .collect();
            let user = found
                .iter()
                .map(|proc| proc.user.clone())
                .find(|user| !user.is_empty())
                .or_else(|| read.uid.and_then(&user_of))
                .unwrap_or_default();
            Socket {
                id,
                listening: read.listening(),
                proto: read.proto,
                local: read.local,
                remote: read.remote,
                state: read.state,
                owners: found
                    .iter()
                    .map(|proc| Owner {
                        id: proc.id(),
                        pid: proc.pid,
                        name: proc.name.clone(),
                    })
                    .collect(),
                user,
            }
        })
        .collect();
    sockets.sort_by(|a, b| {
        a.listening
            .cmp(&b.listening)
            .then_with(|| {
                if a.listening {
                    (a.local.port(), a.proto).cmp(&(b.local.port(), b.proto))
                } else {
                    state_rank(a.state).cmp(&state_rank(b.state)).then_with(|| {
                        a.owner_text()
                            .to_lowercase()
                            .cmp(&b.owner_text().to_lowercase())
                    })
                }
            })
            .then_with(|| a.id.cmp(&b.id))
    });
    sockets
}

/// The sockets of a sample: read, not read yet, or why they cannot be.
#[derive(Debug, Clone, Default, PartialEq)]
pub enum Net {
    #[default]
    Unread,
    Read(Vec<Socket>),
    Failed(String),
}

impl Net {
    /// The sockets read (none when not read).
    #[must_use]
    pub fn sockets(&self) -> &[Socket] {
        match self {
            Self::Read(sockets) => sockets,
            _ => &[],
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sample::tests_proc;

    fn tcp(local: &str, remote: &str, state: TcpState, pids: &[u32]) -> Read {
        Read {
            proto: Proto::Tcp,
            local: local.parse().expect("an address"),
            remote: (state != TcpState::Listen).then(|| remote.parse().expect("an address")),
            state: Some(state),
            pids: pids.to_vec(),
            uid: None,
        }
    }

    fn udp(local: &str, pids: &[u32]) -> Read {
        Read {
            proto: Proto::Udp,
            local: local.parse().expect("an address"),
            remote: None,
            state: None,
            pids: pids.to_vec(),
            uid: None,
        }
    }

    fn proc(pid: u32, start: u64, name: &str, user: &str) -> Proc {
        Proc {
            pid,
            start,
            name: name.into(),
            user: user.into(),
            ..tests_proc()
        }
    }

    #[test]
    fn a_socket_read_twice_is_one_with_its_processes_together() {
        let procs = [
            proc(10, 5, "nginx", "www"),
            proc(11, 6, "nginx", "www"),
            proc(20, 7, "curl", "me"),
            // Windows lists its idle process: pid 0 holds no socket.
            proc(0, 0, "System Idle Process", ""),
        ];
        let sockets = owned(
            vec![
                // macOS gives a shared socket once a process; Linux once, with every pid.
                tcp("0.0.0.0:80", "0.0.0.0:0", TcpState::Listen, &[11]),
                tcp("0.0.0.0:80", "0.0.0.0:0", TcpState::Listen, &[10, 11]),
                tcp(
                    "10.0.0.2:50000",
                    "93.184.216.34:443",
                    TcpState::Established,
                    &[20],
                ),
                // Windows's closing connections are the idle process's (0); 99 ended since.
                tcp(
                    "10.0.0.2:50001",
                    "93.184.216.34:443",
                    TcpState::TimeWait,
                    &[0],
                ),
                tcp(
                    "10.0.0.2:50002",
                    "93.184.216.34:443",
                    TcpState::Established,
                    &[99],
                ),
            ],
            &procs,
            |_| None,
        );
        let ids: Vec<&str> = sockets.iter().map(|socket| socket.id.as_str()).collect();
        assert_eq!(
            ids,
            [
                "tcp:10.0.0.2:50002-93.184.216.34:443",
                "tcp:10.0.0.2:50000-93.184.216.34:443",
                "tcp:10.0.0.2:50001-93.184.216.34:443",
                "tcp:0.0.0.0:80",
            ],
            "connections, the open ones first (no process before a name), then the listening"
        );
        let listen = &sockets[3];
        assert!(listen.listening && listen.open());
        assert_eq!(
            listen.owners,
            [
                Owner {
                    id: "10:5".into(),
                    pid: 10,
                    name: "nginx".into()
                },
                Owner {
                    id: "11:6".into(),
                    pid: 11,
                    name: "nginx".into()
                },
            ],
            "each process once, by pid"
        );
        assert_eq!(listen.owner_text(), "nginx +1");
        assert_eq!(listen.user, "www");
        assert_eq!(sockets[1].owner_text(), "curl");
        assert!(sockets[1].outside());
        assert!(sockets[0].owners.is_empty() && sockets[2].owners.is_empty());
        assert_eq!(sockets[0].first_pid(), None);
    }

    #[test]
    fn the_listening_are_by_port_and_udp_is_listening() {
        let sockets = owned(
            vec![
                udp("0.0.0.0:5353", &[]),
                tcp("127.0.0.1:8080", "0.0.0.0:0", TcpState::Listen, &[]),
                udp("[::1]:53", &[]),
                tcp("[::]:22", "[::]:0", TcpState::Listen, &[]),
            ],
            &[],
            |_| None,
        );
        let ids: Vec<&str> = sockets.iter().map(|socket| socket.id.as_str()).collect();
        assert_eq!(
            ids,
            [
                "tcp:[::]:22",
                "udp:[::1]:53",
                "udp:0.0.0.0:5353",
                "tcp:127.0.0.1:8080"
            ]
        );
        let open: Vec<bool> = sockets.iter().map(Socket::open).collect();
        assert_eq!(
            open,
            [true, false, true, false],
            "loopback is not open; every address is"
        );
        assert!(
            sockets
                .iter()
                .all(|socket| socket.listening && !socket.outside())
        );
    }

    #[test]
    fn loopback_is_not_outside_and_the_user_comes_from_the_system_when_the_process_does_not() {
        let mut mapped = tcp(
            "[::ffff:127.0.0.1]:5000",
            "[::ffff:127.0.0.1]:80",
            TcpState::Established,
            &[],
        );
        mapped.uid = Some(1000);
        let sockets = owned(
            vec![
                mapped,
                tcp("127.0.0.1:5001", "127.0.0.1:80", TcpState::SynSent, &[]),
                tcp("[::1]:5002", "[::1]:80", TcpState::CloseWait, &[]),
            ],
            &[],
            |uid| (uid == 1000).then(|| "alice".to_owned()),
        );
        assert!(
            sockets.iter().all(|socket| !socket.outside()),
            "{sockets:?}"
        );
        let mapped = sockets
            .iter()
            .find(|socket| socket.id.starts_with("tcp:[::ffff:"))
            .expect("the mapped one");
        assert_eq!(mapped.user, "alice", "no process, but its user");
        let states: Vec<Option<TcpState>> = sockets.iter().map(|socket| socket.state).collect();
        assert_eq!(
            states,
            [
                Some(TcpState::Established),
                Some(TcpState::SynSent),
                Some(TcpState::CloseWait)
            ]
        );
    }

    #[cfg(any(target_os = "linux", target_os = "android"))]
    #[test]
    fn a_socket_no_one_holds_is_of_no_user() {
        use netstat2::TcpSocketInfo;
        let info = |inode: u32, uid: u32| SocketInfo {
            protocol_socket_info: ProtocolSocketInfo::Tcp(TcpSocketInfo {
                local_addr: "10.0.0.2".parse().expect("an address"),
                local_port: 5000,
                remote_addr: "1.1.1.1".parse().expect("an address"),
                remote_port: 443,
                state: TcpState::TimeWait,
            }),
            associated_pids: Vec::new(),
            inode,
            uid,
        };
        assert_eq!(
            Read::from(info(0, 0)).uid,
            None,
            "closing: uid 0 is no one's"
        );
        assert_eq!(Read::from(info(77, 1000)).uid, Some(1000));
        assert_eq!(Read::from(info(78, 0)).uid, Some(0), "held by root");
    }

    #[test]
    fn this_machines_table_holds_a_socket_this_test_opens() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("a port");
        let port = listener.local_addr().expect("its address").port();
        let reads = read().expect("the sockets");
        let me = std::process::id();
        let mine = reads
            .iter()
            .find(|read| read.listening() && read.local.port() == port && read.proto == Proto::Tcp)
            .expect("the listener");
        assert!(mine.pids.contains(&me), "{mine:?}");
        assert_eq!(mine.id(), format!("tcp:127.0.0.1:{port}"));
    }
}
