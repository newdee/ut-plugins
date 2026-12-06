//! A git for the tests: the real one, after a pause when it is asked for the status of a
//! repository whose folder's name begins with `slow` (`git -C <folder> … status …`), so that the
//! time a round has runs out on such repositories.

use std::path::Path;
use std::process::{Command, ExitCode};
use std::time::Duration;

/// How long `status` takes in a `slow…` repository.
const PAUSE: Duration = Duration::from_secs(5);

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let slow = args.windows(2).any(|pair| {
        pair[0] == "-C"
            && Path::new(&pair[1])
                .file_name()
                .is_some_and(|name| name.to_string_lossy().starts_with("slow"))
    });
    if slow && args.iter().any(|arg| arg == "status") {
        std::thread::sleep(PAUSE);
    }
    match Command::new("git").args(&args).status() {
        Ok(status) => ExitCode::from(
            status
                .code()
                .and_then(|code| u8::try_from(code).ok())
                .unwrap_or(1),
        ),
        Err(error) => {
            eprintln!("slow_git: {error}");
            ExitCode::FAILURE
        }
    }
}
