//! The package managers: how each is found, asked what is out of date (in its own machine-readable
//! words where it has them), and told to upgrade. Design: `docs/design-updates.md` §2.
//!
//! Each manager's output is read by a pure function, tested with outputs shaped as the real
//! managers print them (made-up package names).

use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// A package manager the plugin knows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Manager {
    Winget,
    Scoop,
    Choco,
    Brew,
    Apt,
    Dnf,
    Npm,
    Cargo,
    Rustup,
}

/// Every manager, in the order the window lists them.
pub const ALL: [Manager; 9] = [
    Manager::Winget,
    Manager::Scoop,
    Manager::Choco,
    Manager::Brew,
    Manager::Apt,
    Manager::Dnf,
    Manager::Npm,
    Manager::Cargo,
    Manager::Rustup,
];

/// A package with a newer version.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Package {
    pub manager: Manager,
    /// What the manager knows it by (winget's id, brew's name).
    pub id: String,
    /// What a person reads (winget's name; else the id).
    pub name: String,
    /// Empty when the manager does not say (dnf).
    pub installed: String,
    pub available: String,
    /// winget's source, brew's cask mark, apt's suite.
    #[serde(default)]
    pub source: String,
}

impl Manager {
    pub fn name(self) -> &'static str {
        match self {
            Self::Winget => "winget",
            Self::Scoop => "scoop",
            Self::Choco => "choco",
            Self::Brew => "brew",
            Self::Apt => "apt",
            Self::Dnf => "dnf",
            Self::Npm => "npm",
            Self::Cargo => "cargo",
            Self::Rustup => "rustup",
        }
    }

    pub fn of_name(name: &str) -> Option<Self> {
        ALL.into_iter().find(|manager| manager.name() == name)
    }

    /// Whether it is looked for on this system.
    pub fn here(self) -> bool {
        match self {
            Self::Winget | Self::Scoop | Self::Choco => cfg!(windows),
            Self::Brew => cfg!(any(target_os = "macos", target_os = "linux")),
            Self::Apt | Self::Dnf => cfg!(target_os = "linux"),
            Self::Npm | Self::Cargo | Self::Rustup => true,
        }
    }

    /// Its program on PATH (`path` is PATH's folders), when it is there. scoop is a PowerShell
    /// script: it is asked through PowerShell, for its objects as JSON. cargo does not say what is
    /// newer by itself: cargo-update does, when it is installed.
    pub fn locate(self, path: &[PathBuf]) -> Option<PathBuf> {
        match self {
            Self::Scoop => {
                find(path, "scoop")?;
                find(path, "pwsh").or_else(|| find(path, "powershell"))
            }
            Self::Cargo => {
                find(path, "cargo-install-update")?;
                find(path, "cargo")
            }
            other => find(path, other.name()),
        }
    }

    /// The arguments it is asked what is out of date with.
    pub fn ask_args(self) -> &'static [&'static str] {
        match self {
            Self::Winget => &[
                "upgrade",
                "--accept-source-agreements",
                "--disable-interactivity",
            ],
            Self::Scoop => &[
                "-NoProfile",
                "-NonInteractive",
                "-Command",
                "@(scoop status 6>$null 3>$null) | ConvertTo-Json -Depth 3 -Compress",
            ],
            Self::Choco => &["outdated", "-r"],
            Self::Brew => &["outdated", "--json=v2"],
            Self::Apt => &["list", "--upgradable"],
            Self::Dnf => &["check-update", "-q"],
            Self::Npm => &["outdated", "-g", "--json"],
            Self::Cargo => &["install-update", "-l"],
            Self::Rustup => &["check"],
        }
    }
    /// The packages its output names, or why it cannot be read.
    pub fn read(self, out: &str) -> Result<Vec<Package>, String> {
        match self {
            Self::Winget => Ok(winget(out)),
            Self::Scoop => scoop(out),
            Self::Choco => Ok(choco(out)),
            Self::Brew => brew(out),
            Self::Apt => Ok(apt(out)),
            Self::Dnf => Ok(dnf(out)),
            Self::Npm => npm(out),
            Self::Cargo => Ok(cargo(out)),
            Self::Rustup => Ok(rustup(out)),
        }
    }

    /// The command that upgrades `package`, as a tab runs it.
    pub fn upgrade(self, package: &Package) -> Vec<String> {
        let id = package.id.as_str();
        let words: Vec<&str> = match self {
            Self::Winget => vec!["winget", "upgrade", "--id", id, "--exact"],
            Self::Scoop => vec!["scoop", "update", id],
            Self::Choco => vec!["choco", "upgrade", id, "-y"],
            Self::Brew if package.source == "cask" => vec!["brew", "upgrade", "--cask", id],
            Self::Brew => vec!["brew", "upgrade", id],
            Self::Apt => vec!["sudo", "apt", "install", "--only-upgrade", id],
            Self::Dnf => vec!["sudo", "dnf", "upgrade", id],
            Self::Npm => {
                return vec![
                    "npm".into(),
                    "install".into(),
                    "-g".into(),
                    format!("{id}@latest"),
                ];
            }
            Self::Cargo => vec!["cargo", "install-update", id],
            Self::Rustup if id == "rustup" => vec!["rustup", "self", "update"],
            Self::Rustup => vec!["rustup", "update", id],
        };
        words.into_iter().map(str::to_owned).collect()
    }

    /// The command that upgrades everything it has newer (npm: the packages named).
    pub fn upgrade_all(self, packages: &[&Package]) -> Vec<String> {
        let words: &[&str] = match self {
            Self::Winget => &["winget", "upgrade", "--all"],
            Self::Scoop => &["scoop", "update", "*"],
            Self::Choco => &["choco", "upgrade", "all", "-y"],
            Self::Brew => &["brew", "upgrade"],
            Self::Apt => &["sudo", "apt", "upgrade"],
            Self::Dnf => &["sudo", "dnf", "upgrade"],
            Self::Npm => {
                let mut words = vec!["npm".to_owned(), "install".to_owned(), "-g".to_owned()];
                words.extend(
                    packages
                        .iter()
                        .map(|package| format!("{}@latest", package.id)),
                );
                return words;
            }
            Self::Cargo => &["cargo", "install-update", "-a"],
            Self::Rustup => &["rustup", "update"],
        };
        words.iter().map(|word| (*word).to_owned()).collect()
    }
}

