//! What the window shows: the manifest, the rows of each view, a row's details and the chart below
//! the tables.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use anyhow::{Result, anyhow, bail};
use chrono::NaiveDate;
use serde_json::{Value, json};
use ut_plugin_kit::rpc;
use ut_plugin_kit::sources;
use ut_plugin_kit::text::fill;

use crate::google::{Numbers, Row, Sitemap};
use crate::model::{self, KeyRead, Property, Ranked};
use crate::words::Words;
use crate::{KEYS, PAGES, Plugin, QUERIES, SEP, SITEMAPS, SITES};

/// `millis` as a moment, in the machine's time.
pub fn when_text(millis: i64) -> String {
    chrono::DateTime::from_timestamp_millis(millis)
        .map(|at| {
            at.with_timezone(&chrono::Local)
                .format("%Y-%m-%d %H:%M")
                .to_string()
        })
        .unwrap_or_default()
}

pub fn key_id(key: &str) -> String {
    format!("k{SEP}{key}")
}

pub fn property_id(key: &str, site: &str) -> String {
    format!("p{SEP}{key}{SEP}{site}")
}

fn child_id(kind: &str, key: &str, site: &str, name: &str) -> String {
    format!("{kind}{SEP}{key}{SEP}{site}{SEP}{name}")
}

