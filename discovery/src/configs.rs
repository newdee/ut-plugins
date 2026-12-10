//! Nacos's configs, in the same registries (design 11): the view `configs` (registry, group,
//! config, each config's content in its details) and the view `history` (a config's changes, each
//! as a diff). Read only: nothing is published, rolled back or deleted.
//!
//! The list comes with the services' read; a config's content is asked when its details are, and
//! its history when `v` is pressed. Contents are held in memory only, never in a file.

use std::collections::HashMap;
use std::time::Instant;

use anyhow::{Context as _, Result, bail};
use serde_json::{Value, json};
use ut_plugin_kit::text::{fill, one_line, shortened};

use crate::kept::Kept;
use crate::nacos::{self, Change, Config, Full};
use crate::{Plugin, REQUEST_WITHIN, Registry, SEP, field, when};

/// The table of configs.
pub const CONFIGS: &str = "configs";
/// A config's changes.
pub const HISTORY: &str = "history";
/// What a name cell is cut to.
const CELL_MOST: usize = 200;
/// Contents held in memory, by config: more and the oldest asked goes.
const CONTENTS_HELD: usize = 200;
/// Bytes of contents held, and of a history's contents: a count alone would let 200 configs of
/// 1 MiB (or 100 changes of one) hold hundreds of MiB.
const HELD_BYTES: usize = 16 * 1024 * 1024;

/// A config's place: its registry, group and data id.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ConfigKey {
    pub registry: String,
    pub group: String,
    pub data_id: String,
}

impl ConfigKey {
    fn named(&self) -> nacos::Named<'_> {
        nacos::Named {
            group: &self.group,
            data_id: &self.data_id,
        }
    }

    fn id(&self) -> String {
        format!(
            "c{SEP}{}{SEP}{}{SEP}{}",
            self.registry, self.group, self.data_id
        )
    }

    fn of_id(id: &str) -> Option<Self> {
        let mut parts = id.split(SEP);
        (parts.next()? == "c").then_some(())?;
        Some(Self {
            registry: parts.next()?.to_owned(),
            group: parts.next()?.to_owned(),
            data_id: parts.next()?.to_owned(),
        })
    }
}

/// What the views hold in memory between requests.
#[derive(Debug, Default)]
pub struct Held {
    /// Contents asked, with the md5 the list gave when it was asked, and when it was asked.
    pub contents: Contents,
    /// The config whose history is shown, and its changes.
    pub history: Option<(ConfigKey, Vec<Change>)>,
    /// The content each change's entry holds, by config and entry id.
    pub changes: HashMap<(ConfigKey, String), String>,
    /// The person allowed agents to read configs' contents in this run.
    pub allowed: bool,
}

/// Which filter a config is in: all, then its type's (YAML, properties, JSON, text, other).
fn classes(config: &Config) -> [bool; 6] {
    let kind = config.kind.to_ascii_lowercase();
    let named = ["yaml", "properties", "json", "text"];
    let mut classes = [true, false, false, false, false, false];
    match named.iter().position(|name| *name == kind) {
        Some(at) => classes[at + 1] = true,
        None => classes[5] = true,
    }
    classes
}

/// Content as the details show it: JSON laid out by UnifyTerm (0.38); other types in a Markdown
/// code block of their type, so its lines stay as they are.
pub fn shown_content(
    kind: &str,
    content: &str,
    json_drawn: bool,
) -> (String, Option<&'static str>) {
    let kind = kind.to_ascii_lowercase();
    if kind == "json" && json_drawn && serde_json::from_str::<Value>(content).is_ok() {
        return (content.to_owned(), Some("json"));
    }
    // A fence longer than any run of backticks in the content.
    let longest = content.split(|c| c != '`').map(str::len).max().unwrap_or(0);
    let fence = "`".repeat(longest.max(2) + 1);
    let lang = match kind.as_str() {
        "yaml" | "properties" | "json" | "xml" | "html" | "toml" => kind.as_str(),
        _ => "",
    };
    (
        format!("{fence}{lang}\n{content}\n{fence}"),
        Some("markdown"),
    )
}