/// `name` in PATH's folders: the program itself, or on Windows a `.exe`, `.cmd` or `.bat` of it
/// (npm and scoop are scripts there).
pub fn find(path: &[PathBuf], name: &str) -> Option<PathBuf> {
    let endings: &[&str] = if cfg!(windows) {
        &[".exe", ".cmd", ".bat"]
    } else {
        &[""]
    };
    path.iter().find_map(|folder| {
        endings
            .iter()
            .map(|ending| folder.join(format!("{name}{ending}")))
            .find(|file| file.is_file())
    })
}

/// Whether an id is one the manager could have given: no blank, no leading `-` (it would be read
/// as an option in the upgrade command), no shell-special characters.
pub fn is_plain_id(id: &str) -> bool {
    !id.is_empty()
        && !id.starts_with('-')
        && id.chars().all(|c| {
            c.is_alphanumeric() || matches!(c, '.' | '_' | '-' | '+' | '@' | '/' | ':' | '~')
        })
}

/// How big a step from `installed` to `available` is, when both are numbers with dots: the first
/// number that differs says major, minor or patch.
pub fn jump(installed: &str, available: &str) -> Option<&'static str> {
    let numbers = |version: &str| -> Option<Vec<u64>> {
        let version = version.trim().trim_start_matches(['v', 'V']);
        let core = version.split(['-', '+', ' ', '(']).next()?;
        core.split('.').map(|part| part.parse().ok()).collect()
    };
    let (from, to) = (numbers(installed)?, numbers(available)?);
    let at = from.iter().zip(&to).position(|(a, b)| a != b)?;
    Some(match at {
        0 => "major",
        1 => "minor",
        _ => "patch",
    })
}

