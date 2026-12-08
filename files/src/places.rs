//! The places: the home folder and the usual ones in it, the person's own, and the drives with
//! their free space.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

pub const PLACES_FILE: &str = "places.json";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum From {
    /// Home, desktop, documents, downloads.
    Usual,
    /// Added by the person.
    Theirs,
    Drive,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Place {
    pub name: String,
    pub path: PathBuf,
    pub from: From,
    /// A drive's free and whole space, in bytes.
    pub space: Option<(u64, u64)>,
}

/// The person's places, as kept.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Theirs {
    pub places: Vec<PathBuf>,
}

/// The home folder: `USERPROFILE` on Windows, `HOME` elsewhere (either when the other is not set).
pub fn home() -> PathBuf {
    let order: [&str; 2] = if cfg!(windows) {
        ["USERPROFILE", "HOME"]
    } else {
        ["HOME", "USERPROFILE"]
    };
    order
        .iter()
        .find_map(|name| std::env::var_os(name).filter(|value| !value.is_empty()))
        .map_or_else(|| PathBuf::from("/"), PathBuf::from)
}

/// Every place: the usual ones there, the person's, then the drives.
pub fn all(home: &Path, theirs: &Theirs, names: [&str; 4]) -> Vec<Place> {
    let [home_name, desktop, documents, downloads] = names;
    let mut places = vec![Place {
        name: home_name.to_owned(),
        path: home.to_path_buf(),
        from: From::Usual,
        space: None,
    }];
    for (name, folder) in [
        (desktop, "Desktop"),
        (documents, "Documents"),
        (downloads, "Downloads"),
    ] {
        let path = home.join(folder);
        if path.is_dir() {
            places.push(Place {
                name: name.to_owned(),
                path,
                from: From::Usual,
                space: None,
            });
        }
    }
    for path in &theirs.places {
        places.push(Place {
            name: path.file_name().map_or_else(
                || path.display().to_string(),
                |name| name.to_string_lossy().into_owned(),
            ),
            path: path.clone(),
            from: From::Theirs,
            space: None,
        });
    }
    places.extend(drives());
    places
}

/// The drives the system lists that a person keeps files on (not the system's own mounts).
fn drives() -> Vec<Place> {
    let Ok(disks) = sysinfo::Disks::new_with_refreshed_list() else {
        return Vec::new();
    };
    let mut drives: Vec<Place> = disks
        .iter()
        .filter(|disk| shown_mount(disk.mount_point()))
        .map(|disk| {
            let path = disk.mount_point().to_path_buf();
            Place {
                name: drive_name(&path, &disk.name().to_string_lossy(), cfg!(windows)),
                path,
                from: From::Drive,
                space: Some((disk.available_space(), disk.total_space())),
            }
        })
        .collect();
    drives.sort_by(|a, b| a.path.cmp(&b.path));
    drives.dedup_by(|a, b| a.path == b.path);
    drives
}

/// A drive's name: on Windows `C:` or `D: (Label)`; elsewhere the mount's last name (its whole
/// path when it has no label), or the mount itself (`/`). Never empty.
fn drive_name(path: &Path, label: &str, windows: bool) -> String {
    let shown = path.display().to_string();
    // `/` trimmed is nothing: the mount itself then.
    let bare = match shown.trim_end_matches(['\\', '/']) {
        "" => shown.clone(),
        bare => bare.to_owned(),
    };
    if label.is_empty() || windows && label == shown {
        bare
    } else if windows {
        format!("{bare} ({label})")
    } else {
        path.file_name()
            .map_or(bare, |name| name.to_string_lossy().into_owned())
    }
}

/// A mount a person keeps files on: every drive on Windows; `/`, `/Volumes/…`, `/media/…`,
/// `/mnt/…`, `/run/media/…` elsewhere.
fn shown_mount(path: &Path) -> bool {
    if cfg!(windows) {
        return true;
    }
    let text = path.to_string_lossy();
    text == "/"
        || ["/Volumes/", "/media/", "/mnt/", "/run/media/"]
            .iter()
            .any(|start| text.starts_with(start))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_drive_always_has_a_name() {
        assert_eq!(drive_name(Path::new("/"), "", false), "/");
        assert_eq!(drive_name(Path::new("/"), "Macintosh HD", false), "/");
        assert_eq!(
            drive_name(Path::new("/Volumes/Backup"), "", false),
            "/Volumes/Backup"
        );
        assert_eq!(
            drive_name(Path::new("/Volumes/Backup"), "Backup", false),
            "Backup"
        );
        assert_eq!(drive_name(Path::new("C:\\"), "", true), "C:");
        assert_eq!(drive_name(Path::new("C:\\"), "C:\\", true), "C:");
        assert_eq!(drive_name(Path::new("D:\\"), "Data", true), "D: (Data)");
    }

    #[test]
    fn the_usual_places_there_then_theirs_then_drives() {
        let home = tempfile::tempdir().expect("a home");
        std::fs::create_dir(home.path().join("Downloads")).expect("made");
        let theirs = Theirs {
            places: vec![PathBuf::from("/srv/projects/atlas")],
        };
        let places = all(
            home.path(),
            &theirs,
            ["Home", "Desktop", "Documents", "Downloads"],
        );
        let names: Vec<&str> = places
            .iter()
            .take(3)
            .map(|place| place.name.as_str())
            .collect();
        assert_eq!(
            names,
            ["Home", "Downloads", "atlas"],
            "only the usual ones there"
        );
        assert_eq!(places[2].from, From::Theirs);
        assert!(
            places
                .iter()
                .skip(3)
                .all(|place| place.from == From::Drive && place.space.is_some())
        );
        assert!(
            places.iter().any(|place| place.from == From::Drive),
            "this machine has a drive"
        );
    }
}
