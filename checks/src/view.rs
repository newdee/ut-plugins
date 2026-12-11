//! What the window shows: the manifest, the rows of each view, a row's details, the numbers
//! above the checks and the chart below them.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use anyhow::{Result, bail};
use serde_json::{Value, json};
use ut_plugin_kit::rpc;
use ut_plugin_kit::sources;
use ut_plugin_kit::text::fill;

use crate::history::{History, Registration, Served};
use crate::model::{Check, Kind, SEP};
use crate::tls::{self, Certificate};
use crate::words::Words;
use crate::{CERTIFICATES, CHECKS, DOMAINS, EXPIRING_DAYS, LIST, Plugin, URGENT_DAYS, now_millis};

/// `millis` as a moment, in the machine's time.
pub fn when_text(millis: i64) -> String {
    chrono::DateTime::from_timestamp_millis(millis)
        .map(|at| {
            at.with_timezone(&chrono::Local)
                .format("%Y-%m-%d %H:%M:%S")
                .to_string()
        })
        .unwrap_or_default()
}

/// How long `millis` lasted: `4m`, `2h 5m`, `3d 1h`.
pub fn lasted(millis: i64) -> String {
    let minutes = millis.max(0) / 60_000;
    match minutes {
        0 => format!("{}s", millis.max(0) / 1000),
        1..60 => format!("{minutes}m"),
        60..1440 => format!("{}h {}m", minutes / 60, minutes % 60),
        _ => format!("{}d {}h", minutes / 1440, minutes % 1440 / 60),
    }
}

fn check_id(name: &str) -> String {
    format!("c{SEP}{name}")
}

/// Days left as a colored tag: yellow under 30, red under 7 (or not trusted).
fn days_tag(days: i64, red: bool) -> Value {
    let color = if red || days < URGENT_DAYS {
        "red"
    } else if days < EXPIRING_DAYS {
        "yellow"
    } else {
        "green"
    };
    json!({"text": days.to_string(), "color": color})
}

/// A check's domain as read: its registration and days left.
fn domain_of<'a>(check: &Check, history: &'a History) -> Option<(String, &'a Registration)> {
    let domain = crate::domains::registrable(&check.host_name()?)?;
    let registration = history.domains.get(&domain)?;
    Some((domain, registration))
}

fn domain_days(check: &Check, history: &History, now: i64) -> Option<i64> {
    let (_, registration) = domain_of(check, history)?;
    registration
        .domain
        .as_ref()
        .and_then(|domain| domain.ends)
        .map(|ends| tls::days_left(ends, now))
}

/// A check's certificate as last served.
fn served_of<'a>(check: &Check, history: &'a History) -> Option<&'a Served> {
    if !check.has_certificate() {
        return None;
    }
    let (host, port) = check.host_port()?;
    history.certificates.get(&format!("{host}:{port}"))
}

/// A check's state in words and its color: up, down, slow, not checked yet; a domain's by its end.
pub fn state_word(
    words: &Words,
    check: &Check,
    history: &History,
    slow_ms: u64,
    now: i64,
) -> (String, &'static str) {
    if check.kind == Kind::Domain {
        return match domain_days(check, history, now) {
            Some(days) if days < 0 => (words.down.to_owned(), "red"),
            Some(_) => (words.up.to_owned(), "green"),
            None if domain_of(check, history).is_some() => (words.unknown.to_owned(), "yellow"),
            None => (words.unchecked.to_owned(), "faint"),
        };
    }
    match history
        .checks
        .get(&check.name)
        .and_then(|kept| kept.last.as_ref())
    {
        None => (words.unchecked.to_owned(), "faint"),
        Some(last) if !last.up => (words.down.to_owned(), "red"),
        Some(last) if last.millis.is_some_and(|millis| millis > slow_ms) => {
            (words.slow.to_owned(), "yellow")
        }
        Some(_) => (words.up.to_owned(), "green"),
    }
}

/// What a check's row shows, and what its filters ask of it.
struct Facts {
    state: &'static str,
    cert_days: Option<i64>,
    untrusted: bool,
    domain_days: Option<i64>,
}

impl Facts {
    fn of(plugin: &Plugin, check: &Check, history: &History, now: i64) -> Self {
        let (_, state) = state_word(plugin.words, check, history, plugin.slow_ms, now);
        let served = served_of(check, history);
        Self {
            state,
            cert_days: served
                .and_then(|served| served.chain.certificates.first())
                .map(|leaf| tls::days_left(leaf.not_after, now)),
            untrusted: served.is_some_and(|served| served.chain.untrusted.is_some()),
            domain_days: domain_days(check, history, now),
        }
    }

