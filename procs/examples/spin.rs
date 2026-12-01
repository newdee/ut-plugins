//! A process for the tests to find and end: `spin busy|idle SECONDS MARK`. `busy` keeps one core
//! at work; `idle` sleeps. It ends by itself after SECONDS. MARK is only there to be found in its
//! command line.

use std::time::{Duration, Instant};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let busy = args.first().is_some_and(|how| how == "busy");
    let seconds: u64 = args.get(1).and_then(|s| s.parse().ok()).unwrap_or(30);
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
}
