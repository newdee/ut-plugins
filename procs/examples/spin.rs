//! A process for the tests to find and end: `spin busy|idle|listen SECONDS MARK [CONNECT]`.
//! `busy` keeps one core at work; `idle` sleeps; `listen` sleeps holding sockets: TCP and UDP on
//! one port of 127.0.0.1 it finds free for both and holds (said first on its output, `port N`), and
//! a TCP connection to 127.0.0.1:CONNECT when given. It ends by itself after SECONDS. MARK is only
//! there to be found in its command line.
//!
//! The port is found here, not by the test: a port the test found and let go could be taken by
//! another process before this one bound it.

use std::io::Write as _;
use std::net::{TcpListener, TcpStream, UdpSocket};
use std::time::{Duration, Instant};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let how = args.first().map_or("idle", String::as_str);
    let busy = how == "busy";
    let seconds: u64 = args.get(1).and_then(|s| s.parse().ok()).unwrap_or(30);
    let mut held = (None, None, None);
    if how == "listen" {
        let (tcp, udp) = both_bound();
        let port = tcp.local_addr().expect("its address").port();
        let mut out = std::io::stdout();
        writeln!(out, "port {port}").expect("said");
        out.flush().expect("said");
        let to = args.get(3).and_then(|s| s.parse::<u16>().ok());
        held = (
            Some(tcp),
            Some(udp),
            to.map(|to| TcpStream::connect(("127.0.0.1", to)).expect("connected")),
        );
    }
    let until = Instant::now() + Duration::from_secs(seconds);
    let mut sum: u64 = 0;
    while Instant::now() < until {
        if busy {
            for i in 0..1_000_000_u64 {
                sum = sum.wrapping_add(i ^ sum.rotate_left(7));
            }
            std::hint::black_box(sum);
        } else {
            std::thread::sleep(Duration::from_millis(100));
        }
    }
    drop(held);
}

/// TCP and UDP bound on one port of 127.0.0.1, tried at random in the dynamic range (49152 to
/// 65535). Not the port the system gives for TCP: Windows gives them in turn, and reserves UDP
/// ports in blocks of 100 (Hyper-V, WSL), so 100 ports in turn could all be reserved for UDP.
fn both_bound() -> (TcpListener, UdpSocket) {
    use std::hash::{BuildHasher as _, RandomState};
    const FIRST: u16 = 49152;
    const TRIES: u64 = 1000;
    let random = RandomState::new();
    for attempt in 0..TRIES {
        let offset = u16::try_from(random.hash_one(attempt) % u64::from(u16::MAX - FIRST + 1))
            .expect("in the range");
        let port = FIRST + offset;
        if let Ok(tcp) = TcpListener::bind(("127.0.0.1", port))
            && let Ok(udp) = UdpSocket::bind(("127.0.0.1", port))
        {
            return (tcp, udp);
        }
    }
    panic!("no port free for both TCP and UDP in {TRIES} tries")
}