    fn expiring(&self) -> bool {
        self.cert_days.is_some_and(|days| days < EXPIRING_DAYS)
            || self.domain_days.is_some_and(|days| days < EXPIRING_DAYS)
    }

    /// Whether it is shown by filter `at`: all, trouble, down, expiring.
    fn kept_by(&self, at: usize) -> bool {
        match at {
            0 => true,
            1 => matches!(self.state, "red" | "yellow") || self.untrusted || self.expiring(),
            2 => self.state == "red",
            _ => self.expiring(),
        }
    }
}

// ---- The manifest ----

fn tree(id: &str, title: &str, filters: &[&str], columns: &Value) -> Value {
    json!({"id": id, "kind": "table", "title": title, "details": true, "filters": filters,
           "columns": columns, "agents": "read",
           "components": [{"type": "table", "tree": true}, {"type": "detail"}]})
}

fn form_fields(words: &Words) -> Value {
    json!([
        {"id": "name", "label": words.name, "kind": "text", "required": true},
        {"id": "kind", "label": words.kind, "kind": "choice", "choices": Kind::ALL, "value": "http", "required": true},
        {"id": "target", "label": words.target, "kind": "text", "required": true, "hint": words.target_hint},
        {"id": "group", "label": words.group, "kind": "text", "hint": words.group_hint},
        {"id": "method", "label": words.method, "kind": "choice", "choices": ["GET", "HEAD"], "value": "GET"},
        {"id": "expect", "label": words.expect, "kind": "text", "value": "200-399", "hint": words.expect_hint},
        {"id": "contains", "label": words.contains, "kind": "text", "hint": words.contains_hint},
        {"id": "header", "label": words.header, "kind": "secret", "hint": words.header_hint},
        {"id": "every", "label": words.every, "kind": "text", "value": "60", "hint": words.every_hint},
        {"id": "timeout", "label": words.timeout, "kind": "text", "value": "10", "hint": words.timeout_hint},
        {"id": "insecure", "label": words.insecure, "kind": "choice", "choices": ["no", "yes"], "value": "no",
         "hint": words.insecure_hint}
    ])
}

