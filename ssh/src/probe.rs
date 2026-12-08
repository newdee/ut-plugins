//! Whether a host answers: a TCP connection to its address and the server's first line, the SSH
//! banner (`SSH-2.0-OpenSSH_9.6`). Nothing is sent and no one logs in.

use std::io::Read as _;
use std::net::{SocketAddr, TcpStream, ToSocketAddrs};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

/// A banner is at most this long (RFC 4253: 255 with its end).
const BANNER_MOST: usize = 255;
/// What a server that is not SSH said is cut to this.
const SAID_MOST: usize = 80;

/// What a probe found.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum Reach {
    /// An SSH server answered; its software (`OpenSSH_9.6`).
    Ssh { software: String },
    /// Something answered that is not SSH.
    NotSsh { said: String },
    /// Nothing listens there.
    Refused,
    /// No answer in time.
    NoAnswer,
    /// The name is not known.
    NoName { name: String },
    /// Reached through another host (`ProxyJump`, `ProxyCommand`): not probed alone.
    Indirect,
    /// Another failure, in the system's words.
    Failed { reason: String },
}

impl Reach {
    pub fn reachable(&self) -> bool {
        matches!(self, Self::Ssh { .. })
    }
}

/// One probe kept: when, of what, and what came of it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Probe {
    /// Milliseconds.
    pub at: i64,
    /// `hostname:port` as probed.
    pub address: String,
    pub reach: Reach,
}

/// Probes `host:port` within `within` in all (name, connection and banner).
pub fn probe(host: &str, port: u16, within: Duration) -> Reach {
    let until = Instant::now() + within;
    // The system's resolver keeps no time of ours: it is asked aside, and waited for no longer.
    let (told, answer) = std::sync::mpsc::channel();
    let name = host.to_owned();
    std::thread::spawn(move || {
        let found = (name.as_str(), port)
            .to_socket_addrs()
            .map(Iterator::collect::<Vec<SocketAddr>>);
        let _ = told.send(found);
    });
    let addresses = match answer.recv_timeout(within) {
        Ok(Ok(addresses)) => addresses,
        Ok(Err(_)) => {
            return Reach::NoName {
                name: clean(host, SAID_MOST),
            };
        }
        Err(_) => return Reach::NoAnswer,
    };
    if addresses.is_empty() {
        return Reach::NoName {
            name: clean(host, SAID_MOST),
        };
    }
    let mut last = Reach::NoAnswer;
    for address in addresses {
        let left = until.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Reach::NoAnswer;
        }
        match TcpStream::connect_timeout(&address, left) {
            Ok(stream) => return banner_of(stream, until),
            Err(error) => {
                last = match error.kind() {
                    std::io::ErrorKind::ConnectionRefused => Reach::Refused,
                    std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock => {
                        Reach::NoAnswer
                    }
                    _ => Reach::Failed {
                        reason: clean(&error.to_string(), SAID_MOST),
                    },
                };
            }
        }
    }
    last
}

/// Reads the server's first line by `until`.
fn banner_of(mut stream: TcpStream, until: Instant) -> Reach {
    let mut got = Vec::new();
    let mut byte = [0u8; 64];
    loop {
        let left = until.saturating_duration_since(Instant::now());
        if left.is_zero() {
            break;
        }
        let _ = stream.set_read_timeout(Some(left));
        match stream.read(&mut byte) {
            Ok(0) | Err(_) => break,
            Ok(n) => {
                got.extend_from_slice(&byte[..n]);
                if got.contains(&b'\n') || got.len() >= BANNER_MOST {
                    break;
                }
            }
        }
    }
    let text = String::from_utf8_lossy(&got);
    // A server may send other lines before its banner (RFC 4253 4.2); the banner is the one
    // that starts with SSH-.
    let line = text
        .lines()
        .find(|line| line.starts_with("SSH-"))
        .or_else(|| text.lines().next())
        .unwrap_or_default();
    if let Some(rest) = line.strip_prefix("SSH-") {
        // SSH-protoversion-softwareversion SP comments
        let software = rest
            .split_once('-')
            .map_or(rest, |(_, software)| software)
            .split_whitespace()
            .next()
            .unwrap_or_default();
        return Reach::Ssh {
            software: clean(software, SAID_MOST),
        };
    }
    if got.is_empty() {
        return Reach::NoAnswer;
    }
    Reach::NotSsh {
        said: clean(line, SAID_MOST),
    }
}

/// One line, no control characters, at most `most` characters.
fn clean(text: &str, most: usize) -> String {
    ut_plugin_kit::text::shortened(&ut_plugin_kit::text::one_line(text), most)
}

#[cfg(test)]
mod tests {
    use std::io::Write as _;
    use std::net::TcpListener;

    use super::*;

    fn server(answer: &'static [u8]) -> u16 {
        let listener = TcpListener::bind("127.0.0.1:0").expect("a port");
        let port = listener.local_addr().expect("its address").port();
        std::thread::spawn(move || {
            if let Ok((mut stream, _)) = listener.accept() {
                let _ = stream.write_all(answer);
                std::thread::sleep(Duration::from_secs(3));
            }
        });
        port
    }

    #[test]
    fn a_banner_says_the_software() {
        let port = server(b"SSH-2.0-OpenSSH_9.6p1 Ubuntu-3ubuntu13\r\n");
        assert_eq!(
            probe("127.0.0.1", port, Duration::from_secs(2)),
            Reach::Ssh {
                software: "OpenSSH_9.6p1".into()
            }
        );
        let port = server(b"hello first\r\nSSH-2.0-dropbear_2022.83\r\n");
        assert_eq!(
            probe("127.0.0.1", port, Duration::from_secs(2)),
            Reach::Ssh {
                software: "dropbear_2022.83".into()
            }
        );
    }

    #[test]
    fn not_ssh_silence_refusal_and_unknown_names_are_told_apart() {
        let port = server(b"HTTP/1.1 400 Bad Request\r\n\r\n");
        assert_eq!(
            probe("127.0.0.1", port, Duration::from_secs(2)),
            Reach::NotSsh {
                said: "HTTP/1.1 400 Bad Request".into()
            }
        );
        let port = server(b"");
        let started = Instant::now();
        assert_eq!(
            probe("127.0.0.1", port, Duration::from_secs(1)),
            Reach::NoAnswer
        );
        assert!(started.elapsed() < Duration::from_secs(2));
        // A port just freed: nothing listens.
        let free = TcpListener::bind("127.0.0.1:0")
            .expect("a port")
            .local_addr()
            .expect("its address")
            .port();
        assert!(matches!(
            probe("127.0.0.1", free, Duration::from_secs(2)),
            Reach::Refused | Reach::NoAnswer
        ));
        // A resolver that answers every name (a proxy's fake addresses) knows no unknown name.
        let resolves = ("no-such-host.invalid", 22).to_socket_addrs().is_ok();
        if !resolves {
            assert!(matches!(
                probe("no-such-host.invalid", 22, Duration::from_secs(5)),
                Reach::NoName { .. }
            ));
        }
    }
}