/// What a row's id names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Named<'a> {
    Key(&'a str),
    Property(&'a str, &'a str),
    Search(&'a str, &'a str, &'a str),
    Page(&'a str, &'a str, &'a str),
    Sitemap(&'a str, &'a str, &'a str),
}

pub fn named(id: &str) -> Option<Named<'_>> {
    let parts: Vec<&str> = id.split(SEP).collect();
    Some(match parts.as_slice() {
        ["k", key] => Named::Key(key),
        ["p", key, site] => Named::Property(key, site),
        ["q", key, site, name] => Named::Search(key, site, name),
        ["g", key, site, name] => Named::Page(key, site, name),
        ["m", key, site, name] => Named::Sitemap(key, site, name),
        _ => return None,
    })
}

// ---- The manifest ----

fn tree(id: &str, title: &str, filters: &[&str], columns: &Value, chart: bool) -> Value {
    let mut components = vec![
        json!({"type": "table", "tree": true}),
        json!({"type": "detail"}),
    ];
    if chart {
        components.push(json!({"type": "chart", "follows": "row"}));
    }
    json!({"id": id, "kind": "table", "title": title, "details": true, "filters": filters,
           "columns": columns, "agents": "read", "components": components})
}

fn ranked_columns(words: &Words, name: &str) -> Value {
    json!([
        {"id": "name", "title": name, "kind": "text", "grow": true},
        {"id": "clicks", "title": words.clicks, "kind": "number"},
        {"id": "impressions", "title": words.impressions, "kind": "number"},
        {"id": "ctr", "title": words.ctr, "kind": "share"},
        {"id": "position", "title": words.position, "kind": "number"},
        {"id": "change", "title": words.change, "kind": "tag"},
        {"id": "moved", "title": words.moved, "kind": "tag"}
    ])
}

fn chart(words: &Words) -> Value {
    json!({"type": "line", "x": {"kind": "time"},
           "y": {"kind": "number", "title": words.clicks, "min": 0}})
}

pub fn manifest(plugin: &Plugin) -> Value {
    let words = plugin.words;
    let mut sites = tree(
        SITES,
        words.sites,
        &words.site_filters,
        &json!([
            {"id": "name", "title": words.property, "kind": "text", "grow": true},
            {"id": "clicks", "title": words.clicks, "kind": "number"},
            {"id": "impressions", "title": words.impressions, "kind": "number"},
            {"id": "ctr", "title": words.ctr, "kind": "share"},
            {"id": "position", "title": words.position, "kind": "number"},
            {"id": "change", "title": words.change, "kind": "tag"},
            {"id": "errors", "title": words.sitemap_errors, "kind": "number"}
        ]),
        true,
    );
    sites["chart"] = chart(words);
    let mut queries = tree(
        QUERIES,
        words.queries,
        &words.ranked_filters,
        &ranked_columns(words, words.search),
        true,
    );
    queries["chart"] = chart(words);
    let mut pages = tree(
        PAGES,
        words.pages,
        &words.ranked_filters,
        &ranked_columns(words, words.page),
        true,
    );
    pages["chart"] = chart(words);
    let sitemaps = tree(
        SITEMAPS,
        words.sitemaps,
        &words.sitemap_filters,
        &json!([
            {"id": "name", "title": words.sitemap, "kind": "text", "grow": true},
            {"id": "kind", "title": words.kind, "kind": "text"},
            {"id": "submitted", "title": words.submitted, "kind": "time"},
            {"id": "downloaded", "title": words.downloaded, "kind": "time"},
            {"id": "pages", "title": words.pages_submitted, "kind": "number"},
            {"id": "errors", "title": words.errors, "kind": "number"},
            {"id": "warnings", "title": words.warnings, "kind": "number"}
        ]),
        false,
    );
    let fields = json!([
        {"id": "name", "label": words.name, "kind": "text", "required": true, "hint": words.name_hint},
        {"id": "key", "label": words.key, "kind": "secret", "required": true, "hint": words.key_hint}
    ]);
    json!({
        "protocol": rpc::PROTOCOL,
        "name": "gsc",
        "title": words.title,
        "version": env!("CARGO_PKG_VERSION"),
        "icon": "G",
        "accent": "blue",
        "views": [
            {"id": KEYS, "kind": "sources", "title": words.keys,
             "components": [sources::component(&fields, &["key"], false)]},
            sites,
            queries,
            pages,
            sitemaps
        ],
        "actions": [
            {"id": "read", "title": words.read_again, "key": "R", "on": "view",
             "views": [KEYS, SITES, QUERIES, PAGES, SITEMAPS]},
            {"id": "open", "title": words.open, "key": "T", "on": "item",
             "views": [SITES, QUERIES, PAGES, SITEMAPS]},
            {"id": "inspect", "title": words.inspect, "key": "i", "on": "item", "views": [PAGES]}
        ],
        "tools": crate::tools::offered(plugin.period)
    })
}

// ---- Rows ----

fn filter_at(filters: &[&str], filter: &str) -> usize {
    filters.iter().position(|one| *one == filter).unwrap_or(0)
}

fn counts(filters: &[&str], count: impl Fn(usize) -> usize) -> BTreeMap<String, usize> {
    filters
        .iter()
        .enumerate()
        .map(|(at, name)| ((*name).to_owned(), count(at)))
        .collect()
}

/// The clicks' change as a tag: none before (new), from none, or the share.
fn change_cell(words: &Words, now: f64, before: Option<f64>) -> (String, Option<&'static str>) {
    match before {
        None => (words.new.to_owned(), Some("blue")),
        Some(before) if before > 0.0 => model::change_tag(model::change(now, before), words.new),
        Some(_) if now <= 0.0 => model::change_tag(Some(0.0), words.new),
        Some(_) => (words.from_none.to_owned(), Some("green")),
    }
}

fn tag(text: &str, color: Option<&str>) -> Value {
    match color {
        Some(color) => json!({"text": text, "color": color}),
        None => json!(text),
    }
}

/// A rounded count, as the tables show clicks and impressions.
#[allow(clippy::cast_possible_truncation)]
fn whole(value: f64) -> i64 {
    value.round() as i64
}

fn number_cells(numbers: &Numbers) -> Value {
    json!({"clicks": whole(numbers.clicks), "impressions": whole(numbers.impressions),
           "ctr": numbers.ctr, "position": model::tenths(numbers.position)})
}

fn ranked_cells(words: &Words, one: &Ranked) -> Value {
    let mut cells = number_cells(&one.now);
    cells["name"] = json!(one.key);
    let (text, color) = change_cell(
        words,
        one.now.clicks,
        one.before.map(|before| before.clicks),
    );
    cells["change"] = tag(&text, color);
    if let Some((text, color)) =
        model::position_tag(one.now.position, one.before.map(|before| before.position))
    {
        cells["moved"] = tag(&text, color);
    }
    cells
}

fn property_cells(words: &Words, property: &Property, name: &str) -> Value {
    let mut cells = number_cells(&property.now);
    cells["name"] = json!(name);
    let (text, color) = change_cell(words, property.now.clicks, Some(property.before.clicks));
    cells["change"] = tag(&text, color);
    cells["errors"] = json!(property.sitemap_errors());
    cells
}

/// A key's row (shown when there are many, or when it could not be read).
fn key_row(words: &Words, name: &str, read: &KeyRead) -> Value {
    let mut cells = json!({"name": name});
    let mut row = json!({"id": key_id(name)});
    if let Some(error) = &read.error {
        cells["change"] = json!({"text": words.not_read, "color": "red"});
        row["tone"] = json!("red");
        cells["name"] = json!(format!("{name}: {error}"));
    } else {
        let sum = |pick: fn(&Numbers) -> f64| {
            read.properties
                .iter()
                .map(|property| pick(&property.now))
                .sum::<f64>()
        };
        cells["clicks"] = json!(whole(sum(|numbers| numbers.clicks)));
        cells["impressions"] = json!(whole(sum(|numbers| numbers.impressions)));
    }
    row["cells"] = cells;
    row
}

/// The keys read, by name: each with whether its row is shown.
fn shown_keys(plugin: &Plugin) -> Vec<(String, KeyRead, bool)> {
    let reads = plugin.reads();
    let many = reads.len() > 1;
    reads
        .into_iter()
        .map(|(name, read)| {
            let shown = many || read.error.is_some();
            (name, read, shown)
        })
        .collect()
}

fn found(query: &str, text: &str) -> bool {
    query.is_empty() || text.to_lowercase().contains(query)
}

pub fn rows(plugin: &Plugin, params: &Value) -> Result<Value> {
    let view = rpc::text(params, "view")?;
    let filter = params.get("filter").and_then(Value::as_str).unwrap_or("");
    let query = params
        .get("query")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_lowercase();
    plugin.read_if_old();
    match view {
        SITES => Ok(site_rows(plugin, filter, &query)),
        QUERIES => Ok(ranked_rows(plugin, QUERIES, filter, &query)),
        PAGES => Ok(ranked_rows(plugin, PAGES, filter, &query)),
        SITEMAPS => Ok(sitemap_rows(plugin, filter, &query)),
        view => bail!("no table {view:?}"),
    }
}

fn site_rows(plugin: &Plugin, filter: &str, query: &str) -> Value {
    let words = plugin.words;
    let at = filter_at(&words.site_filters, filter);
    let kept_by = |property: &Property, at: usize| match at {
        0 => true,
        1 => property.falling(),
        _ => property.sitemap_errors() > 0,
    };
    let keys = shown_keys(plugin);
    let all: Vec<&Property> = keys
        .iter()
        .flat_map(|(_, read, _)| &read.properties)
        .filter(|property| found(query, &property.site.url))
        .collect();
    let counts = counts(&words.site_filters, |at| {
        all.iter().filter(|property| kept_by(property, at)).count()
    });
    let narrowed = at != 0 || !query.is_empty();
    let mut rows = Vec::new();
    for (name, read, shown) in &keys {
        let mut under = Vec::new();
        for property in read
            .properties
            .iter()
            .filter(|property| found(query, &property.site.url) && kept_by(property, at))
        {
            let mut row = json!({"id": property_id(name, &property.site.url),
                                 "cells": property_cells(words, property, &property.site.url)});
            if *shown {
                row["parent"] = json!(key_id(name));
            }
            if property.error.is_some() {
                row["tone"] = json!("yellow");
            }
            under.push(row);
        }
        push_under(
            &mut rows,
            *shown,
            narrowed,
            read,
            key_row(words, name, read),
            under,
        );
    }
    json!({"rows": rows, "counts": counts})
}

/// A key's row (when shown) and the rows under it. Narrowed by a filter or a search, a key with
/// nothing under it is left out, unless it could not be read.
fn push_under(
    rows: &mut Vec<Value>,
    shown: bool,
    narrowed: bool,
    read: &KeyRead,
    key: Value,
    under: Vec<Value>,
) {
    if shown && (!narrowed || !under.is_empty() || read.error.is_some()) {
        rows.push(key);
    }
    rows.extend(under);
}

/// A property's row and its children: narrowed, a property with no child is left out.
fn push_property(under: &mut Vec<Value>, narrowed: bool, property: Value, children: Vec<Value>) {
    if !narrowed || !children.is_empty() {
        under.push(property);
        under.extend(children);
    }
}

fn ranked_of<'a>(property: &'a Property, view: &str) -> &'a [Ranked] {
    if view == QUERIES {
        &property.queries
    } else {
        &property.pages
    }
}

