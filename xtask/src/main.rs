//! Release chores for this repository's plugins. The release workflow runs them; they also run by
//! hand:
//!
//! - `cargo xtask check --tag feishu-v0.2.1`: the tag names a plugin of this workspace, its version
//!   is the one in the plugin's Cargo.toml, and the plugin has release notes for it
//!   (`feishu/docs/release-0.2.1.md`).
//! - `cargo xtask catalog --tag feishu-v0.2.1 --dist DIR [--release TAG] [--out plugins.json]`:
//!   the same checks, then writes `DIR/SHA256SUMS.txt` for the programs in DIR and puts the
//!   plugin's entry into plugins.json, UnifyTerm's plugin source (its docs/plan-plugins.md,
//!   "插件源"). The programs are downloaded from the GitHub Release `TAG` (a batch's one release;
//!   without it, the release named by `--tag`).
//! - `cargo xtask translations [--out plugins.json]`: puts every plugin's translations into its
//!   entry in plugins.json, and changes nothing else (versions, programs and English words stay
//!   as the plugin's last release wrote them).
//!
//! A plugin is a workspace package with `[package.metadata.ut-plugin]` (name, title, description,
//! needs, and `[package.metadata.ut-plugin.translations.<language>]` with a title, a description or
//! both; `zh` is needed). Its programs in DIR are named `<bin>-<version>-<target triple>[.exe]`.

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
/// The languages every plugin's entry has, title and description both (UnifyTerm 0.31 shows an
/// entry in the person's language: the exact tag, the language, another region of it).
const LANGUAGES_NEEDED: [&str; 1] = ["zh"];
const USAGE: &str = "usage: cargo xtask check --tag NAME-vVERSION\n       \
                     cargo xtask catalog --tag NAME-vVERSION --dist DIR [--release TAG] [--out plugins.json]\n       \
                     cargo xtask translations [--out plugins.json]";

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
    /// By language tag (UnifyTerm 0.31; an older one passes over it).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    translations: BTreeMap<String, Translation>,
    /// Fields this does not know (another plugin's entry, written by hand), kept as they are.
    #[serde(flatten)]
    rest: BTreeMap<String, Value>,
}

/// An entry's title and description in one language; either may be left to the English.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
struct Translation {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    description: Option<String>,
    /// In plugins.json, fields this does not know (a later UnifyTerm's), kept as they are; in a
    /// plugin's Cargo.toml, refused (a field misspelt).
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
    translations: BTreeMap<String, Translation>,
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
        "catalog" => &["tag", "dist", "release", "out"],
        "translations" => &["out"],
        _ => bail!("{USAGE}"),
    };
    let options = options(rest, allowed)?;
    let metadata = metadata()?;
    let root = PathBuf::from(
        metadata["workspace_root"]
            .as_str()
            .context("cargo metadata gave no workspace_root")?,
    );
    let out = options
        .get("out")
        .map_or_else(|| root.join(CATALOG), PathBuf::from);
    if command == "translations" {
        let plugins = plugins(&metadata)?;
        for plugin in &plugins {
            languages_needed(plugin)?;
        }
        let old = read_catalog(&out)?.with_context(|| format!("{}: not there", out.display()))?;
        let (catalog, changed) = with_translations(old, &plugins)?;
        write_catalog(&out, &catalog)?;
        println!(
            "{}: the translations of {changed} plugin(s) written",
            out.display()
        );
        return Ok(());
    }
    let tag = options.get("tag").context(USAGE)?;
    let (name, version) = split_tag(tag)?;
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
            let release = options.get("release").map_or(tag.as_str(), String::as_str);
            let (builds, sums) = builds(&plugin, release, &dist)?;
            let catalog = merge(read_catalog(&out)?, entry(&plugin, builds))?;
            std::fs::write(dist.join(SUMS), sums)?;
            write_catalog(&out, &catalog)?;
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

/// The catalog at `path`; none when there is no file.
fn read_catalog(path: &Path) -> Result<Option<Catalog>> {
    match std::fs::read_to_string(path) {
        Ok(text) => {
            Ok(Some(serde_json::from_str(&text).with_context(|| {
                format!("{} is no plugin catalog", path.display())
            })?))
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error).context(format!("reading {}", path.display())),
    }
}