/// `winget upgrade`'s table, in whatever language it speaks: a row has columns parted by two or
/// more blanks; read from the right (source, available, version, id), the rest is the name. Its
/// words in the user's language and names in wide characters move the columns, so their places
/// are not used.
fn winget(out: &str) -> Vec<Package> {
    let mut packages = Vec::new();
    let mut in_table = false;
    for line in out.lines() {
        let line = line.trim_end();
        // The line of dashes under a header begins a table.
        if line.len() > 10 && line.chars().all(|c| c == '-' || c == '─') {
            in_table = true;
            continue;
        }
        if !in_table {
            continue;
        }
        // A sentence (the count, a hint) has single blanks; it ends the table.
        if !line.contains("  ") {
            in_table = false;
            continue;
        }
        let mut words: Vec<&str> = line.split_whitespace().collect();
        if words.len() < 5 {
            continue;
        }
        let source = words.pop().unwrap_or_default();
        let available = words.pop().unwrap_or_default();
        let mut installed = words.pop().unwrap_or_default().to_owned();
        // `< 1.2` or `> 1.2`: winget's way of saying "older than" or "newer than".
        if matches!(words.last(), Some(&("<" | ">"))) {
            installed = format!("{} {installed}", words.pop().unwrap_or_default());
        }
        let Some(id) = words.pop() else { continue };
        if !is_plain_id(id) {
            continue;
        }
        packages.push(Package {
            manager: Manager::Winget,
            id: id.to_owned(),
            name: words.join(" ").trim_end_matches('…').to_owned(),
            installed,
            available: available.to_owned(),
            source: source.to_owned(),
        });
    }
    packages
}

/// `scoop status` as JSON (one object, or a list of them); apps with no newer version (failed
/// installs, held ones) are left out.
fn scoop(out: &str) -> Result<Vec<Package>, String> {
    let out = out.trim();
    if out.is_empty() {
        return Ok(Vec::new());
    }
    let value: Value = serde_json::from_str(out).map_err(|error| format!("not JSON: {error}"))?;
    let items = match value {
        Value::Array(items) => items,
        object @ Value::Object(_) => vec![object],
        _ => return Err("not a list of apps".to_owned()),
    };
    let text = |item: &Value, keys: &[&str]| {
        keys.iter()
            .find_map(|key| item.get(*key).and_then(Value::as_str))
            .unwrap_or_default()
            .trim()
            .to_owned()
    };
    Ok(items
        .iter()
        .filter_map(|item| {
            let id = text(item, &["Name"]);
            let available = text(item, &["Latest Version", "Latest"]);
            (is_plain_id(&id) && !available.is_empty()).then(|| Package {
                manager: Manager::Scoop,
                name: id.clone(),
                id,
                installed: text(item, &["Installed Version", "Installed"]),
                available,
                source: String::new(),
            })
        })
        .collect())
}

/// `choco outdated -r`: `name|installed|available|pinned`; pinned ones are left out.
fn choco(out: &str) -> Vec<Package> {
    out.lines()
        .filter_map(|line| {
            let parts: Vec<&str> = line.trim().split('|').collect();
            let [id, installed, available, pinned] = parts.as_slice() else {
                return None;
            };
            (is_plain_id(id) && !pinned.eq_ignore_ascii_case("true")).then(|| Package {
                manager: Manager::Choco,
                id: (*id).to_owned(),
                name: (*id).to_owned(),
                installed: (*installed).to_owned(),
                available: (*available).to_owned(),
                source: String::new(),
            })
        })
        .collect()
}

/// `brew outdated --json=v2`: formulae and casks; pinned formulae are left out.
fn brew(out: &str) -> Result<Vec<Package>, String> {
    let value: Value =
        serde_json::from_str(out.trim()).map_err(|error| format!("not JSON: {error}"))?;
    let mut packages = Vec::new();
    for (key, source) in [("formulae", ""), ("casks", "cask")] {
        for item in value
            .get(key)
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            if item.get("pinned").and_then(Value::as_bool) == Some(true) {
                continue;
            }
            let id = item.get("name").and_then(Value::as_str).unwrap_or_default();
            if !is_plain_id(id) {
                continue;
            }
            let installed = item
                .get("installed_versions")
                .and_then(Value::as_array)
                .and_then(|versions| versions.last())
                .and_then(Value::as_str)
                .unwrap_or_default();
            packages.push(Package {
                manager: Manager::Brew,
                id: id.to_owned(),
                name: id.to_owned(),
                installed: installed.to_owned(),
                available: item
                    .get("current_version")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned(),
                source: source.to_owned(),
            });
        }
    }
    Ok(packages)
}