fn ranked_rows(plugin: &Plugin, view: &str, filter: &str, query: &str) -> Value {
    let words = plugin.words;
    let at = filter_at(&words.ranked_filters, filter);
    let kind = if view == QUERIES { "q" } else { "g" };
    let keys = shown_keys(plugin);
    let all: Vec<&Ranked> = keys
        .iter()
        .flat_map(|(_, read, _)| &read.properties)
        .flat_map(|property| ranked_of(property, view))
        .filter(|one| found(query, &one.key))
        .collect();
    let counts = counts(&words.ranked_filters, |at| {
        all.iter().filter(|one| one.kept_by(at)).count()
    });
    let narrowed = at != 0 || !query.is_empty();
    let mut rows = Vec::new();
    for (name, read, shown) in &keys {
        let mut under = Vec::new();
        for property in &read.properties {
            let parent = property_id(name, &property.site.url);
            let mut row = json!({"id": parent,
                                 "cells": property_cells(words, property, &property.site.url)});
            if *shown {
                row["parent"] = json!(key_id(name));
            }
            if property.error.is_some() {
                row["tone"] = json!("yellow");
            }
            let children: Vec<Value> = ranked_of(property, view)
                .iter()
                .filter(|one| found(query, &one.key) && one.kept_by(at))
                .map(|one| {
                    json!({"id": child_id(kind, name, &property.site.url, &one.key),
                           "parent": parent, "cells": ranked_cells(words, one)})
                })
                .collect();
            push_property(&mut under, narrowed, row, children);
        }
        push_under(
            &mut rows,
            *shown,
            narrowed,
            read,
            key_row(words, name, read),
            under,
        );
    }
    json!({"rows": rows, "counts": counts})
}