/// What a change did, as a unified diff (the similar crate) from the content before it to the
/// content after it.
pub fn change_diff(before: &str, after: &str, before_name: &str, after_name: &str) -> String {
    similar::TextDiff::from_lines(before, after)
        .unified_diff()
        .context_radius(3)
        .header(before_name, after_name)
        .to_string()
}
/// Contents held, keyed by config: the content, the list's md5 then, and when it was asked.
type Contents = HashMap<ConfigKey, (String, Full, Instant)>;

/// Room for a content of `adding` bytes: the oldest asked go until fewer than
/// [`CONTENTS_HELD`] are held and all fit in [`HELD_BYTES`].
fn make_room(contents: &mut Contents, adding: usize) {
    let mut bytes: usize = contents
        .values()
        .map(|(_, full, _)| full.content.len())
        .sum();
    while contents.len() >= CONTENTS_HELD || (!contents.is_empty() && bytes + adding > HELD_BYTES) {
        let Some(oldest) = contents
            .iter()
            .min_by_key(|(_, (_, _, at))| *at)
            .map(|(key, _)| key.clone())
        else {
            break;
        };
        if let Some((_, full, _)) = contents.remove(&oldest) {
            bytes -= full.content.len();
        }
    }
}

impl Plugin {
    pub fn config_rows(&self, params: &Value) -> Value {
        let words = self.words;
        let filter = params
            .get("filter")
            .and_then(Value::as_str)
            .and_then(|filter| words.config_filters.iter().position(|name| *name == filter))
            .unwrap_or(0);
        let query = params
            .get("query")
            .and_then(Value::as_str)
            .map(|query| query.trim().to_lowercase())
            .filter(|query| !query.is_empty());
        let registries = self.registries();
        let snapshot = self.snapshot().clone();
        let held = self.held();
        let many = registries.len() > 1;
        let mut rows = Vec::new();
        let mut counts = [0_usize; 6];
        for registry in &registries {
            let kept = snapshot.get(&registry.name);
            let configs = kept.map_or(&[][..], |kept| &kept.configs[..]);
            let registry_id = format!("r{SEP}{}", registry.name);
            let own_row = many
                || configs.is_empty()
                || kept.is_some_and(|kept| kept.configs_failure.is_some() || kept.configs_cut);
            if own_row {
                rows.push(self.config_registry_row(registry, kept));
            }
            let mut group_shown: Option<&str> = None;
            for config in configs {
                if !query.as_ref().is_none_or(|query| {
                    config.data_id.to_lowercase().contains(query)
                        || config.group.to_lowercase().contains(query)
                        || config.app.to_lowercase().contains(query)
                }) {
                    continue;
                }
                let classes = classes(config);
                for (count, on) in counts.iter_mut().zip(classes) {
                    *count += usize::from(on);
                }
                if !classes[filter] {
                    continue;
                }
                let group_id = format!("g{SEP}{}{SEP}{}", registry.name, config.group);
                if group_shown != Some(config.group.as_str()) {
                    group_shown = Some(&config.group);
                    let in_group = configs
                        .iter()
                        .filter(|other| other.group == config.group)
                        .count();
                    let mut row = json!({"id": group_id, "cells": {
                        "name": shortened(&config.group, CELL_MOST),
                        "kind": fill(ut_plugin_kit::text::by_count(in_group, words.configs_one, words.configs_n),
                                     &[("n", &in_group.to_string())]),
                    }});
                    if own_row {
                        row["parent"] = json!(registry_id);
                    }
                    rows.push(row);
                }
                let key = ConfigKey {
                    registry: registry.name.clone(),
                    group: config.group.clone(),
                    data_id: config.data_id.clone(),
                };
                let mut cells = json!({
                    "name": shortened(&config.data_id, CELL_MOST),
                    "group": shortened(&config.group, CELL_MOST),
                    "kind": config.kind,
                    "app": shortened(&config.app, CELL_MOST),
                    "md5": config.md5.chars().take(8).collect::<String>(),
                });
                if let Some(at) = held
                    .contents
                    .get(&key)
                    .and_then(|(_, full, _)| full.modified)
                {
                    cells["modified"] = json!(at);
                }
                rows.push(json!({"id": key.id(), "parent": group_id, "cells": cells}));
            }
        }
        let counts: serde_json::Map<String, Value> = words
            .config_filters
            .iter()
            .zip(counts)
            .map(|(name, count)| ((*name).to_owned(), json!(count)))
            .collect();
        json!({"rows": rows, "counts": counts})
    }