/// `apt list --upgradable`: `name/suite version arch [upgradable from: installed]`.
fn apt(out: &str) -> Vec<Package> {
    out.lines()
        .filter_map(|line| {
            let (head, rest) = line.split_once(' ')?;
            let (id, suite) = head.split_once('/')?;
            let available = rest.split_whitespace().next()?;
            let installed = rest
                .split_once("from: ")
                .map(|(_, from)| from.trim_end_matches(']').trim())?;
            is_plain_id(id).then(|| Package {
                manager: Manager::Apt,
                id: id.to_owned(),
                name: id.to_owned(),
                installed: installed.to_owned(),
                available: available.to_owned(),
                source: suite.to_owned(),
            })
        })
        .collect()
}

/// `dnf check-update -q`: `name.arch  version  repository`, until the obsoleted ones; dnf does
/// not say the version installed.
fn dnf(out: &str) -> Vec<Package> {
    let mut packages = Vec::new();
    for line in out.lines() {
        if line.starts_with("Obsoleting") {
            break;
        }
        let words: Vec<&str> = line.split_whitespace().collect();
        let [full, available, repository] = words.as_slice() else {
            continue;
        };
        let Some((id, _arch)) = full.rsplit_once('.') else {
            continue;
        };
        if is_plain_id(id) {
            packages.push(Package {
                manager: Manager::Dnf,
                id: id.to_owned(),
                name: id.to_owned(),
                installed: String::new(),
                available: (*available).to_owned(),
                source: (*repository).to_owned(),
            });
        }
    }
    packages
}

/// `npm outdated -g --json`: by name, `current` and `latest`.
fn npm(out: &str) -> Result<Vec<Package>, String> {
    let out = out.trim();
    if out.is_empty() {
        return Ok(Vec::new());
    }
    let value: Value = serde_json::from_str(out).map_err(|error| format!("not JSON: {error}"))?;
    let object = value.as_object().ok_or("not an object of packages")?;
    // npm says its own failure as JSON too: {"error": {"code", "summary"}}.
    if let Some(error) = object.get("error").filter(|error| error.is_object()) {
        let said = error
            .get("summary")
            .and_then(Value::as_str)
            .unwrap_or("npm failed");
        return Err(said.to_owned());
    }
    let text = |item: &Value, key: &str| {
        item.get(key)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned()
    };
    Ok(object
        .iter()
        .filter(|(id, _)| is_plain_id(id))
        .map(|(id, item)| Package {
            manager: Manager::Npm,
            id: id.clone(),
            name: id.clone(),
            installed: text(item, "current"),
            available: text(item, "latest"),
            source: String::new(),
        })
        .filter(|package| !package.available.is_empty() && package.available != package.installed)
        .collect())
}

/// `cargo install-update -l`: `name  vINSTALLED  vLATEST  Yes|No`.
fn cargo(out: &str) -> Vec<Package> {
    out.lines()
        .filter_map(|line| {
            let words: Vec<&str> = line.split_whitespace().collect();
            let [id, installed, available, needs] = words.as_slice() else {
                return None;
            };
            (*needs == "Yes" && is_plain_id(id)).then(|| Package {
                manager: Manager::Cargo,
                id: (*id).to_owned(),
                name: (*id).to_owned(),
                installed: installed.trim_start_matches('v').to_owned(),
                available: available.trim_start_matches('v').to_owned(),
                source: String::new(),
            })
        })
        .collect()
}