fn sitemap_rows(plugin: &Plugin, filter: &str, query: &str) -> Value {
    let words = plugin.words;
    let at = filter_at(&words.sitemap_filters, filter);
    let kept_by = |sitemap: &Sitemap, at: usize| at == 0 || sitemap.errors > 0;
    let keys = shown_keys(plugin);
    let all: Vec<&Sitemap> = keys
        .iter()
        .flat_map(|(_, read, _)| &read.properties)
        .flat_map(|property| &property.sitemaps)
        .filter(|sitemap| found(query, &sitemap.path))
        .collect();
    let counts = counts(&words.sitemap_filters, |at| {
        all.iter().filter(|sitemap| kept_by(sitemap, at)).count()
    });
    let narrowed = at != 0 || !query.is_empty();
    let mut rows = Vec::new();
    for (name, read, shown) in &keys {
        let mut under = Vec::new();
        for property in &read.properties {
            let parent = property_id(name, &property.site.url);
            let errors = property.sitemap_errors();
            let mut row = json!({"id": parent, "cells": {"name": property.site.url,
                "pages": property.sitemaps.iter().map(Sitemap::pages).sum::<u64>(),
                "errors": errors,
                "warnings": property.sitemaps.iter().map(|one| one.warnings).sum::<u64>()}});
            if *shown {
                row["parent"] = json!(key_id(name));
            }
            if errors > 0 {
                row["tone"] = json!("red");
            } else if property.error.is_some() {
                row["tone"] = json!("yellow");
            }
            let children: Vec<Value> = property
                .sitemaps
                .iter()
                .filter(|sitemap| found(query, &sitemap.path) && kept_by(sitemap, at))
                .map(|sitemap| sitemap_row(words, name, &property.site.url, &parent, sitemap))
                .collect();
            push_property(&mut under, narrowed, row, children);
        }
        push_under(
            &mut rows,
            *shown,
            narrowed,
            read,
            key_row(words, name, read),
            under,
        );
    }
    json!({"rows": rows, "counts": counts})
}

fn sitemap_row(words: &Words, key: &str, site: &str, parent: &str, sitemap: &Sitemap) -> Value {
    let mut cells = json!({"name": sitemap.path, "kind": sitemap_kind(words, sitemap),
        "pages": sitemap.pages(), "errors": sitemap.errors, "warnings": sitemap.warnings});
    if let Some(at) = sitemap.submitted {
        cells["submitted"] = json!(at);
    }
    if let Some(at) = sitemap.downloaded {
        cells["downloaded"] = json!(at);
    }
    let mut row = json!({"id": child_id("m", key, site, &sitemap.path), "parent": parent,
                         "cells": cells});
    if sitemap.errors > 0 {
        row["tone"] = json!("red");
    } else if sitemap.warnings > 0 {
        row["tone"] = json!("yellow");
    }
    row
}