    fn config_registry_row(&self, registry: &Registry, kept: Option<&Kept>) -> Value {
        let words = self.words;
        let (state, color) = match kept {
            None => (words.not_read.to_owned(), None),
            Some(kept) if kept.configs_failure.is_some() => {
                (words.configs_failed.to_owned(), Some("red"))
            }
            Some(kept) => (
                fill(
                    ut_plugin_kit::text::by_count(
                        kept.configs.len(),
                        words.configs_one,
                        words.configs_n,
                    ),
                    &[("n", &kept.configs.len().to_string())],
                ),
                Some("green"),
            ),
        };
        let mut tag = json!({"text": state});
        if let Some(color) = color {
            tag["color"] = json!(color);
        }
        json!({"id": format!("r{SEP}{}", registry.name), "cells": {
            "name": registry.name, "kind": tag,
            "app": format!("{} · {}", registry.address, registry.namespace()),
        }})
    }

    pub fn config_row(&self, id: &str) -> Result<Value> {
        let words = self.words;
        let parts: Vec<&str> = id.split(SEP).collect();
        let registries = self.registries();
        let registry = parts
            .get(1)
            .and_then(|name| registries.iter().find(|registry| registry.name == *name))
            .with_context(|| words.gone)?;
        let snapshot = self.snapshot().clone();
        let kept = snapshot.get(&registry.name);
        match parts.first().copied() {
            Some("r") => {
                let mut fields = vec![
                    field(words.address, registry.address.clone()),
                    field(words.namespace, registry.namespace().to_owned()),
                ];
                if let Some(kept) = kept {
                    fields.push(field(words.configs, kept.configs.len().to_string()));
                }
                let mut text = kept
                    .and_then(|kept| kept.configs_failure.clone())
                    .unwrap_or_default();
                if kept.is_some_and(|kept| kept.configs_cut) {
                    text.push_str(if text.is_empty() { "" } else { "\n\n" });
                    text.push_str(words.configs_cut);
                }
                Ok(json!({"title": registry.name, "fields": fields, "text": text}))
            }
            Some("g") => {
                let group = parts.get(2).copied().unwrap_or_default();
                let count = kept.map_or(0, |kept| {
                    kept.configs
                        .iter()
                        .filter(|config| config.group == group)
                        .count()
                });
                Ok(json!({"title": group, "fields": [
                    field(words.registry, registry.name.clone()),
                    field(words.namespace, registry.namespace().to_owned()),
                    field(words.configs, count.to_string()),
                ]}))
            }
            Some("c") => {
                let key = ConfigKey::of_id(id).with_context(|| words.gone)?;
                let config = kept
                    .and_then(|kept| {
                        kept.configs.iter().find(|config| {
                            config.group == key.group && config.data_id == key.data_id
                        })
                    })
                    .with_context(|| words.gone)?
                    .clone();
                let full = self.content_of(registry, &key, &config)?;
                Ok(self.config_detail(registry, &config, &full))
            }
            _ => bail!("{}", words.gone),
        }
    }

    fn config_detail(&self, registry: &Registry, config: &Config, full: &Full) -> Value {
        let words = self.words;
        let kind = if full.kind.is_empty() {
            &config.kind
        } else {
            &full.kind
        };
        let mut fields = vec![
            field(words.registry, registry.name.clone()),
            field(words.namespace, registry.namespace().to_owned()),
            field(words.group, config.group.clone()),
            field(words.kind, kind.clone()),
            field(words.app, full.app.clone()),
            field(words.md5, full.md5.clone()),
            field(words.modified, full.modified.map(when).unwrap_or_default()),
            field(words.by, full.by.clone()),
            field(words.description, full.description.clone()),
        ];
        fields.retain(|field| {
            field["value"]
                .as_str()
                .is_some_and(|value| !value.is_empty())
        });
        let (mut text, format) =
            shown_content(kind, &full.content, self.hello.host_at_least(0, 38));
        if full.cut {
            text = format!("{}\n\n{text}", words.content_cut);
        }
        let mut detail = json!({"title": config.data_id, "fields": fields, "text": text});
        if let Some(format) = format {
            detail["format"] = json!(format);
        }
        detail
    }