pub fn manifest(plugin: &Plugin) -> Value {
    let words = plugin.words;
    let editable = [
        "kind", "target", "group", "method", "expect", "contains", "header", "every", "timeout",
        "insecure",
    ];
    let mut checks = tree(
        CHECKS,
        words.checks,
        &words.check_filters,
        &json!([
            {"id": "name", "title": words.name, "kind": "text", "grow": true},
            {"id": "kind", "title": words.kind, "kind": "text"},
            {"id": "target", "title": words.target, "kind": "text"},
            {"id": "state", "title": words.state, "kind": "tag"},
            {"id": "code", "title": words.code, "kind": "number"},
            {"id": "time", "title": words.time, "kind": "number"},
            {"id": "up", "title": words.up_day, "kind": "share"},
            {"id": "cert", "title": words.cert, "kind": "tag"},
            {"id": "domain", "title": words.domain, "kind": "tag"},
            {"id": "checked", "title": words.checked, "kind": "time"}
        ]),
    );
    if let Some(components) = checks["components"].as_array_mut() {
        components.insert(0, json!({"type": "stats"}));
        components.push(json!({"type": "chart", "follows": "row"}));
    }
    checks["chart"] = json!({"type": "line", "x": {"kind": "time"},
                             "y": {"kind": "duration", "title": words.time, "min": 0},
                             "ranges": ["24h", "6h", "1h"]});
    let certificates = tree(
        CERTIFICATES,
        words.certificates,
        &words.certificate_filters,
        &json!([
            {"id": "name", "title": words.subject, "kind": "text", "grow": true},
            {"id": "issuer", "title": words.issuer, "kind": "text"},
            {"id": "ends", "title": words.ends, "kind": "text"},
            {"id": "days", "title": words.days, "kind": "tag"},
            {"id": "key", "title": words.key, "kind": "text"},
            {"id": "trusted", "title": words.trusted, "kind": "tag"}
        ]),
    );
    let mut domains = tree(
        DOMAINS,
        words.domains,
        &words.domain_filters,
        &json!([
            {"id": "name", "title": words.domain, "kind": "text", "grow": true},
            {"id": "registrar", "title": words.registrar, "kind": "text"},
            {"id": "ends", "title": words.ends, "kind": "text"},
            {"id": "days", "title": words.days, "kind": "tag"},
            {"id": "statuses", "title": words.statuses, "kind": "text"},
            {"id": "from", "title": words.from, "kind": "text"},
            {"id": "read", "title": words.read, "kind": "time"}
        ]),
    );
    domains["components"] = json!([{"type": "table"}, {"type": "detail"}]);
    json!({
        "protocol": rpc::PROTOCOL,
        "name": "checks",
        "title": words.title,
        "version": env!("CARGO_PKG_VERSION"),
        "icon": "✓",
        "accent": "green",
        "views": [
            {"id": LIST, "kind": "sources", "title": words.checks,
             "components": [sources::component(&form_fields(words), &editable, false)]},
            checks,
            certificates,
            domains
        ],
        "actions": [
            {"id": "check_now", "title": words.check_now, "key": "c", "on": "item", "views": [CHECKS], "many": true},
            {"id": "open", "title": words.open, "key": "T", "on": "item", "views": [CHECKS]},
            {"id": "check_all", "title": words.check_all, "key": "R", "on": "view", "views": [LIST, CHECKS, CERTIFICATES]},
            {"id": "read_domains", "title": words.read_domains, "key": "R", "on": "view", "views": [DOMAINS]}
        ]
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

pub fn rows(plugin: &Plugin, params: &Value) -> Result<Value> {
    let view = rpc::text(params, "view")?;
    let filter = params.get("filter").and_then(Value::as_str).unwrap_or("");
    let query = params
        .get("query")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_lowercase();
    let history = plugin.kept();
    let now = now_millis();
    match view {
        CHECKS => Ok(check_rows(plugin, &history, filter, &query, now)),
        CERTIFICATES => Ok(certificate_rows(plugin, &history, filter, &query, now)),
        DOMAINS => Ok(domain_rows(plugin, &history, filter, &query, now)),
        view => bail!("no table {view:?}"),
    }
}

fn check_rows(plugin: &Plugin, history: &History, filter: &str, query: &str, now: i64) -> Value {
    let words = plugin.words;
    let at = filter_at(&words.check_filters, filter);
    let checks: Vec<(Check, Facts)> = plugin
        .checks()
        .into_iter()
        .filter(|check| {
            query.is_empty()
                || check.name.to_lowercase().contains(query)
                || check.target.to_lowercase().contains(query)
                || check.group.to_lowercase().contains(query)
        })
        .map(|check| {
            let facts = Facts::of(plugin, &check, history, now);
            (check, facts)
        })
        .collect();
    let counts = counts(&words.check_filters, |at| {
        checks.iter().filter(|(_, facts)| facts.kept_by(at)).count()
    });
    let mut groups: BTreeMap<String, Vec<&(Check, Facts)>> = BTreeMap::new();
    for one in checks.iter().filter(|(_, facts)| facts.kept_by(at)) {
        groups.entry(one.0.group.clone()).or_default().push(one);
    }
    let mut rows = Vec::new();
    // The groups first, by name; the checks in none after them.
    let ordered = groups
        .iter()
        .filter(|(group, _)| !group.is_empty())
        .chain(groups.iter().filter(|(group, _)| group.is_empty()));
    for (group, members) in ordered {
        let parent = (!group.is_empty()).then(|| format!("g{SEP}{group}"));
        if let Some(parent) = &parent {
            let up = members
                .iter()
                .filter(|(_, facts)| facts.state == "green")
                .count();
            let down = members
                .iter()
                .filter(|(_, facts)| facts.state == "red")
                .count();
            let mut row = json!({"id": parent, "cells": {"name": group,
                "state": format!("{up}/{} {}", members.len(), words.up)}});
            if down > 0 {
                row["tone"] = json!("red");
            }
            rows.push(row);
        }
        for (check, facts) in members {
            let mut row = json!({"id": check_id(&check.name), "cells": check_cells(plugin, check, facts, history, now)});
            if let Some(parent) = &parent {
                row["parent"] = json!(parent);
            }
            match facts.state {
                "red" => row["tone"] = json!("red"),
                "yellow" => row["tone"] = json!("yellow"),
                _ => {}
            }
            rows.push(row);
        }
    }
    json!({"rows": rows, "counts": counts})
}

fn check_cells(
    plugin: &Plugin,
    check: &Check,
    facts: &Facts,
    history: &History,
    now: i64,
) -> Value {
    let (state, color) = state_word(plugin.words, check, history, plugin.slow_ms, now);
    let state = if color == "faint" {
        json!(state)
    } else {
        json!({"text": state, "color": color})
    };
    let mut cells = json!({"name": check.name, "kind": check.kind.name(), "target": check.target, "state": state});
    if let Some(kept) = history.checks.get(&check.name) {
        if let Some(last) = &kept.last {
            cells["checked"] = json!(last.at);
            if let Some(code) = last.code {
                cells["code"] = json!(code);
            }
            if let Some(millis) = last.millis {
                cells["time"] = json!(millis);
            }
        }
        if let Some(share) = kept.up_share(now) {
            cells["up"] = json!(share);
        }
    }
    if let Some(days) = facts.cert_days {
        cells["cert"] = days_tag(days, facts.untrusted);
    }
    if let Some(days) = facts.domain_days {
        cells["domain"] = days_tag(days, false);
    }
    if check.kind == Kind::Domain
        && let Some((_, registration)) = domain_of(check, history)
    {
        cells["checked"] = json!(registration.at);
    }
    cells
}

fn certificate_rows(
    plugin: &Plugin,
    history: &History,
    filter: &str,
    query: &str,
    now: i64,
) -> Value {
    let words = plugin.words;
    let at = filter_at(&words.certificate_filters, filter);
    let places: Vec<(String, &Served)> = plugin
        .checks()
        .iter()
        .filter_map(|check| {
            let (host, port) = check.host_port().filter(|_| check.has_certificate())?;
            let place = format!("{host}:{port}");
            let served = history.certificates.get(&place)?;
            Some((place, served))
        })
        .collect::<BTreeMap<_, _>>()
        .into_iter()
        .filter(|(place, served)| {
            query.is_empty()
                || place.to_lowercase().contains(query)
                || served
                    .chain
                    .certificates
                    .iter()
                    .any(|cert| cert.subject.to_lowercase().contains(query))
        })
        .collect();
    let leaf_days = |served: &Served| {
        served
            .chain
            .certificates
            .first()
            .map(|leaf| tls::days_left(leaf.not_after, now))
    };
    let kept_by = |served: &Served, at: usize| match at {
        0 => true,
        1 => leaf_days(served).is_some_and(|days| days < EXPIRING_DAYS),
        _ => served.chain.untrusted.is_some(),
    };
    let counts = counts(&words.certificate_filters, |at| {
        places
            .iter()
            .filter(|(_, served)| kept_by(served, at))
            .count()
    });
    let mut rows = Vec::new();
    for (place, served) in places.iter().filter(|(_, served)| kept_by(served, at)) {
        let parent = format!("h{SEP}{place}");
        let trusted = match &served.chain.untrusted {
            None => json!({"text": words.yes, "color": "green"}),
            Some(why) => json!({"text": format!("{}: {why}", words.no), "color": "red"}),
        };
        let mut cells = json!({"name": place, "trusted": trusted,
                               "issuer": fill(words.chain_of, &[("count", &served.chain.certificates.len().to_string())])});
        if let Some(leaf) = served.chain.certificates.first() {
            cells["ends"] = json!(day_text(leaf.not_after));
            cells["days"] = days_tag(
                tls::days_left(leaf.not_after, now),
                served.chain.untrusted.is_some(),
            );
        }
        let mut row = json!({"id": parent, "cells": cells});
        if served.chain.untrusted.is_some() {
            row["tone"] = json!("red");
        }
        rows.push(row);
        for (index, cert) in served.chain.certificates.iter().enumerate() {
            rows.push(json!({"id": format!("x{SEP}{place}{SEP}{index}"), "parent": parent,
                             "cells": {"name": cert.subject, "issuer": cert.issuer, "ends": day_text(cert.not_after),
                                       "days": days_tag(tls::days_left(cert.not_after, now), false), "key": cert.key}}));
        }
    }
    json!({"rows": rows, "counts": counts})
}

/// A day, as the tables show an end date.
fn day_text(millis: i64) -> String {
    chrono::DateTime::from_timestamp_millis(millis)
        .map(|at| at.format("%Y-%m-%d").to_string())
        .unwrap_or_default()
}

fn domain_rows(plugin: &Plugin, history: &History, filter: &str, query: &str, now: i64) -> Value {
    let words = plugin.words;
    let at = filter_at(&words.domain_filters, filter);
    let names = Plugin::domain_names(&plugin.checks());
    let found: Vec<(&String, Option<&Registration>)> = names
        .keys()
        .filter(|name| query.is_empty() || name.contains(query))
        .map(|name| (name, history.domains.get(name)))
        .collect();
    let days_of = |registration: Option<&Registration>| {
        registration
            .and_then(|known| known.domain.as_ref())
            .and_then(|domain| domain.ends)
            .map(|ends| tls::days_left(ends, now))
    };
    let kept_by = |registration: Option<&Registration>, at: usize| match at {
        0 => true,
        1 => days_of(registration).is_some_and(|days| days < EXPIRING_DAYS),
        _ => registration.is_some() && days_of(registration).is_none(),
    };
    let counts = counts(&words.domain_filters, |at| {
        found
            .iter()
            .filter(|(_, known)| kept_by(*known, at))
            .count()
    });
    let rows: Vec<Value> = found
        .iter()
        .filter(|(_, known)| kept_by(*known, at))
        .map(|(name, known)| {
            let mut cells = json!({"name": name});
            if let Some(known) = known {
                cells["read"] = json!(known.at);
                if let Some(domain) = &known.domain {
                    cells["registrar"] = json!(domain.registrar);
                    cells["statuses"] = json!(domain.statuses.join(", "));
                    cells["from"] = json!(domain.from);
                    if let Some(ends) = domain.ends {
                        cells["ends"] = json!(day_text(ends));
                        cells["days"] = days_tag(tls::days_left(ends, now), false);
                    }
                }
            }
            let mut row = json!({"id": format!("d{SEP}{name}"), "cells": cells});
            if known.is_some_and(|known| known.domain.is_none() && known.error.is_some()) {
                row["tone"] = json!("yellow");
            }
            row
        })
        .collect();
    json!({"rows": rows, "counts": counts})
}

// ---- Numbers and the chart ----

pub fn stats(plugin: &Plugin, params: &Value) -> Result<Value> {
    let words = plugin.words;
    if rpc::text(params, "view")? != CHECKS {
        bail!("no numbers for this view");
    }
    let history = plugin.kept();
    let now = now_millis();
    let facts: Vec<Facts> = plugin
        .checks()
        .iter()
        .map(|check| Facts::of(plugin, check, &history, now))
        .collect();
    let up = facts.iter().filter(|facts| facts.state == "green").count();
    let down = facts.iter().filter(|facts| facts.state == "red").count();
    let expiring = facts.iter().filter(|facts| facts.expiring()).count();
    let toned = |label: &str, value: usize, tone: &str| {
        let mut stat = json!({"label": label, "value": value, "kind": "number"});
        if value > 0 {
            stat["tone"] = json!(tone);
        }
        stat
    };
    Ok(json!({"stats": [
        {"label": words.checks, "value": facts.len(), "kind": "number"},
        toned(words.up, up, "green"),
        toned(words.down, down, "red"),
        toned(words.expiring, expiring, "yellow")
    ]}))
}

impl Plugin {
    /// How many checks are down, and how many expiring.
    pub fn trouble_counts(&self) -> (usize, usize) {
        let history = self.kept();
        let now = now_millis();
        let facts: Vec<Facts> = self
            .checks()
            .iter()
            .map(|check| Facts::of(self, check, &history, now))
            .collect();
        (
            facts.iter().filter(|facts| facts.state == "red").count(),
            facts.iter().filter(|facts| facts.expiring()).count(),
        )
    }
}

pub fn series(plugin: &Plugin, params: &Value) -> Result<Value> {
    let words = plugin.words;
    if rpc::text(params, "view")? != CHECKS {
        bail!("no chart for this view");
    }
    let item = params
        .get("item")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let Some(name) = item.strip_prefix(&format!("c{SEP}")) else {
        return Ok(json!({"series": []}));
    };
    let history = plugin.kept();
    let Some(kept) = history.checks.get(name) else {
        return Ok(json!({"series": []}));
    };
    let from = params
        .get("from")
        .and_then(Value::as_i64)
        .unwrap_or(i64::MIN);
    let to = params.get("to").and_then(Value::as_i64).unwrap_or(i64::MAX);
    #[allow(clippy::cast_precision_loss)]
    let points: Vec<[f64; 2]> = kept
        .points
        .iter()
        .filter(|point| point.at >= from && point.at <= to)
        .filter_map(|point| {
            point
                .millis
                .filter(|_| point.up)
                .map(|millis| [point.at as f64, millis as f64])
        })
        .collect();
    #[allow(clippy::cast_precision_loss)]
    let marks: Vec<Value> = kept
        .changes
        .iter()
        .filter(|change| change.at >= from && change.at <= to)
        .map(|change| {
            json!({"x": change.at as f64, "text": if change.up { words.up } else { words.down },
                   "color": if change.up { "green" } else { "red" }})
        })
        .collect();
    Ok(json!({"series": [{"id": name, "title": words.time, "points": points}], "marks": marks}))
}

// ---- Details ----

pub fn row(plugin: &Plugin, params: &Value) -> Result<Value> {
    let view = rpc::text(params, "view")?;
    let id = rpc::text(params, "id")?;
    let history = plugin.kept();
    let now = now_millis();
    let parts: Vec<&str> = id.split(SEP).collect();
    match (view, parts.as_slice()) {
        (CHECKS | LIST, ["c", name] | [name]) => check_details(plugin, &history, name, now),
        (CHECKS, ["g", group]) => Ok(json!({"title": group, "fields": []})),
        (CERTIFICATES, ["h", place]) => {
            let served = history
                .certificates
                .get(*place)
                .ok_or_else(|| anyhow::anyhow!("{}", plugin.words.gone))?;
            let mut text = String::new();
            write_chain(plugin.words, &mut text, served, now);
            Ok(json!({"title": place, "fields": [], "text": text}))
        }
        (CERTIFICATES, ["x", place, index]) => {
            let served = history
                .certificates
                .get(*place)
                .ok_or_else(|| anyhow::anyhow!("{}", plugin.words.gone))?;
            let cert = index
                .parse::<usize>()
                .ok()
                .and_then(|at| served.chain.certificates.get(at))
                .ok_or_else(|| anyhow::anyhow!("{}", plugin.words.gone))?;
            Ok(
                json!({"title": cert.subject, "fields": certificate_fields(plugin.words, cert, now)}),
            )
        }
        (DOMAINS, ["d", name]) => {
            let mut text = String::new();
            let fields = match history.domains.get(*name) {
                Some(known) => write_domain(plugin.words, &mut text, known, now),
                None => vec![field(plugin.words.state, plugin.words.unchecked)],
            };
            Ok(json!({"title": name, "fields": fields, "text": text}))
        }
        _ => bail!("{}", plugin.words.gone),
    }
}

fn field(label: &str, value: impl Into<String>) -> Value {
    json!({"label": label, "value": value.into()})
}

fn check_details(plugin: &Plugin, history: &History, name: &str, now: i64) -> Result<Value> {
    let words = plugin.words;
    let check = plugin
        .checks()
        .into_iter()
        .find(|one| one.name == name)
        .ok_or_else(|| anyhow::anyhow!("{}", words.gone))?;
    let (state, _) = state_word(words, &check, history, plugin.slow_ms, now);
    let mut fields = vec![
        field(words.kind, check.kind.name()),
        field(words.target, check.target.clone()),
        field(words.state, state),
    ];
    if !check.group.is_empty() {
        fields.push(field(words.group, check.group.clone()));
    }
    let kept = history.checks.get(name);
    if let Some(last) = kept.and_then(|kept| kept.last.as_ref()) {
        fields.push(field(words.checked, when_text(last.at)));
        if !last.said.is_empty() {
            fields.push(field(words.said, last.said.clone()));
        }
        if let Some(millis) = last.millis {
            fields.push(field(words.time, millis.to_string()));
        }
        if last.redirects > 0 {
            fields.push(field(words.redirects, last.redirects.to_string()));
        }
        if let Some(url) = &last.final_url {
            fields.push(field(words.final_url, url.clone()));
        }
        if let Some(error) = &last.error {
            fields.push(field(words.error, error.clone()));
        }
    }
    let mut text = String::new();
    if let Some(served) = served_of(&check, history) {
        write_chain(words, &mut text, served, now);
    }
    if let Some((domain, known)) = domain_of(&check, history) {
        let _ = writeln!(text, "{}: {domain}", words.domain);
        for one in write_domain(words, &mut String::new(), known, now) {
            let _ = writeln!(
                text,
                "  {}: {}",
                one["label"].as_str().unwrap_or_default(),
                one["value"].as_str().unwrap_or_default()
            );
        }
        text.push('\n');
    }
    if let Some(kept) = kept.filter(|kept| !kept.changes.is_empty()) {
        let _ = writeln!(text, "{}", words.changes);
        let mut down_at: Option<i64> = None;
        for change in &kept.changes {
            if change.up {
                let at = when_text(change.at);
                let line = match down_at {
                    Some(down) => fill(
                        words.up_at,
                        &[("at", &at), ("for", &lasted(change.at - down))],
                    ),
                    None => fill(words.up_again_at, &[("at", &at)]),
                };
                let _ = writeln!(text, "  {line}");
            } else {
                down_at = Some(change.at);
                let _ = writeln!(
                    text,
                    "  {}",
                    fill(words.down_at, &[("at", &when_text(change.at))])
                );
            }
        }
    }
    Ok(json!({"title": check.name, "fields": fields, "text": text.trim_end()}))
}

fn certificate_fields(words: &Words, cert: &Certificate, now: i64) -> Vec<Value> {
    let mut fields = vec![
        field(words.subject, cert.subject.clone()),
        field(words.issuer, cert.issuer.clone()),
        field(words.not_before, when_text(cert.not_before)),
        field(words.ends, when_text(cert.not_after)),
        field(words.days, tls::days_left(cert.not_after, now).to_string()),
        field(words.key, cert.key.clone()),
        field(words.serial, cert.serial.clone()),
        field(words.fingerprint, cert.sha256.clone()),
    ];
    if !cert.names.is_empty() {
        fields.push(field(words.covers, cert.names.join(", ")));
    }
    if !cert.key_usage.is_empty() {
        fields.push(field(words.usage, cert.key_usage.join(", ")));
    }
    fields
}

fn write_chain(words: &Words, text: &mut String, served: &Served, now: i64) {
    let _ = writeln!(text, "{}", words.cert);
    let _ = writeln!(text, "  {}: {}", words.checked, when_text(served.at));
    if !served.chain.version.is_empty() {
        let _ = writeln!(text, "  {}: {}", words.tls_version, served.chain.version);
    }
    match &served.chain.untrusted {
        None => {
            let _ = writeln!(text, "  {}: {}", words.trusted, words.yes);
        }
        Some(why) => {
            let _ = writeln!(text, "  {}: {}", words.trusted, words.no);
            let _ = writeln!(text, "  {}: {why}", words.why_not);
        }
    }
    for cert in &served.chain.certificates {
        let _ = writeln!(text);
        for one in certificate_fields(words, cert, now) {
            let _ = writeln!(
                text,
                "  {}: {}",
                one["label"].as_str().unwrap_or_default(),
                one["value"].as_str().unwrap_or_default()
            );
        }
    }
    text.push('\n');
}

/// A domain's fields; its WHOIS lines and error go to `text`.
fn write_domain(words: &Words, text: &mut String, known: &Registration, now: i64) -> Vec<Value> {
    let mut fields = vec![field(words.read, when_text(known.at))];
    if let Some(domain) = &known.domain {
        if !domain.registrar.is_empty() {
            fields.push(field(words.registrar, domain.registrar.clone()));
        }
        for (label, at) in [
            (words.created, domain.created),
            (words.changed_at, domain.changed),
            (words.ends, domain.ends),
        ] {
            if let Some(at) = at {
                fields.push(field(label, when_text(at)));
            }
        }
        if let Some(ends) = domain.ends {
            fields.push(field(words.days, tls::days_left(ends, now).to_string()));
        }
        if !domain.statuses.is_empty() {
            fields.push(field(words.statuses, domain.statuses.join(", ")));
        }
        if !domain.servers.is_empty() {
            fields.push(field(words.servers, domain.servers.join(", ")));
        }
        fields.push(field(words.from, domain.from.clone()));
        if !domain.lines.is_empty() {
            let _ = writeln!(text, "{}", words.whois_lines);
            for line in &domain.lines {
                let _ = writeln!(text, "  {line}");
            }
        }
    }
    if let Some(error) = &known.error {
        fields.push(field(words.error, error.clone()));
    }
    fields
}