fn sitemap_kind(words: &Words, sitemap: &Sitemap) -> String {
    let mut kind = if sitemap.index {
        words.index.to_owned()
    } else {
        sitemap.kind.clone()
    };
    if sitemap.pending {
        let _ = write!(kind, " ({})", words.pending);
    }
    kind
}

// ---- The chart ----

/// A day as the chart's x: its first moment, UTC, in milliseconds.
#[allow(clippy::cast_precision_loss)]
fn day_x(day: NaiveDate) -> f64 {
    day.and_hms_opt(0, 0, 0)
        .map_or(0.0, |at| at.and_utc().timestamp_millis() as f64)
}

/// The clicks of each day of the period, and those of the period before laid on the same days.
pub fn day_series(words: &Words, read: &KeyRead, days: &[(NaiveDate, Numbers)]) -> Value {
    let (Some(now), Some(before)) = (read.now, read.before) else {
        return json!({"series": []});
    };
    let length = now.start.signed_duration_since(before.start);
    let mut this = Vec::new();
    let mut last = Vec::new();
    for (day, numbers) in days {
        if *day >= now.start && *day <= now.end {
            this.push([day_x(*day), numbers.clicks]);
        } else if *day >= before.start && *day <= before.end {
            last.push([day_x(*day + length), numbers.clicks]);
        }
    }
    json!({"series": [
        {"id": "now", "title": fill(words.clicks_of, &[("period", &now.text())]), "color": "blue", "points": this},
        {"id": "before", "title": fill(words.clicks_of, &[("period", &before.text())]), "color": "yellow", "points": last}
    ]})
}

/// Rows of the `date` dimension as days and their numbers.
pub fn days_of(rows: &[Row]) -> Vec<(NaiveDate, Numbers)> {
    let mut days: Vec<(NaiveDate, Numbers)> = rows
        .iter()
        .filter_map(|row| {
            let day = NaiveDate::parse_from_str(row.keys.first()?, "%Y-%m-%d").ok()?;
            Some((day, row.numbers))
        })
        .collect();
    days.sort_by_key(|(day, _)| *day);
    days
}

pub fn series(plugin: &Plugin, params: &Value) -> Result<Value> {
    let words = plugin.words;
    let view = rpc::text(params, "view")?;
    if ![SITES, QUERIES, PAGES].contains(&view) {
        bail!("no chart for this view");
    }
    let item = params
        .get("item")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let Some(named) = named(item) else {
        return Ok(json!({"series": []}));
    };
    let (key, site, filter) = match named {
        Named::Property(key, site) => (key, site, None),
        Named::Search(key, site, name) => (key, site, Some(("query", name))),
        Named::Page(key, site, name) => (key, site, Some(("page", name))),
        _ => return Ok(json!({"series": []})),
    };
    let Some((read, property)) = plugin.property(key, site) else {
        return Ok(json!({"series": []}));
    };
    let days = match filter {
        None => property.days.clone(),
        Some((dimension, name)) => days_of(&plugin.days_of(key, site, &read, dimension, name)?),
    };
    Ok(day_series(words, &read, &days))
}

// ---- Details ----

fn field(label: &str, value: impl Into<String>) -> Value {
    json!({"label": label, "value": value.into()})
}

/// `now` against `before`, as a details line: `1,234 (987 before, +25%)`.
fn against(words: &Words, now: f64, before: Option<f64>) -> String {
    match before {
        Some(before) => {
            let (change, _) = model::change_tag(model::change(now, before), words.from_none);
            fill(
                words.against,
                &[
                    ("now", &whole(now).to_string()),
                    ("before", &whole(before).to_string()),
                    ("change", &change),
                ],
            )
        }
        None => whole(now).to_string(),
    }
}

fn number_fields(words: &Words, now: &Numbers, before: Option<&Numbers>) -> Vec<Value> {
    let position = |numbers: &Numbers| format!("{:.1}", numbers.position);
    let ctr = |numbers: &Numbers| format!("{:.1}%", numbers.ctr * 100.0);
    let pair = |now: String, before: Option<String>| match before {
        Some(before) => fill(words.was, &[("now", &now), ("before", &before)]),
        None => now,
    };
    vec![
        field(
            words.clicks,
            against(words, now.clicks, before.map(|one| one.clicks)),
        ),
        field(
            words.impressions,
            against(words, now.impressions, before.map(|one| one.impressions)),
        ),
        field(words.ctr, pair(ctr(now), before.map(ctr))),
        field(words.position, pair(position(now), before.map(position))),
    ]
}