    /// A config's content: held while the list's md5 is the same (2.x's list gives none: then
    /// held a minute), else asked.
    fn content_of(&self, registry: &Registry, key: &ConfigKey, config: &Config) -> Result<Full> {
        {
            let held = self.held();
            if let Some((md5, full, at)) = held.contents.get(key) {
                let same = if config.md5.is_empty() {
                    at.elapsed() < std::time::Duration::from_secs(60)
                } else {
                    *md5 == config.md5
                };
                if same {
                    return Ok(full.clone());
                }
            }
        }
        let full = self
            .with_nacos(
                registry,
                self.version_of(registry),
                Instant::now() + REQUEST_WITHIN,
                |client, target, token, version| {
                    client.config(
                        version,
                        target,
                        token,
                        Instant::now() + REQUEST_WITHIN,
                        key.named(),
                    )
                },
            )
            .map_err(|why| anyhow::anyhow!("{why}"))?;
        let mut held = self.held();
        held.contents.remove(key);
        make_room(&mut held.contents, full.content.len());
        held.contents.insert(
            key.clone(),
            (config.md5.clone(), full.clone(), Instant::now()),
        );
        drop(held);
        // The modified column fills now.
        self.peer.changed(CONFIGS, None);
        Ok(full)
    }

    /// `v`: the config's history, asked now, shown in the history view.
    pub fn versions(&self, id: &str) -> Result<Value> {
        let words = self.words;
        let Some(key) = ConfigKey::of_id(id) else {
            bail!("{}", words.versions_what);
        };
        let registry = self
            .registries()
            .into_iter()
            .find(|registry| registry.name == key.registry)
            .with_context(|| words.gone)?;
        let changes = self
            .with_nacos(
                &registry,
                self.version_of(&registry),
                Instant::now() + REQUEST_WITHIN,
                |client, target, token, version| {
                    client.history(
                        version,
                        target,
                        token,
                        Instant::now() + REQUEST_WITHIN,
                        key.named(),
                    )
                },
            )
            .map_err(|why| anyhow::anyhow!("{why}"))?;
        let count = changes.len();
        {
            let mut held = self.held();
            held.changes.retain(|(config, _), _| *config == key);
            held.history = Some((key.clone(), changes));
        }
        self.peer.changed(HISTORY, None);
        let mut answer = json!({"note": fill(ut_plugin_kit::text::by_count(count, words.versions_one, words.versions_n),
                                              &[("n", &count.to_string()), ("config", &key.data_id)])});
        if count > 0 {
            answer["open"] = json!({"view": HISTORY, "item": format!("h{SEP}0")});
        } else {
            answer["open"] = json!({"view": HISTORY});
        }
        Ok(answer)
    }

    pub fn history_rows(&self) -> Value {
        let words = self.words;
        let held = self.held();
        let Some((key, changes)) = &held.history else {
            return json!({"rows": [{"id": "none", "cells": {"when": "", "operation": words.press_v}}]});
        };
        let rows: Vec<Value> = changes
            .iter()
            .enumerate()
            .map(|(n, change)| {
                let mut cells = json!({
                    "config": shortened(&format!("{} · {}", key.group, key.data_id), CELL_MOST),
                    "operation": self.operation_tag(&change.operation),
                    "by": change.by,
                    "from": change.from,
                });
                if let Some(at) = change.at {
                    cells["when"] = json!(at);
                }
                json!({"id": format!("h{SEP}{n}"), "cells": cells})
            })
            .collect();
        json!({"rows": rows})
    }

