//! Release chores for this repository's plugins. The release workflow runs them; they also run by
//! hand:
//!
//! - `cargo xtask check --tag feishu-v0.2.1`: the tag names a plugin of this workspace, its version
//!   is the one in the plugin's Cargo.toml, and the plugin has release notes for it
//!   (`feishu/docs/release-0.2.1.md`).
//! - `cargo xtask catalog --tag feishu-v0.2.1 --dist DIR [--out plugins.json]`: the same checks,
//!   then writes `DIR/SHA256SUMS.txt` for the programs in DIR and puts the plugin's entry into
//!   plugins.json, UnifyTerm's plugin source (its docs/plan-plugins.md, "插件源").
//!
//! A plugin is a workspace package with `[package.metadata.ut-plugin]` (name, title, description,
//! needs). Its programs in DIR are named `<bin>-<version>-<target triple>[.exe]`.

use std::cmp::Ordering;
use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};

/// The version of plugins.json that UnifyTerm reads.
const FORMAT: u32 = 1;
const SUMS: &str = "SHA256SUMS.txt";
const CATALOG: &str = "plugins.json";
/// Target triples, and UnifyTerm's key for each: `<std::env::consts::OS>-<ARCH>`.
const TARGETS: [(&str, &str); 7] = [
    ("x86_64-pc-windows-msvc", "windows-x86_64"),
    ("aarch64-pc-windows-msvc", "windows-aarch64"),
    ("aarch64-apple-darwin", "macos-aarch64"),
    ("x86_64-apple-darwin", "macos-x86_64"),
    ("x86_64-unknown-linux-musl", "linux-x86_64"),
    ("x86_64-unknown-linux-gnu", "linux-x86_64"),
    ("aarch64-unknown-linux-musl", "linux-aarch64"),
];
const USAGE: &str = "usage: cargo xtask check --tag NAME-vVERSION\n       \
                     cargo xtask catalog --tag NAME-vVERSION --dist DIR [--out plugins.json]";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Catalog {
    format: u32,
    plugins: Vec<Entry>,
    /// Fields this does not know, kept as they are.
    #[serde(flatten)]
    rest: BTreeMap<String, Value>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Entry {
    name: String,
    title: String,
    description: String,
    version: String,
    homepage: String,
    needs: Vec<String>,
    builds: BTreeMap<String, Build>,
    /// Fields this does not know (another plugin's entry, written by hand), kept as they are.
    #[serde(flatten)]
    rest: BTreeMap<String, Value>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Build {
    url: String,
    sha256: String,
}

/// A plugin of this workspace, as `cargo metadata` tells it.
#[derive(Debug, Clone, PartialEq)]
struct Plugin {
    name: String,
    title: String,
    description: String,
    needs: Vec<String>,
    version: String,
    package: String,
    bin: String,
    repository: String,
    /// The plugin's folder, from the workspace root, with `/`.
    folder: String,
}

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let Some((command, rest)) = args.split_first() else {
        bail!("{USAGE}");
    };
    let allowed: &[&str] = match command.as_str() {
        "check" => &["tag"],
        "catalog" => &["tag", "dist", "out"],
        _ => bail!("{USAGE}"),
    };
    let options = options(rest, allowed)?;
    let tag = options.get("tag").context(USAGE)?;
    let (name, version) = split_tag(tag)?;
    let metadata = metadata()?;
    let root = PathBuf::from(
        metadata["workspace_root"]
            .as_str()
            .context("cargo metadata gave no workspace_root")?,
    );
    let plugin = plugin_named(&metadata, name)?;
    check(&plugin, version, &root)?;
    match command.as_str() {
        "check" => {
            // As `name=value` lines, for the workflow's $GITHUB_OUTPUT.
            println!("plugin={}", plugin.name);
            println!("version={}", plugin.version);
            println!("package={}", plugin.package);
            println!("bin={}", plugin.bin);
            println!("notes={}", notes_path(&plugin));
            Ok(())
        }
        "catalog" => {
            let dist = PathBuf::from(options.get("dist").context(USAGE)?);
            let out = options
                .get("out")
                .map_or_else(|| root.join(CATALOG), PathBuf::from);
            let (builds, sums) = builds(&plugin, tag, &dist)?;
            let old = match std::fs::read_to_string(&out) {
                Ok(text) => Some(
                    serde_json::from_str(&text)
                        .with_context(|| format!("{} is no plugin catalog", out.display()))?,
                ),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
                Err(error) => return Err(error).context(format!("reading {}", out.display())),
            };
            let catalog = merge(old, entry(&plugin, builds))?;
            std::fs::write(dist.join(SUMS), sums)?;
            let mut text = serde_json::to_string_pretty(&catalog)?;
            text.push('\n');
            std::fs::write(&out, text).with_context(|| format!("writing {}", out.display()))?;
            println!(
                "{}: {} {} written",
                out.display(),
                plugin.name,
                plugin.version
            );
            Ok(())
        }
        _ => bail!("{USAGE}"),
    }
}

/// `--name value` pairs, each name one of `allowed`.
fn options(args: &[String], allowed: &[&str]) -> Result<BTreeMap<String, String>> {
    let mut found = BTreeMap::new();
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        let Some(name) = arg.strip_prefix("--").filter(|name| allowed.contains(name)) else {
            bail!("{arg}: not an option here\n{USAGE}");
        };
        let value = args
            .next()
            .with_context(|| format!("--{name} needs a value"))?;
        ensure!(
            found.insert(name.to_owned(), value.clone()).is_none(),
            "--{name} given twice"
        );
    }
    Ok(found)
}