fn write_ranked(text: &mut String, title: &str, all: &[Ranked], most: usize) {
    if all.is_empty() {
        return;
    }
    let _ = writeln!(text, "{title}");
    for one in all.iter().take(most) {
        let _ = writeln!(
            text,
            "  {}  {} · {} · {:.1}",
            one.key,
            whole(one.now.clicks),
            whole(one.now.impressions),
            one.now.position
        );
    }
    text.push('\n');
}

fn write_rows(text: &mut String, title: &str, rows: &[Row], most: usize) {
    if rows.is_empty() {
        return;
    }
    let _ = writeln!(text, "{title}");
    for row in rows.iter().take(most) {
        let _ = writeln!(
            text,
            "  {}  {} · {} · {:.1}",
            row.keys.join(" · "),
            whole(row.numbers.clicks),
            whole(row.numbers.impressions),
            row.numbers.position
        );
    }
    text.push('\n');
}

pub fn row(plugin: &Plugin, params: &Value) -> Result<Value> {
    let words = plugin.words;
    let id = rpc::text(params, "id")?;
    let gone = || anyhow!("{}", words.gone);
    match named(id).ok_or_else(gone)? {
        Named::Key(key) => {
            let reads = plugin.reads();
            let read = reads.get(key).ok_or_else(gone)?;
            let mut fields = vec![field(words.read_at, when_text(read.at))];
            if let Some(error) = &read.error {
                fields.push(field(words.error, error.clone()));
            }
            fields.push(field(words.properties, read.properties.len().to_string()));
            Ok(json!({"title": key, "fields": fields}))
        }
        Named::Property(key, site) => {
            let (read, property) = plugin.property(key, site).ok_or_else(gone)?;
            Ok(property_details(words, &read, &property))
        }
        Named::Search(key, site, name) => {
            let (read, property) = plugin.property(key, site).ok_or_else(gone)?;
            let one = property
                .queries
                .iter()
                .find(|one| one.key == name)
                .ok_or_else(gone)?;
            let mut text = String::new();
            for (title, dimension) in [
                (words.its_pages, "page"),
                (words.countries, "country"),
                (words.devices, "device"),
            ] {
                match plugin.asked_rows(key, site, &read, dimension, ("query", name)) {
                    Ok(rows) => write_rows(&mut text, title, &rows, 10),
                    Err(error) => {
                        let _ = writeln!(text, "{title}: {error}\n");
                    }
                }
            }
            write_days(plugin, &mut text, key, site, &read, ("query", name));
            Ok(
                json!({"title": name, "fields": ranked_fields(words, &property, one),
                      "text": text.trim_end()}),
            )
        }
        Named::Page(key, site, name) => {
            let (read, property) = plugin.property(key, site).ok_or_else(gone)?;
            let one = property
                .pages
                .iter()
                .find(|one| one.key == name)
                .ok_or_else(gone)?;
            let mut text = String::new();
            if let Some(inspected) = plugin.inspected(key, site, name) {
                text.push_str(&inspected);
                text.push('\n');
            }
            match plugin.asked_rows(key, site, &read, "query", ("page", name)) {
                Ok(rows) => write_rows(&mut text, words.its_searches, &rows, 20),
                Err(error) => {
                    let _ = writeln!(text, "{}: {error}\n", words.its_searches);
                }
            }
            write_days(plugin, &mut text, key, site, &read, ("page", name));
            Ok(
                json!({"title": name, "fields": ranked_fields(words, &property, one),
                      "text": text.trim_end()}),
            )
        }
        Named::Sitemap(key, site, path) => {
            let (_, property) = plugin.property(key, site).ok_or_else(gone)?;
            let sitemap = property
                .sitemaps
                .iter()
                .find(|one| one.path == path)
                .ok_or_else(gone)?;
            Ok(json!({"title": path, "fields": sitemap_fields(words, sitemap)}))
        }
    }
}

fn ranked_fields(words: &Words, property: &Property, one: &Ranked) -> Vec<Value> {
    let mut fields = vec![field(words.property, property.site.url.clone())];
    fields.extend(number_fields(words, &one.now, one.before.as_ref()));
    if one.before.is_none() {
        fields.push(field(words.change, words.new_text));
    }
    fields
}