    fn operation_tag(&self, operation: &str) -> Value {
        let words = self.words;
        match operation.trim() {
            "I" => json!({"text": words.op_added, "color": "green"}),
            "U" => json!({"text": words.op_changed, "color": "yellow"}),
            "D" => json!({"text": words.op_deleted, "color": "red"}),
            other => json!(one_line(other)),
        }
    }

    /// A change's details: what it changed, as a diff (its entry holds the content before it; the
    /// next entry, or the config now, holds the content after it).
    pub fn history_row(&self, id: &str) -> Result<Value> {
        let words = self.words;
        let n: usize = id
            .strip_prefix(&format!("h{SEP}"))
            .and_then(|n| n.parse().ok())
            .with_context(|| words.gone)?;
        let (key, changes) = self.held().history.clone().with_context(|| words.gone)?;
        let change = changes.get(n).with_context(|| words.gone)?.clone();
        let registry = self
            .registries()
            .into_iter()
            .find(|registry| registry.name == key.registry)
            .with_context(|| words.gone)?;
        let this = self.change_content(&registry, &key, &change.id)?;
        let mut fields = vec![
            field(
                words.operation,
                self.operation_tag(&change.operation)["text"]
                    .as_str()
                    .unwrap_or(change.operation.trim())
                    .to_owned(),
            ),
            field(words.by, change.by.clone()),
            field(words.from, change.from.clone()),
            field(words.when_label, change.at.map(when).unwrap_or_default()),
        ];
        fields.retain(|field| {
            field["value"]
                .as_str()
                .is_some_and(|value| !value.is_empty())
        });
        let title = format!(
            "{} · {}",
            key.data_id,
            change.at.map(when).unwrap_or_default()
        );
        if change.operation.trim() == "I" {
            let (text, format) = shown_content("text", &this, false);
            return Ok(json!({"title": title, "fields": fields,
                             "text": format!("{}\n\n{text}", words.history_added), "format": format}));
        }
        // After it: the newer entry's content (it holds what this change made), else the config now.
        let after = match n.checked_sub(1).and_then(|newer| changes.get(newer)) {
            Some(newer) => self.change_content(&registry, &key, &newer.id)?,
            None if change.operation.trim() == "D" => String::new(),
            None => {
                let snapshot = self.snapshot().clone();
                let config = snapshot
                    .get(&registry.name)
                    .and_then(|kept| {
                        kept.configs.iter().find(|config| {
                            config.group == key.group && config.data_id == key.data_id
                        })
                    })
                    .cloned();
                match config {
                    Some(config) => self.content_of(&registry, &key, &config)?.content,
                    None => String::new(),
                }
            }
        };
        let text = change_diff(&this, &after, words.diff_before, words.diff_after);
        Ok(json!({"title": title, "fields": fields, "text": text, "format": "diff"}))
    }