fn write_catalog(path: &Path, catalog: &Catalog) -> Result<()> {
    let mut text = serde_json::to_string_pretty(catalog)?;
    text.push('\n');
    std::fs::write(path, text).with_context(|| format!("writing {}", path.display()))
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

/// Every plugin of the workspace, by name.
fn plugins(metadata: &Value) -> Result<Vec<Plugin>> {
    let mut names: Vec<&str> = metadata["packages"]
        .as_array()
        .context("cargo metadata gave no packages")?
        .iter()
        .filter_map(|package| package["metadata"]["ut-plugin"]["name"].as_str())
        .collect();
    names.sort_unstable();
    names.dedup();
    names
        .into_iter()
        .map(|name| plugin_named(metadata, name))
        .collect()
}

/// `zh`, `zh-TW`, `zh-Hant-TW`, `pt-BR`: a language of 2 or 3 small letters, then parts of 2 to 8
/// letters or digits, each after a `-`.
fn is_language_tag(tag: &str) -> bool {
    let mut parts = tag.split('-');
    let language = parts.next().unwrap_or_default();
    (2..=3).contains(&language.len())
        && language.bytes().all(|b| b.is_ascii_lowercase())
        && parts.all(|part| {
            (2..=8).contains(&part.len()) && part.bytes().all(|b| b.is_ascii_alphanumeric())
        })
}

/// `[package.metadata.ut-plugin.translations]`: by language tag (no two alike but for case: tags
/// are the same in any case), a title, a description or both, each not blank (trimmed); no other
/// key.
fn translations_of(name: &str, value: &Value) -> Result<BTreeMap<String, Translation>> {
    let Some(languages) = value.as_object() else {
        ensure!(
            value.is_null(),
            "{name}: translations is a table of languages"
        );
        return Ok(BTreeMap::new());
    };
    let mut translations = BTreeMap::new();
    for (tag, words) in languages {
        ensure!(
            is_language_tag(tag),
            "{name}: translations.{tag}: not a language tag (zh, zh-TW, pt-BR)"
        );
        if let Some(twin) = translations
            .keys()
            .find(|kept: &&String| kept.eq_ignore_ascii_case(tag))
        {
            bail!("{name}: translations.{tag} and translations.{twin} are one language");
        }
        let mut translation: Translation =
            serde_json::from_value(words.clone()).with_context(|| {
                format!("{name}: translations.{tag}: a title and a description, as text")
            })?;
        if let Some(other) = translation.rest.keys().next() {
            bail!("{name}: translations.{tag}.{other}: only a title and a description");
        }
        for (field, text) in [
            ("title", &mut translation.title),
            ("description", &mut translation.description),
        ] {
            if let Some(words) = text {
                let trimmed = words.trim();
                ensure!(
                    !trimmed.is_empty(),
                    "{name}: translations.{tag}.{field} is blank: leave it out"
                );
                *words = trimmed.to_owned();
            }
        }
        ensure!(
            translation.title.is_some() || translation.description.is_some(),
            "{name}: translations.{tag} has neither a title nor a description"
        );
        translations.insert(tag.clone(), translation);
    }
    Ok(translations)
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
        translations: translations_of(name, &wanted["translations"])?,
        version: text(&package["version"], "version")?,
        package: text(&package["name"], "the package's name")?,
        bin: text(&bin["name"], "the program's name")?,
        repository: text(&package["repository"], "repository")?
            .trim_end_matches('/')
            .to_owned(),
        folder,
    })
}

/// The plugin's entry is in every language needed, title and description both.
fn languages_needed(plugin: &Plugin) -> Result<()> {
    for language in LANGUAGES_NEEDED {
        let translation = plugin.translations.get(language);
        ensure!(
            translation.is_some_and(|words| words.title.is_some() && words.description.is_some()),
            "{}: [package.metadata.ut-plugin.translations.{language}] needs a title and a description",
            plugin.name
        );
    }
    Ok(())
}

/// The tag's version is the plugin's, the plugin has release notes for it, and its entry is in
/// every language needed.
fn check(plugin: &Plugin, version: &str, root: &Path) -> Result<()> {
    languages_needed(plugin)?;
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
        translations: plugin.translations.clone(),
        rest: BTreeMap::new(),
    }
}