/// The days of something, as numbers: the period's, newest first.
fn write_days(
    plugin: &Plugin,
    text: &mut String,
    key: &str,
    site: &str,
    read: &KeyRead,
    filter: (&str, &str),
) {
    let words = plugin.words;
    let Some(now) = read.now else {
        return;
    };
    match plugin.days_of(key, site, read, filter.0, filter.1) {
        Ok(rows) => {
            let _ = writeln!(text, "{}", words.its_days);
            for (day, numbers) in days_of(&rows)
                .iter()
                .rev()
                .filter(|(day, _)| *day >= now.start)
            {
                let _ = writeln!(
                    text,
                    "  {day}  {} · {} · {:.1}",
                    whole(numbers.clicks),
                    whole(numbers.impressions),
                    numbers.position
                );
            }
        }
        Err(error) => {
            let _ = writeln!(text, "{}: {error}", words.its_days);
        }
    }
}

fn property_details(words: &Words, read: &KeyRead, property: &Property) -> Value {
    let mut fields = vec![field(words.permission, property.site.permission.clone())];
    if let (Some(now), Some(before)) = (read.now, read.before) {
        fields.push(field(words.period, now.text()));
        fields.push(field(words.period_before, before.text()));
    }
    fields.extend(number_fields(words, &property.now, Some(&property.before)));
    fields.push(field(
        words.sitemap_errors,
        property.sitemap_errors().to_string(),
    ));
    fields.push(field(words.read_at, when_text(read.at)));
    if let Some(error) = &property.error {
        fields.push(field(words.error, error.clone()));
    }
    let mut text = String::new();
    let _ = writeln!(text, "{}\n", words.columns_are);
    write_ranked(&mut text, words.top_searches, &property.queries, 10);
    write_ranked(&mut text, words.top_pages, &property.pages, 10);
    write_ranked(&mut text, words.countries, &property.countries, 10);
    write_ranked(&mut text, words.devices, &property.devices, 10);
    json!({"title": property.site.url, "fields": fields, "text": text.trim_end()})
}

fn sitemap_fields(words: &Words, sitemap: &Sitemap) -> Vec<Value> {
    let mut fields = vec![
        field(words.sitemap, sitemap.path.clone()),
        field(words.kind, sitemap_kind(words, sitemap)),
    ];
    if let Some(at) = sitemap.submitted {
        fields.push(field(words.submitted, when_text(at)));
    }
    if let Some(at) = sitemap.downloaded {
        fields.push(field(words.downloaded, when_text(at)));
    }
    fields.push(field(words.errors, sitemap.errors.to_string()));
    fields.push(field(words.warnings, sitemap.warnings.to_string()));
    for (kind, count) in &sitemap.contents {
        fields.push(field(
            &fill(words.submitted_of, &[("kind", kind)]),
            count.to_string(),
        ));
    }
    fields
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_name_what_they_are_of() {
        let id = child_id("q", "mine", "sc-domain:made-up.example", "made up search");
        assert_eq!(
            named(&id),
            Some(Named::Search(
                "mine",
                "sc-domain:made-up.example",
                "made up search"
            ))
        );
        assert_eq!(
            named(&property_id("mine", "https://made-up.example/")),
            Some(Named::Property("mine", "https://made-up.example/"))
        );
        assert_eq!(named("x"), None);
    }

    #[test]
    fn the_period_before_is_laid_on_the_same_days() {
        let date = |text: &str| NaiveDate::parse_from_str(text, "%Y-%m-%d").expect("a date");
        let (now, before) = model::Period::of(date("2026-12-11"), 2);
        let read = KeyRead {
            now: Some(now),
            before: Some(before),
            ..KeyRead::default()
        };
        let clicks = |clicks: f64| Numbers {
            clicks,
            ..Numbers::default()
        };
        let days = [
            (date("2026-12-08"), clicks(1.0)),
            (date("2026-12-09"), clicks(2.0)),
            (date("2026-12-10"), clicks(3.0)),
            (date("2026-12-11"), clicks(4.0)),
        ];
        let series = day_series(Words::of(false), &read, &days);
        assert_eq!(
            series["series"][0]["points"],
            json!([
                [day_x(date("2026-12-10")), 3.0],
                [day_x(date("2026-12-11")), 4.0]
            ])
        );
        assert_eq!(
            series["series"][1]["points"],
            json!([
                [day_x(date("2026-12-10")), 1.0],
                [day_x(date("2026-12-11")), 2.0]
            ])
        );
        assert_eq!(
            series["series"][0]["title"],
            "Clicks, 2026-12-10 – 2026-12-11"
        );
    }
}