    fn change_content(&self, registry: &Registry, key: &ConfigKey, id: &str) -> Result<String> {
        let held_key = (key.clone(), id.to_owned());
        if let Some(content) = self.held().changes.get(&held_key) {
            return Ok(content.clone());
        }
        let content = self
            .with_nacos(
                registry,
                self.version_of(registry),
                Instant::now() + REQUEST_WITHIN,
                |client, target, token, version| {
                    client.change_content(
                        version,
                        target,
                        token,
                        Instant::now() + REQUEST_WITHIN,
                        key.named(),
                        id,
                    )
                },
            )
            .map_err(|why| anyhow::anyhow!("{why}"))?;
        let mut held = self.held();
        let bytes: usize = held.changes.values().map(String::len).sum();
        if bytes + content.len() > HELD_BYTES {
            // Asked again when shown again.
            held.changes.clear();
        }
        held.changes.insert(held_key, content.clone());
        drop(held);
        Ok(content)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_change_is_a_diff_of_its_lines() {
        let text = change_diff(
            "server:\n  port: 8080\n",
            "server:\n  port: 9090\n",
            "before",
            "after",
        );
        assert_eq!(
            text,
            "--- before\n+++ after\n@@ -1,2 +1,2 @@\n server:\n-  port: 8080\n+  port: 9090\n"
        );
        // Nothing before: every line put in.
        assert!(change_diff("", "a\nb\n", "x", "y").ends_with("+a\n+b\n"));
        // The same: no lines.
        assert_eq!(change_diff("a\n", "a\n", "x", "y"), "");
    }

    #[test]
    fn content_keeps_its_lines_in_a_block_of_its_type() {
        let (text, format) = shown_content("yaml", "a: 1\nb: 2", true);
        assert_eq!(
            (text.as_str(), format),
            ("```yaml\na: 1\nb: 2\n```", Some("markdown"))
        );
        // Backticks in the content: a longer fence.
        let (text, _) = shown_content("text", "x ```` y", true);
        assert!(
            text.starts_with("`````\n") && text.ends_with("\n`````"),
            "{text}"
        );
        // JSON drawn by UnifyTerm 0.38; not JSON after all, or an older UnifyTerm: a block.
        assert_eq!(shown_content("json", "{\"a\": 1}", true).1, Some("json"));
        assert_eq!(shown_content("json", "{oops", true).1, Some("markdown"));
        assert_eq!(
            shown_content("json", "{\"a\": 1}", false).1,
            Some("markdown")
        );
    }

    #[test]
    fn a_config_is_in_its_type_s_filter() {
        let config = |kind: &str| Config {
            data_id: "a".into(),
            group: "G".into(),
            kind: kind.into(),
            app: String::new(),
            md5: String::new(),
            content: None,
        };
        assert_eq!(
            classes(&config("yaml")),
            [true, true, false, false, false, false]
        );
        assert_eq!(
            classes(&config("JSON")),
            [true, false, false, true, false, false]
        );
        assert_eq!(
            classes(&config("xml")),
            [true, false, false, false, false, true]
        );
        assert_eq!(
            classes(&config("")),
            [true, false, false, false, false, true]
        );
    }

    #[test]
    fn held_contents_stay_within_their_count_and_their_bytes() {
        let full = |bytes: usize| Full {
            content: "a".repeat(bytes),
            cut: false,
            md5: String::new(),
            kind: String::new(),
            app: String::new(),
            modified: None,
            by: String::new(),
            description: String::new(),
        };
        let key = |n: usize| ConfigKey {
            registry: "dev".into(),
            group: "G".into(),
            data_id: format!("c{n}"),
        };
        let start = Instant::now();
        let at = |n: usize| start + std::time::Duration::from_millis(u64::try_from(n).unwrap_or(0));
        // Small ones: the count bounds them, the oldest going first.
        let mut contents = Contents::new();
        for n in 0..CONTENTS_HELD + 5 {
            make_room(&mut contents, 10);
            contents.insert(key(n), (String::new(), full(10), at(n)));
        }
        assert_eq!(contents.len(), CONTENTS_HELD);
        assert!(!contents.contains_key(&key(4)) && contents.contains_key(&key(5)));
        // Large ones: the bytes bound them (16 of 1 MiB fit; the 17th pushes the oldest out).
        let mut contents = Contents::new();
        let mib = 1024 * 1024;
        for n in 0..20 {
            make_room(&mut contents, mib);
            contents.insert(key(n), (String::new(), full(mib), at(n)));
            let bytes: usize = contents
                .values()
                .map(|(_, full, _)| full.content.len())
                .sum();
            assert!(bytes <= HELD_BYTES, "{bytes}");
        }
        assert_eq!(contents.len(), HELD_BYTES / mib);
        assert!(contents.contains_key(&key(19)) && !contents.contains_key(&key(3)));
        // Fewer than the bounds: nothing goes.
        let mut contents = Contents::new();
        contents.insert(key(0), (String::new(), full(10), at(0)));
        make_room(&mut contents, 10);
        assert_eq!(contents.len(), 1);
    }

    #[test]
    fn a_config_s_id_holds_its_place() {
        let key = ConfigKey {
            registry: "dev".into(),
            group: "DEFAULT_GROUP".into(),
            data_id: "app.yaml".into(),
        };
        assert_eq!(ConfigKey::of_id(&key.id()), Some(key));
        assert_eq!(ConfigKey::of_id("g\u{1f}dev\u{1f}G"), None);
    }
}