/// `feishu-v0.2.1` gives ("feishu", "0.2.1").
fn split_tag(tag: &str) -> Result<(&str, &str)> {
    let (name, version) = tag
        .rsplit_once("-v")
        .with_context(|| format!("{tag}: a release tag is NAME-vVERSION"))?;
    ensure!(
        !name.is_empty()
            && name
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-'),
        "{tag}: the plugin's name is lowercase letters, digits and -"
    );
    numbers(version).with_context(|| format!("{tag}: the version is numbers and dots"))?;
    Ok((name, version))
}

/// `0.2.1` gives [0, 2, 1].
fn numbers(version: &str) -> Result<Vec<u64>> {
    version
        .split('.')
        .map(|part| {
            part.parse::<u64>()
                .with_context(|| format!("{version}: {part:?} is no number"))
        })
        .collect()
}

fn metadata() -> Result<Value> {
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".to_owned());
    let output = Command::new(cargo)
        .args(["metadata", "--format-version", "1", "--no-deps", "--locked"])
        .output()
        .context("running cargo metadata")?;
    ensure!(
        output.status.success(),
        "cargo metadata failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    Ok(serde_json::from_slice(&output.stdout)?)
}

fn plugin_named(metadata: &Value, name: &str) -> Result<Plugin> {
    let root = metadata["workspace_root"]
        .as_str()
        .context("cargo metadata gave no workspace_root")?;
    let packages = metadata["packages"]
        .as_array()
        .context("cargo metadata gave no packages")?;
    let package = packages
        .iter()
        .find(|package| package["metadata"]["ut-plugin"]["name"] == name)
        .with_context(|| format!("no package has [package.metadata.ut-plugin] name = {name:?}"))?;
    let text = |value: &Value, what: &str| -> Result<String> {
        value
            .as_str()
            .filter(|text| !text.is_empty())
            .map(str::to_owned)
            .with_context(|| format!("{name}: {what} is missing"))
    };
    let wanted = &package["metadata"]["ut-plugin"];
    let bins: Vec<&Value> = package["targets"]
        .as_array()
        .context("cargo metadata gave no targets")?
        .iter()
        .filter(|target| {
            target["kind"]
                .as_array()
                .is_some_and(|kinds| kinds.iter().any(|kind| kind == "bin"))
        })
        .collect();
    let [bin] = bins.as_slice() else {
        bail!("{name}: the package has {} programs, not 1", bins.len());
    };
    let manifest = PathBuf::from(text(&package["manifest_path"], "manifest_path")?);
    let folder = manifest
        .parent()
        .and_then(|folder| folder.strip_prefix(root).ok())
        .with_context(|| format!("{name}: the package is outside the workspace"))?
        .components()
        .map(|part| part.as_os_str().to_string_lossy())
        .collect::<Vec<_>>()
        .join("/");
    ensure!(
        !folder.is_empty(),
        "{name}: the package is the workspace root"
    );
    Ok(Plugin {
        name: name.to_owned(),
        title: text(&wanted["title"], "metadata.ut-plugin.title")?,
        description: text(&wanted["description"], "metadata.ut-plugin.description")?,
        needs: wanted["needs"]
            .as_array()
            .map(|needs| {
                needs
                    .iter()
                    .map(|need| text(need, "a need"))
                    .collect::<Result<_>>()
            })
            .transpose()?
            .unwrap_or_default(),
        version: text(&package["version"], "version")?,
        package: text(&package["name"], "the package's name")?,
        bin: text(&bin["name"], "the program's name")?,
        repository: text(&package["repository"], "repository")?
            .trim_end_matches('/')
            .to_owned(),
        folder,
    })
}

/// The tag's version is the plugin's, and the plugin has release notes for it.
fn check(plugin: &Plugin, version: &str, root: &Path) -> Result<()> {
    ensure!(
        plugin.version == version,
        "the tag says {} {version}, but its Cargo.toml says {}",
        plugin.name,
        plugin.version
    );
    let notes = root.join(notes_path(plugin));
    ensure!(
        notes.is_file(),
        "{} {version} has no release notes: write {}",
        plugin.name,
        notes.display()
    );
    Ok(())
}

/// Where a version's release notes are, from the workspace root.
fn notes_path(plugin: &Plugin) -> String {
    format!("{}/docs/release-{}.md", plugin.folder, plugin.version)
}

/// The programs in `dist`, by UnifyTerm's key, and the text of SHA256SUMS.txt for them.
fn builds(plugin: &Plugin, tag: &str, dist: &Path) -> Result<(BTreeMap<String, Build>, String)> {
    let prefix = format!("{}-{}-", plugin.bin, plugin.version);
    let mut files: Vec<String> = std::fs::read_dir(dist)
        .with_context(|| format!("reading {}", dist.display()))?
        .map(|entry| Ok(entry?.file_name().to_string_lossy().into_owned()))
        .collect::<Result<_>>()?;
    files.retain(|file| file != SUMS);
    files.sort();
    let mut builds = BTreeMap::new();
    let mut sums = String::new();
    for file in files {
        let triple = file
            .strip_prefix(&prefix)
            .map(|rest| rest.strip_suffix(".exe").unwrap_or(rest))
            .with_context(|| format!("{file}: not {prefix}<target>"))?;
        let key = TARGETS
            .iter()
            .find(|(known, _)| *known == triple)
            .map(|(_, key)| *key)
            .with_context(|| format!("{file}: {triple} is no target UnifyTerm knows"))?;
        let bytes = std::fs::read(dist.join(&file))?;
        let sha256: String = Sha256::digest(&bytes)
            .iter()
            .fold(String::new(), |mut hex, byte| {
                let _ = write!(hex, "{byte:02x}");
                hex
            });
        writeln!(sums, "{sha256}  {file}")?;
        let build = Build {
            url: format!("{}/releases/download/{tag}/{file}", plugin.repository),
            sha256,
        };
        ensure!(
            builds.insert(key.to_owned(), build).is_none(),
            "two programs for {key}"
        );
    }
    ensure!(!builds.is_empty(), "{}: no programs", dist.display());
    Ok((builds, sums))
}

fn entry(plugin: &Plugin, builds: BTreeMap<String, Build>) -> Entry {
    Entry {
        name: plugin.name.clone(),
        title: plugin.title.clone(),
        description: plugin.description.clone(),
        version: plugin.version.clone(),
        homepage: format!("{}/tree/main/{}", plugin.repository, plugin.folder),
        needs: plugin.needs.clone(),
        builds,
        rest: BTreeMap::new(),
    }
}

/// The catalog with `entry` in place of the plugin's old one; plugins in name order.
/// A catalog that holds a newer version of the plugin is left as it is (an error).
fn merge(old: Option<Catalog>, entry: Entry) -> Result<Catalog> {
    let mut catalog = old.unwrap_or(Catalog {
        format: FORMAT,
        plugins: Vec::new(),
        rest: BTreeMap::new(),
    });
    ensure!(
        catalog.format == FORMAT,
        "plugins.json is format {}, this writes {FORMAT}",
        catalog.format
    );
    if let Some(kept) = catalog.plugins.iter().find(|kept| kept.name == entry.name)
        && numbers(&kept.version)?.cmp(&numbers(&entry.version)?) == Ordering::Greater
    {
        bail!(
            "plugins.json has {} {}, newer than {}",
            entry.name,
            kept.version,
            entry.version
        );
    }
    catalog.plugins.retain(|kept| kept.name != entry.name);
    catalog.plugins.push(entry);
    catalog.plugins.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(catalog)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn plugin() -> Plugin {
        Plugin {
            name: "feishu".into(),
            title: "Feishu".into(),
            description: "Feishu chats".into(),
            needs: vec!["lark-cli".into()],
            version: "0.2.1".into(),
            package: "unifyterm-feishu".into(),
            bin: "unifyterm-feishu".into(),
            repository: "https://github.com/newdee/ut-plugins".into(),
            folder: "feishu".into(),
        }
    }

    fn entry_of(name: &str, version: &str) -> Entry {
        Entry {
            name: name.into(),
            title: name.into(),
            description: String::new(),
            version: version.into(),
            homepage: String::new(),
            needs: Vec::new(),
            builds: BTreeMap::new(),
            rest: BTreeMap::new(),
        }
    }

    fn catalog_of(format: u32, plugins: Vec<Entry>) -> Catalog {
        Catalog {
            format,
            plugins,
            rest: BTreeMap::new(),
        }
    }

    #[test]
    fn a_tag_gives_the_plugin_and_its_version() {
        assert_eq!(
            split_tag("feishu-v0.2.1").expect("works"),
            ("feishu", "0.2.1")
        );
        assert_eq!(
            split_tag("mail-box-v1.0").expect("works"),
            ("mail-box", "1.0")
        );
        for bad in [
            "feishu",
            "v0.2.1",
            "-v1",
            "Feishu-v1",
            "feishu-v",
            "feishu-v1.x",
            "feishu-v1..2",
        ] {
            assert!(split_tag(bad).is_err(), "{bad} taken");
        }
    }

    #[test]
    fn options_are_pairs() {
        let args: Vec<String> = ["--tag", "a-v1", "--dist", "d"].map(String::from).to_vec();
        let allowed = ["tag", "dist", "out"];
        let found = options(&args, &allowed).expect("works");
        assert_eq!(found["tag"], "a-v1");
        assert_eq!(found["dist"], "d");
        for bad in [
            &["tag", "a"][..],
            &["--tag"],
            &["--tag", "a", "--tag", "b"],
            &["--outt", "x"],
        ] {
            let bad: Vec<String> = bad.iter().map(|&s| s.to_owned()).collect();
            assert!(options(&bad, &allowed).is_err(), "{bad:?} taken");
        }
        let dist: Vec<String> = ["--dist", "d"].map(String::from).to_vec();
        assert!(options(&dist, &["tag"]).is_err(), "--dist taken by check");
    }

    #[test]
    fn the_plugin_comes_from_cargo_metadata() {
        let metadata = json!({
            "workspace_root": "/w",
            "packages": [
                {"name": "xtask", "metadata": null, "targets": []},
                {
                    "name": "unifyterm-feishu", "version": "0.2.1",
                    "repository": "https://github.com/newdee/ut-plugins/",
                    "manifest_path": "/w/feishu/Cargo.toml",
                    "metadata": {"ut-plugin": {
                        "name": "feishu", "title": "Feishu", "description": "Feishu chats",
                        "needs": ["lark-cli"]
                    }},
                    "targets": [
                        {"name": "unifyterm-feishu", "kind": ["bin"]},
                        {"name": "fake_lark", "kind": ["example"]}
                    ]
                }
            ]
        });
        if cfg!(windows) {
            // Paths on Windows have a drive; the same test with one.
            let mut metadata = metadata.clone();
            metadata["workspace_root"] = json!("C:\\w");
            metadata["packages"][1]["manifest_path"] = json!("C:\\w\\feishu\\Cargo.toml");
            assert_eq!(plugin_named(&metadata, "feishu").expect("works"), plugin());
        } else {
            assert_eq!(plugin_named(&metadata, "feishu").expect("works"), plugin());
        }
        assert!(plugin_named(&metadata, "mail").is_err());

        let mut untitled = metadata.clone();
        untitled["packages"][1]["metadata"]["ut-plugin"]["title"] = json!("");
        assert!(plugin_named(&untitled, "feishu").is_err());
    }

    #[test]
    fn a_version_needs_its_notes() {
        let root = tempfile::tempdir().expect("works");
        let plugin = plugin();
        assert!(
            check(&plugin, "0.2.1", root.path()).is_err(),
            "no notes taken"
        );
        std::fs::create_dir_all(root.path().join("feishu/docs")).expect("works");
        std::fs::write(root.path().join(notes_path(&plugin)), "notes").expect("works");
        check(&plugin, "0.2.1", root.path()).expect("works");
        assert!(
            check(&plugin, "0.2.2", root.path()).is_err(),
            "other version taken"
        );
    }

    #[test]
    fn programs_become_builds_with_their_sums() {
        let dist = tempfile::tempdir().expect("works");
        let write = |file: &str, bytes: &[u8]| {
            std::fs::write(dist.path().join(file), bytes).expect("works");
        };
        write("unifyterm-feishu-0.2.1-x86_64-pc-windows-msvc.exe", b"abc");
        write("unifyterm-feishu-0.2.1-aarch64-apple-darwin", b"");
        write(SUMS, b"left from before");
        let (builds, sums) = builds(&plugin(), "feishu-v0.2.1", dist.path()).expect("works");

        let abc = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
        let empty = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";
        assert_eq!(
            builds.keys().collect::<Vec<_>>(),
            ["macos-aarch64", "windows-x86_64"]
        );
        assert_eq!(builds["windows-x86_64"].sha256, abc);
        assert_eq!(
            builds["windows-x86_64"].url,
            "https://github.com/newdee/ut-plugins/releases/download/feishu-v0.2.1/unifyterm-feishu-0.2.1-x86_64-pc-windows-msvc.exe"
        );
        assert_eq!(
            sums,
            format!(
                "{empty}  unifyterm-feishu-0.2.1-aarch64-apple-darwin\n\
                 {abc}  unifyterm-feishu-0.2.1-x86_64-pc-windows-msvc.exe\n"
            )
        );
    }

    #[test]
    fn odd_programs_are_refused() {
        for (files, why) in [
            (&[][..], "no programs"),
            (
                &["unifyterm-feishu-0.2.0-aarch64-apple-darwin"],
                "another version",
            ),
            (
                &["unifyterm-feishu-0.2.1-sparc-sun-solaris"],
                "an unknown target",
            ),
            (&["notes.txt"], "something else"),
            (
                &[
                    "unifyterm-feishu-0.2.1-x86_64-unknown-linux-gnu",
                    "unifyterm-feishu-0.2.1-x86_64-unknown-linux-musl",
                ],
                "two for one key",
            ),
        ] {
            let dist = tempfile::tempdir().expect("works");
            for file in files {
                std::fs::write(dist.path().join(file), b"x").expect("works");
            }
            assert!(
                builds(&plugin(), "feishu-v0.2.1", dist.path()).is_err(),
                "{why} taken"
            );
        }
    }

    #[test]
    fn the_entry_takes_the_place_of_the_old_one() {
        let new = entry_of("feishu", "0.2.1");
        let first = merge(None, new.clone()).expect("works");
        assert_eq!(first, catalog_of(FORMAT, vec![new.clone()]));

        let old = catalog_of(
            FORMAT,
            vec![entry_of("mail", "1.0.0"), entry_of("feishu", "0.2.0")],
        );
        let merged = merge(Some(old), new.clone()).expect("works");
        assert_eq!(merged.plugins, vec![new.clone(), entry_of("mail", "1.0.0")]);

        // The same version again (a rerun) is taken; an older one is not; nor another format.
        merge(Some(merged.clone()), new.clone()).expect("works");
        let newer = catalog_of(FORMAT, vec![entry_of("feishu", "0.10.0")]);
        assert!(
            merge(Some(newer), new.clone()).is_err(),
            "older version taken"
        );
        let other = catalog_of(2, Vec::new());
        assert!(merge(Some(other), new).is_err(), "format 2 taken");
    }

    #[test]
    fn fields_this_does_not_know_are_kept() {
        let text = r#"{"format": 1, "note": "by hand", "plugins": [
            {"name": "mail", "title": "Mail", "description": "", "version": "1.0.0",
             "homepage": "", "needs": [], "builds": {}, "icon": "m"}
        ]}"#;
        let old: Catalog = serde_json::from_str(text).expect("works");
        let merged = merge(Some(old), entry_of("feishu", "0.2.1")).expect("works");
        let written = serde_json::to_value(&merged).expect("works");
        assert_eq!(written["note"], "by hand");
        assert_eq!(written["plugins"][1]["name"], "mail");
        assert_eq!(written["plugins"][1]["icon"], "m");
        assert!(written["plugins"][0].get("icon").is_none());
    }

    #[test]
    fn the_catalog_reads_as_unifyterm_shows_it() {
        let mut builds = BTreeMap::new();
        builds.insert(
            "windows-x86_64".to_owned(),
            Build {
                url: "u".into(),
                sha256: "s".into(),
            },
        );
        let catalog = merge(None, entry(&plugin(), builds)).expect("works");
        assert_eq!(
            serde_json::to_value(&catalog).expect("works"),
            json!({"format": 1, "plugins": [{
                "name": "feishu", "title": "Feishu", "description": "Feishu chats",
                "version": "0.2.1",
                "homepage": "https://github.com/newdee/ut-plugins/tree/main/feishu",
                "needs": ["lark-cli"],
                "builds": {"windows-x86_64": {"url": "u", "sha256": "s"}}
            }]})
        );
    }

    /// The Rust files under `folder` (not `target` nor hidden folders), by path from `root`.
    fn rust_files(root: &Path, folder: &Path, found: &mut Vec<(String, String)>) {
        for entry in std::fs::read_dir(folder).expect("a folder") {
            let path = entry.expect("an entry").path();
            let name = path
                .file_name()
                .map(|name| name.to_string_lossy().into_owned());
            if path.is_dir() {
                if name.is_some_and(|name| name != "target" && !name.starts_with('.')) {
                    rust_files(root, &path, found);
                }
            } else if path.extension().is_some_and(|extension| extension == "rs") {
                let from_root = path.strip_prefix(root).expect("under the root");
                let text = std::fs::read_to_string(&path).expect("UTF-8");
                found.push((from_root.to_string_lossy().replace('\\', "/"), text));
            }
        }
    }

    #[test]
    fn unsafe_code_is_denied_and_allowed_in_one_place_only() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .expect("the workspace");
        let manifest = std::fs::read_to_string(root.join("Cargo.toml")).expect("read");
        assert!(
            manifest.contains("unsafe_code = \"deny\""),
            "denied for every crate"
        );
        let mut files = Vec::new();
        rust_files(root, root, &mut files);
        let allowed: Vec<(&str, usize)> = files
            .iter()
            .map(|(path, text)| (path.as_str(), text.matches("allow(unsafe_code)").count()))
            .filter(|(path, count)| *count > 0 && *path != "xtask/src/main.rs")
            .collect();
        assert_eq!(
            allowed,
            [("procs/src/kinfo.rs", 1)],
            "macOS's sysctl only, of {} files",
            files.len()
        );
    }
}