/// The catalog with each workspace plugin's translations in its entry, in place of what was there;
/// nothing else changed. Also: how many entries are a workspace plugin's.
fn with_translations(mut catalog: Catalog, plugins: &[Plugin]) -> Result<(Catalog, usize)> {
    ensure!(
        catalog.format == FORMAT,
        "plugins.json is format {}, this writes {FORMAT}",
        catalog.format
    );
    let mut changed = 0;
    for entry in &mut catalog.plugins {
        if let Some(plugin) = plugins.iter().find(|plugin| plugin.name == entry.name) {
            entry.translations.clone_from(&plugin.translations);
            changed += 1;
        }
    }
    Ok((catalog, changed))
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
            translations: BTreeMap::from([(
                "zh".to_owned(),
                Translation {
                    title: Some("飞书".into()),
                    description: Some("飞书聊天".into()),
                    rest: BTreeMap::new(),
                },
            )]),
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
            translations: BTreeMap::new(),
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
                        "needs": ["lark-cli"],
                        "translations": {"zh": {"title": " 飞书 ", "description": "飞书聊天"}}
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
        assert_eq!(
            plugins(&metadata).expect("works").len(),
            1,
            "the plugins, not xtask"
        );
    }

    #[test]
    fn translations_are_by_language_and_say_something() {
        let of = |value: Value| translations_of("feishu", &value);
        assert_eq!(of(Value::Null).expect("none is none"), BTreeMap::new());
        let taken = of(json!({
            "zh": {"title": "飞书"},
            "zh-TW": {"description": " 飛書聊天 "},
            "zh-Hant-TW": {"title": "飛書", "description": "飛書聊天"},
            "pt-BR": {"title": "Feishu"}
        }))
        .expect("works");
        assert_eq!(
            taken.keys().collect::<Vec<_>>(),
            ["pt-BR", "zh", "zh-Hant-TW", "zh-TW"]
        );
        assert_eq!(taken["zh"].description, None, "left to the English");
        assert_eq!(
            taken["zh-TW"].description.as_deref(),
            Some("飛書聊天"),
            "trimmed"
        );
        for (bad, why) in [
            (json!(["zh"]), "not a table"),
            (json!({"ZH": {"title": "x"}}), "a capital language"),
            (json!({"chinese": {"title": "x"}}), "a name, not a tag"),
            (json!({"zh_TW": {"title": "x"}}), "an underscore"),
            (json!({"zh-": {"title": "x"}}), "an empty part"),
            (json!({"zh-T": {"title": "x"}}), "a part of one"),
            (json!({"zh": {}}), "neither field"),
            (json!({"zh": {"title": "  "}}), "a blank title"),
            (json!({"zh": {"tittle": "飞书"}}), "a field misspelt"),
            (
                json!({"zh": {"title": "飞书", "descripton": "飞书聊天"}}),
                "a field misspelt beside a right one",
            ),
            (json!({"zh": {"title": 7}}), "a number"),
            (json!({"zh": "飞书"}), "words, not a table"),
            (
                json!({"zh-TW": {"title": "x"}, "zh-tw": {"title": "y"}}),
                "one language twice",
            ),
        ] {
            assert!(of(bad).is_err(), "{why} taken");
        }
    }

    #[test]
    fn a_release_needs_its_entry_in_chinese() {
        let root = tempfile::tempdir().expect("works");
        std::fs::create_dir_all(root.path().join("feishu/docs")).expect("works");
        std::fs::write(root.path().join(notes_path(&plugin())), "notes").expect("works");
        check(&plugin(), "0.2.1", root.path()).expect("works");
        let mut none = plugin();
        none.translations.clear();
        assert!(check(&none, "0.2.1", root.path()).is_err(), "no zh taken");
        let mut half = plugin();
        half.translations.get_mut("zh").expect("zh").description = None;
        assert!(
            check(&half, "0.2.1", root.path()).is_err(),
            "zh without a description taken"
        );
        let mut other = plugin();
        let zh = other.translations.remove("zh").expect("zh");
        other.translations.insert("zh-TW".into(), zh);
        assert!(
            check(&other, "0.2.1", root.path()).is_err(),
            "zh-TW for zh taken"
        );
    }

    #[test]
    fn translations_go_into_the_entries_and_nothing_else_changes() {
        let text = r#"{"format": 1, "note": "by hand", "plugins": [
            {"name": "feishu", "title": "Feishu (released)", "description": "old words",
             "version": "0.2.0", "homepage": "h", "needs": ["lark-cli"],
             "builds": {"linux-x86_64": {"url": "u", "sha256": "s"}},
             "translations": {"fr": {"title": "Feishu FR"}}, "icon": "f"},
            {"name": "mail", "title": "Mail", "description": "", "version": "1.0.0",
             "homepage": "", "needs": [], "builds": {},
             "translations": {"zh": {"title": "邮件", "summary": "a later field"}}}
        ]}"#;
        let old: Catalog = serde_json::from_str(text).expect("works");
        let (catalog, changed) = with_translations(old.clone(), &[plugin()]).expect("works");
        assert_eq!(changed, 1);
        let mut expected = old.clone();
        expected.plugins[0].translations = plugin().translations;
        assert_eq!(
            catalog, expected,
            "feishu's translations replaced, the rest as it was"
        );
        let written = serde_json::to_value(&catalog).expect("works");
        assert_eq!(
            written["plugins"][0]["translations"],
            json!({"zh": {"title": "飞书", "description": "飞书聊天"}})
        );
        assert_eq!(
            written["plugins"][1]["translations"],
            json!({"zh": {"title": "邮件", "summary": "a later field"}}),
            "another plugin's, a field this does not know included, as it was"
        );
        assert_eq!(written["plugins"][0]["icon"], "f");
        // The same again: the same bytes.
        let (again, _) = with_translations(catalog.clone(), &[plugin()]).expect("works");
        assert_eq!(
            serde_json::to_string_pretty(&again).expect("works"),
            serde_json::to_string_pretty(&catalog).expect("works")
        );
        assert!(
            with_translations(catalog_of(2, Vec::new()), &[plugin()]).is_err(),
            "format 2 taken"
        );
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
                "builds": {"windows-x86_64": {"url": "u", "sha256": "s"}},
                "translations": {"zh": {"title": "飞书", "description": "飞书聊天"}}
            }]})
        );
        // An entry with no translations has no field for them (as before 0.31).
        let bare = serde_json::to_value(entry_of("mail", "1.0.0")).expect("works");
        assert!(bare.get("translations").is_none(), "{bare}");
    }

    /// The Rust files under `folder` (not `target` nor hidden folders), by path from `root`, in
    /// the order of their names: a folder is read in an order each file system picks.
    fn rust_files(root: &Path, folder: &Path, found: &mut Vec<(String, String)>) {
        let mut paths: Vec<PathBuf> = std::fs::read_dir(folder)
            .expect("a folder")
            .map(|entry| entry.expect("an entry").path())
            .collect();
        paths.sort();
        for path in paths {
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
    fn every_manifest_s_accent_is_a_color_unifyterm_knows() {
        // UnifyTerm reads any other word as no accent (`ut plugin check`: "accent unknown").
        const COLORS: [&str; 6] = ["red", "green", "yellow", "blue", "magenta", "cyan"];
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .expect("the workspace");
        let mut files = Vec::new();
        rust_files(root, root, &mut files);
        let mut accents = Vec::new();
        for (path, text) in &files {
            if !path.ends_with("src/main.rs") || path.starts_with("xtask/") {
                continue;
            }
            for (at, found) in text.match_indices("\"accent\": \"") {
                let after = &text[at + found.len()..];
                let accent = after.split('"').next().unwrap_or_default();
                accents.push((path.clone(), accent.to_owned()));
            }
        }
        assert!(
            accents.len() >= 10,
            "the plugins' accents found: {accents:?}"
        );
        let unknown: Vec<&(String, String)> = accents
            .iter()
            .filter(|(_, accent)| !COLORS.contains(&accent.as_str()))
            .collect();
        assert_eq!(unknown, Vec::<&(String, String)>::new(), "of {COLORS:?}");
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
            [("procs/src/kinfo.rs", 1), ("syslog/src/windows.rs", 1)],
            "macOS's sysctl and Windows' Event Log API only, of {} files",
            files.len()
        );
    }
}
