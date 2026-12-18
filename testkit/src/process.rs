//! Whether a program a test started still runs, and ending it.
//!
//! A process id alone does not name a process: once one ends, Windows soon gives its id to
//! another (a test under load starts many). So on Windows a process counts only when its id and
//! its program's file name both match. On Linux and macOS ids are given in turn and come round
//! again only after many thousands, so the id is enough there (`kill -0`).

use std::process::{Command, Stdio};

/// The program `pid` runs as, on Windows (its file name, `fake_docker.exe`), when it runs.
#[cfg(windows)]
fn program_of(pid: u32) -> Option<String> {
    let out = Command::new("tasklist")
        .args(["/FI", &format!("PID eq {pid}"), "/FO", "CSV", "/NH"])
        .stderr(Stdio::null())
        .output()
        .expect("tasklist");
    // A row is `"name","pid",...`; when none matches, tasklist says so in the system's
    // language, in a line that does not start with a quote.
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .find_map(|row| {
            let mut fields = row.split("\",\"");
            let name = fields.next()?.strip_prefix('"')?;
            (fields.next()? == pid.to_string()).then(|| name.to_owned())
        })
}

/// Whether the process `pid` runs and is the program `program` (its file name with no
/// extension, as `fake_docker`; the extension is the system's own).
#[must_use]
pub fn runs(pid: u32, program: &str) -> bool {
    #[cfg(windows)]
    {
        let file = format!("{program}{}", std::env::consts::EXE_SUFFIX);
        program_of(pid).is_some_and(|name| name.eq_ignore_ascii_case(&file))
    }
    #[cfg(not(windows))]
    {
        let _ = program;
        Command::new("kill")
            .args(["-0", &pid.to_string()])
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|status| status.success())
    }
}

/// Ends the process `pid` when it runs as `program` (never another that took its id).
pub fn end(pid: u32, program: &str) {
    if !runs(pid, program) {
        return;
    }
    let _ = if cfg!(windows) {
        Command::new("taskkill")
            .args(["/F", "/PID", &pid.to_string()])
            .output()
    } else {
        Command::new("kill")
            .args(["-KILL", &pid.to_string()])
            .output()
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    fn this_program() -> String {
        let me = std::env::current_exe().expect("this test");
        me.file_stem()
            .expect("a name")
            .to_string_lossy()
            .into_owned()
    }

    #[test]
    fn a_running_program_counts_by_its_id_and_name() {
        assert!(runs(std::process::id(), &this_program()));
    }

    #[cfg(windows)]
    #[test]
    fn an_id_held_by_another_program_does_not_count() {
        assert!(!runs(std::process::id(), "fake_docker"));
    }

    #[test]
    fn a_program_that_ended_does_not_count() {
        let mut child = Command::new(std::env::current_exe().expect("this test"))
            .arg("--list")
            .stdout(Stdio::null())
            .spawn()
            .expect("started");
        let pid = child.id();
        child.wait().expect("ended");
        assert!(!runs(pid, &this_program()));
    }
}
