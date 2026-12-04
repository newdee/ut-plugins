//! A process for the tests to find and end: `spin busy|idle|listen SECONDS MARK [PORT [CONNECT]]`.
//! `busy` keeps one core at work; `idle` sleeps; `listen` sleeps holding sockets: TCP and UDP on
//! 127.0.0.1:PORT, and a TCP connection to 127.0.0.1:CONNECT when given. It ends by itself after
//! SECONDS. MARK is only there to be found in its command line.

use std::net::{TcpListener, TcpStream, UdpSocket};
use std::time::{Duration, Instant};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let how = args.first().map_or("idle", String::as_str);
    let busy = how == "busy";
    let seconds: u64 = args.get(1).and_then(|s| s.parse().ok()).unwrap_or(30);
    let port = |at: usize| args.get(at).and_then(|s| s.parse::<u16>().ok());
    let mut held = (None, None, None);
    if how == "listen" {
        let listen = port(3).expect("a port to listen on");
        held = (
            Some(TcpListener::bind(("127.0.0.1", listen)).expect("TCP bound")),
            Some(UdpSocket::bind(("127.0.0.1", listen)).expect("UDP bound")),
            port(4).map(|to| TcpStream::connect(("127.0.0.1", to)).expect("connected")),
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
