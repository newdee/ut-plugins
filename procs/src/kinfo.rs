//! The kernel's table of processes on macOS: each process's parent and start, as `ps` reads them
//! (`sysctl(CTL_KERN, KERN_PROC, KERN_PROC_ALL)`), given to anyone. sysinfo reads them with
//! `proc_pidinfo(PROC_PIDTBSDINFO)`, which macOS refuses for another user's process to one not the
//! administrator: sysinfo then gives the process no parent and a start of 0, and this table fills
//! those two in ([`filled`]). Elsewhere the table is empty: sysinfo reads them all.

use std::collections::HashMap;

/// A process's parent pid (0: none) and start (seconds since 1970), by pid.
pub type Table = HashMap<u32, (u32, u64)>;

/// The kernel's table now; empty where there is none to read (not macOS) or it cannot be read.
pub fn read() -> Table {
    #[cfg(target_os = "macos")]
    {
        macos::read().unwrap_or_default()
    }
    #[cfg(not(target_os = "macos"))]
    {
        Table::new()
    }
}

/// A process's parent and start: sysinfo's, and the kernel's `known` where sysinfo gave none (no
/// parent; a start of 0). A parent pid of 0 is none.
pub fn filled(parent: Option<u32>, start: u64, known: Option<&(u32, u64)>) -> (Option<u32>, u64) {
    let parent = parent.or_else(|| known.map(|(parent, _)| *parent).filter(|pid| *pid != 0));
    let start = if start == 0 {
        known.map_or(0, |(_, start)| *start)
    } else {
        start
    };
    (parent, start)
}

// The one place in the workspace where unsafe code is allowed: two calls to sysctl.
#[cfg(target_os = "macos")]
#[allow(unsafe_code)]
mod macos {
    use super::Table;

    /// `struct kinfo_proc` of `<sys/sysctl.h>`, the same on arm64 and x86_64 (asserted with clang's
    /// `offsetof` for both, macOS 26): its size, and where the fields read are. The libc crate
    /// does not have it. Each read is checked against this process's own entry ([`parsed`]).
    pub(super) const SIZE: usize = 648;
    /// `kp_proc.p_starttime.tv_sec`, a `time_t` (8 bytes).
    pub(super) const START: usize = 0;
    /// `kp_proc.p_pid`, an `int`.
    pub(super) const PID: usize = 40;
    /// `kp_eproc.e_ppid`, an `int`.
    pub(super) const PARENT: usize = 560;
    /// Processes started between asking the size and reading are given room: this many more.
    const ROOM: usize = 64;

    pub fn read() -> Option<Table> {
        let mut name = [libc::CTL_KERN, libc::KERN_PROC, libc::KERN_PROC_ALL];
        // A table grown past the room between the two calls (ENOMEM) is asked again.
        for _ in 0..3 {
            let mut size = 0;
            // SAFETY: with no buffer, sysctl only writes the size the table needs to `size`.
            let asked = unsafe {
                libc::sysctl(
                    name.as_mut_ptr(),
                    3,
                    std::ptr::null_mut(),
                    &raw mut size,
                    std::ptr::null_mut(),
                    0,
                )
            };
            if asked != 0 {
                return None;
            }
            size += ROOM * SIZE;
            let mut table = vec![0_u8; size];
            // SAFETY: the buffer holds `size` bytes, and sysctl writes at most `size` bytes to it,
            // setting `size` to the bytes written.
            let read = unsafe {
                libc::sysctl(
                    name.as_mut_ptr(),
                    3,
                    table.as_mut_ptr().cast(),
                    &raw mut size,
                    std::ptr::null_mut(),
                    0,
                )
            };
            if read == 0 {
                table.truncate(size);
                return parsed(
                    &table,
                    std::process::id(),
                    std::os::unix::process::parent_id(),
                );
            }
            if std::io::Error::last_os_error().raw_os_error() != Some(libc::ENOMEM) {
                return None;
            }
        }
        None
    }

    /// The table in `bytes`, if it is whole entries and gives this process (`me`) its parent
    /// (`parent`) and a start: else the layout is not the one read here, and nothing is taken.
    pub(super) fn parsed(bytes: &[u8], me: u32, parent: u32) -> Option<Table> {
        let (entries, rest) = bytes.as_chunks::<SIZE>();
        if entries.is_empty() || !rest.is_empty() {
            return None;
        }
        let int = |entry: &[u8; SIZE], at: usize| {
            i32::from_ne_bytes(entry[at..at + 4].try_into().expect("four bytes"))
        };
        let table: Table = entries
            .iter()
            .filter_map(|entry| {
                let start = i64::from_ne_bytes(entry[START..START + 8].try_into().expect("eight"));
                Some((
                    u32::try_from(int(entry, PID)).ok()?,
                    (
                        u32::try_from(int(entry, PARENT)).unwrap_or(0),
                        u64::try_from(start).unwrap_or(0),
                    ),
                ))
            })
            .collect();
        match table.get(&me) {
            Some((its_parent, start)) if *its_parent == parent && *start > 0 => Some(table),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_kernels_fill_in_only_what_sysinfo_did_not_give() {
        let known = (7, 100);
        assert_eq!(
            filled(Some(3), 50, Some(&known)),
            (Some(3), 50),
            "sysinfo's kept"
        );
        assert_eq!(filled(None, 0, Some(&known)), (Some(7), 100), "both filled");
        assert_eq!(filled(None, 50, Some(&known)), (Some(7), 50));
        assert_eq!(filled(Some(3), 0, Some(&known)), (Some(3), 100));
        assert_eq!(
            filled(None, 0, Some(&(0, 100))),
            (None, 100),
            "pid 0: no parent"
        );
        assert_eq!(
            filled(None, 0, None),
            (None, 0),
            "not in the table: as sysinfo gave"
        );
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn the_kernels_table_is_read_whole_and_checked_by_this_process() {
        use std::time::{SystemTime, UNIX_EPOCH};
        let me = std::process::id();
        let table = read();
        let (parent, start) = table.get(&me).copied().expect("this process in it");
        assert_eq!(parent, std::os::unix::process::parent_id());
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("after 1970")
            .as_secs();
        assert!(
            start <= now && now - start < 3600,
            "started within the hour: {start}"
        );
        assert!(
            table.len() > 50,
            "every process, not only the person's: {}",
            table.len()
        );
        assert_eq!(
            table.get(&1).map(|(parent, _)| *parent),
            Some(0),
            "launchd, root's, has no parent"
        );
        // Not this layout (this process's parent wrong), or not whole entries: nothing taken.
        let mut bytes = vec![0_u8; macos::SIZE * 2];
        bytes[macos::PID..macos::PID + 4]
            .copy_from_slice(&i32::try_from(me).expect("a pid").to_ne_bytes());
        bytes[..8].copy_from_slice(&5_i64.to_ne_bytes());
        assert!(
            macos::parsed(&bytes, me, 99).is_none(),
            "its parent is not 99"
        );
        bytes[macos::PARENT..macos::PARENT + 4].copy_from_slice(&99_i32.to_ne_bytes());
        assert_eq!(
            macos::parsed(&bytes, me, 99).and_then(|t| t.get(&me).copied()),
            Some((99, 5))
        );
        // The same entry, which is taken whole, cut: a byte more, or none.
        assert!(macos::parsed(&bytes[..macos::SIZE], me, 99).is_some());
        assert!(macos::parsed(&bytes[..=macos::SIZE], me, 99).is_none());
        assert!(macos::parsed(&[], me, 99).is_none());
    }
}