/// `rustup check`: `TOOLCHAIN - Update available : 1.99.0 (…) -> 1.100.1 (…)` and the same of
/// rustup itself; up-to-date lines are left out.
fn rustup(out: &str) -> Vec<Package> {
    out.lines()
        .filter_map(|line| {
            let (id, rest) = line.split_once(" - ")?;
            let (_, versions) = rest.split_once(" : ")?;
            let (from, to) = versions.split_once(" -> ")?;
            let first = |text: &str| {
                text.split_whitespace()
                    .next()
                    .unwrap_or_default()
                    .to_owned()
            };
            let id = id.trim();
            is_plain_id(id).then(|| Package {
                manager: Manager::Rustup,
                id: id.to_owned(),
                name: id.to_owned(),
                installed: first(from),
                available: first(to),
                source: String::new(),
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids(packages: &[Package]) -> Vec<(&str, &str, &str, &str)> {
        packages
            .iter()
            .map(|package| {
                (
                    package.id.as_str(),
                    package.name.as_str(),
                    package.installed.as_str(),
                    package.available.as_str(),
                )
            })
            .collect()
    }

    #[test]
    fn winget_s_table_is_read_from_the_right_in_any_language() {
        // As winget 1.12 prints it in Chinese: wide names, a `<` version, the count and a hint.
        let out = "\u{feff}名称                         ID                     版本        可用      源\n\
            -----------------------------------------------------------------------------------\n\
            Demo Archiver 1.0 (x64)      Demo.Archiver          1.0         1.2       winget\n\
            示例 输入法                  Example.InputMethod    < 2.1       2.3.1     winget\n\
            Long Name That Was Cut Sh…   Example.LongName       3.0.0.1     3.1       msstore\n\
            3 升级可用。\n\
            1 程序包的版本号无法确定。使用 --include-unknown 查看所有结果。\n";
        assert_eq!(
            ids(&winget(out)),
            [
                ("Demo.Archiver", "Demo Archiver 1.0 (x64)", "1.0", "1.2"),
                ("Example.InputMethod", "示例 输入法", "< 2.1", "2.3.1"),
                (
                    "Example.LongName",
                    "Long Name That Was Cut Sh",
                    "3.0.0.1",
                    "3.1"
                ),
            ]
        );
        // English, with a second table of packages that need --id, after a sentence.
        let english = "Name      Id            Version Available Source\n\
            --------------------------------------------------\n\
            Demo App  Demo.App      1.0     2.0       winget\n\
            1 upgrades available.\n\
            The following packages have an upgrade available, but require explicit targeting for upgrade:\n\
            Name      Id            Version Available Source\n\
            --------------------------------------------------\n\
            Pinned X  Demo.PinnedX  4.0     4.1       winget\n";
        assert_eq!(winget(english).len(), 2);
        assert_eq!(
            winget("No installed package found matching input criteria.\n"),
            []
        );
    }

    #[test]
    fn scoop_npm_choco_brew_apt_dnf_cargo_rustup_are_read() {
        let scoop_out = r#"[{"Name":"demo-a","Installed Version":"1.0","Latest Version":"1.1","Missing Dependencies":"","Info":""},
                            {"Name":"demo-broken","Installed Version":"","Latest Version":"","Missing Dependencies":"","Info":"Install failed"}]"#;
        assert_eq!(
            ids(&scoop(scoop_out).expect("read")),
            [("demo-a", "demo-a", "1.0", "1.1")]
        );
        // One app: PowerShell 5 gives an object, not a list.
        assert_eq!(
            scoop(r#"{"Name":"demo-b","Installed Version":"2","Latest Version":"3"}"#)
                .expect("read")
                .len(),
            1
        );
        assert_eq!(scoop("").expect("nothing"), []);
        assert_eq!(
            npm(
                r#"{"error":{"code":"ENOTFOUND","summary":"getaddrinfo ENOTFOUND registry.npmjs.org"}}"#
            ),
            Err("getaddrinfo ENOTFOUND registry.npmjs.org".to_owned())
        );
        assert!(scoop("WARN not json").is_err());

        let npm_out = r#"{"@demo/cli":{"current":"0.1.0","wanted":"0.2.0","latest":"0.2.0","dependent":"global"}}"#;
        assert_eq!(
            ids(&npm(npm_out).expect("read")),
            [("@demo/cli", "@demo/cli", "0.1.0", "0.2.0")]
        );

        assert_eq!(
            ids(&choco(
                "demo|1.0|1.1|false\npinned-demo|1.0|2.0|true\nChocolatey v2.4.0\n"
            )),
            [("demo", "demo", "1.0", "1.1")]
        );

        let brew_out = r#"{"formulae":[{"name":"demo","installed_versions":["1.0"],"current_version":"1.1","pinned":false},
                                       {"name":"held","installed_versions":["1"],"current_version":"2","pinned":true}],
                           "casks":[{"name":"demo-app","installed_versions":["3"],"current_version":"4"}]}"#;
        let brewed = brew(brew_out).expect("read");
        assert_eq!(
            ids(&brewed),
            [
                ("demo", "demo", "1.0", "1.1"),
                ("demo-app", "demo-app", "3", "4")
            ]
        );
        assert_eq!(
            Manager::Brew.upgrade(&brewed[1]),
            ["brew", "upgrade", "--cask", "demo-app"]
        );

        let apt_out =
            "Listing... Done\ndemo-lib/noble-updates 2.0-1ubuntu1 amd64 [upgradable from: 1.9-1]\n";
        assert_eq!(
            ids(&apt(apt_out)),
            [("demo-lib", "demo-lib", "1.9-1", "2.0-1ubuntu1")]
        );

        let dnf_out =
            "\ndemo.x86_64   2.0-1.fc41   updates\nObsoleting Packages\nold.noarch 1 updates\n";
        assert_eq!(ids(&dnf(dnf_out)), [("demo", "demo", "", "2.0-1.fc41")]);

        let cargo_out = "Package       Installed  Latest   Needs update\ndemo-tool     v1.0.0     v1.1.0   Yes\nfine-tool     v2.0.0     v2.0.0   No\n";
        assert_eq!(
            ids(&cargo(cargo_out)),
            [("demo-tool", "demo-tool", "1.0.0", "1.1.0")]
        );

        let rustup_out = "stable-x86_64-pc-windows-msvc - Update available : 1.99.0 (abc 2026-10-01) -> 1.100.1 (def 2026-11-25)\n\
                          nightly-x86_64-pc-windows-msvc - up to date : 1.101.0-nightly\nrustup - Update available : 1.28.0 -> 1.29.3\n";
        let rusted = rustup(rustup_out);
        assert_eq!(
            ids(&rusted),
            [
                (
                    "stable-x86_64-pc-windows-msvc",
                    "stable-x86_64-pc-windows-msvc",
                    "1.99.0",
                    "1.100.1"
                ),
                ("rustup", "rustup", "1.28.0", "1.29.3"),
            ]
        );
        assert_eq!(
            Manager::Rustup.upgrade(&rusted[1]),
            ["rustup", "self", "update"]
        );
    }

    #[test]
    fn a_jump_is_major_minor_or_patch_when_both_are_numbers() {
        assert_eq!(jump("1.2.3", "2.0.0"), Some("major"));
        assert_eq!(jump("1.2.3", "1.3.0"), Some("minor"));
        assert_eq!(jump("2.36.14.0", "2.36.15"), Some("patch"));
        assert_eq!(jump("v1.0", "v1.0.1"), None, "the same as far as both go");
        assert_eq!(jump("< 2.1", "2.3"), None);
        assert_eq!(jump("2.0-1ubuntu1", "3.0-1"), Some("major"));
    }

    #[test]
    fn ids_that_would_be_options_or_shell_words_are_not_taken() {
        for good in [
            "7zip.7zip",
            "@demo/cli",
            "stable-x86_64-pc-windows-msvc",
            "libc++",
        ] {
            assert!(is_plain_id(good), "{good}");
        }
        for bad in ["", "-rf", "a b", "x;y", "$(z)", "a|b"] {
            assert!(!is_plain_id(bad), "{bad}");
        }
    }

    #[test]
    fn upgrades_name_the_package_and_all_of_a_manager() {
        let package = |manager, id: &str| Package {
            manager,
            id: id.into(),
            name: id.into(),
            installed: "1".into(),
            available: "2".into(),
            source: String::new(),
        };
        assert_eq!(
            Manager::Winget.upgrade(&package(Manager::Winget, "Demo.App")),
            ["winget", "upgrade", "--id", "Demo.App", "--exact"]
        );
        assert_eq!(
            Manager::Npm.upgrade(&package(Manager::Npm, "@demo/cli")),
            ["npm", "install", "-g", "@demo/cli@latest"]
        );
        let (a, b) = (package(Manager::Npm, "a"), package(Manager::Npm, "b"));
        assert_eq!(
            Manager::Npm.upgrade_all(&[&a, &b]),
            ["npm", "install", "-g", "a@latest", "b@latest"]
        );
        assert_eq!(Manager::Apt.upgrade_all(&[]), ["sudo", "apt", "upgrade"]);
    }
}
