//! What a check is: how it is written in the settings and in `checks.json`, cleaned and judged
//! sound before it is kept.

use std::net::IpAddr;
use std::ops::RangeInclusive;

use anyhow::{Result, bail};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use ut_plugin_kit::text::{fill, one_line};

use crate::words::Words;

/// The checks added in the window, in the plugin's folder.
pub const ADDED_FILE: &str = "checks.json";
/// What row ids are split by; never in a name.
pub const SEP: char = '\u{1f}';
pub const EVERY_DEFAULT: u64 = 60;
pub const EVERY_LEAST: u64 = 10;
pub const EVERY_MOST: u64 = 3600;
pub const TIMEOUT_DEFAULT: u64 = 10;
pub const TIMEOUT_MOST: u64 = 60;
pub const EXPECT_DEFAULT: &str = "200-399";
/// The most checks kept.
pub const CHECKS_MOST: usize = 200;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    #[default]
    Http,
    Tcp,
    Tls,
    Domain,
}

impl Kind {
    pub const ALL: [&'static str; 4] = ["http", "tcp", "tls", "domain"];

    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Http => "http",
            Self::Tcp => "tcp",
            Self::Tls => "tls",
            Self::Domain => "domain",
        }
    }

    #[must_use]
    pub fn of(text: &str) -> Option<Self> {
        match text.trim().to_ascii_lowercase().as_str() {
            "http" | "https" => Some(Self::Http),
            "tcp" => Some(Self::Tcp),
            "tls" => Some(Self::Tls),
            "domain" => Some(Self::Domain),
            _ => None,
        }
    }
}

/// A check as kept.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Check {
    pub name: String,
    pub kind: Kind,
    pub target: String,
    pub group: String,
    /// GET or HEAD (http).
    pub method: String,
    /// The status codes taken as up: `200-399`, `200,204,301-302` (http).
    pub expect: String,
    /// A text the body must hold (http).
    pub contains: String,
    /// The name of UnifyTerm's secret that holds a header (`Authorization: Bearer …`).
    pub header_secret: Option<String>,
    /// The environment variable that holds it (settings only).
    #[serde(skip)]
    pub header_env: Option<String>,
    /// Seconds between checks.
    pub every: u64,
    /// Seconds a check may take.
    pub timeout: u64,
    /// A certificate not trusted is not "down" (http, tls).
    pub insecure: bool,
    #[serde(skip)]
    pub from_settings: bool,
}

impl Check {
    /// Its host and port (http: of its URL), when it has them.
    #[must_use]
    pub fn host_port(&self) -> Option<(String, u16)> {
        match self.kind {
            Kind::Http => {
                let (scheme, rest) = self.target.split_once("://")?;
                let authority = rest.split(['/', '?', '#']).next()?;
                let authority = authority.rsplit_once('@').map_or(authority, |(_, at)| at);
                let default = if scheme.eq_ignore_ascii_case("https") {
                    443
                } else {
                    80
                };
                split_host_port(authority, default)
            }
            Kind::Tcp => split_host_port(&self.target, 0).filter(|(_, port)| *port > 0),
            // A TLS port is 443 unless written.
            Kind::Tls => split_host_port(&self.target, 443),
            Kind::Domain => None,
        }
    }

    /// Whether it serves a certificate to read: an https URL, or a TLS port.
    #[must_use]
    pub fn has_certificate(&self) -> bool {
        match self.kind {
            Kind::Http => self
                .target
                .get(..8)
                .is_some_and(|start| start.eq_ignore_ascii_case("https://")),
            Kind::Tls => true,
            Kind::Tcp | Kind::Domain => false,
        }
    }

    /// The host name a domain is read for: a name, not an address and not this machine.
    #[must_use]
    pub fn host_name(&self) -> Option<String> {
        let host = match self.kind {
            Kind::Domain => self
                .target
                .trim()
                .trim_end_matches('.')
                .to_ascii_lowercase(),
            _ => self.host_port()?.0.to_ascii_lowercase(),
        };
        (!is_local_name(&host) && host.parse::<IpAddr>().is_err() && host.contains('.'))
            .then_some(host)
    }

    /// The seconds between checks: a domain's once a day.
    #[must_use]
    pub fn every_seconds(&self) -> u64 {
        if self.kind == Kind::Domain {
            24 * 60 * 60
        } else {
            self.every
        }
    }
}

/// Whether `host` names this machine or its own network: `localhost`, `printer.local`.
#[must_use]
pub fn is_local_name(host: &str) -> bool {
    let host = host.to_ascii_lowercase();
    host == "localhost"
        || [".localhost", ".local"]
            .iter()
            .any(|end| host.ends_with(end))
}

/// `host:port` (an IPv6 address in brackets), with `default` when no port is written.
#[must_use]
pub fn split_host_port(text: &str, default: u16) -> Option<(String, u16)> {
    let text = text.trim();
    if let Some(rest) = text.strip_prefix('[') {
        let (host, after) = rest.split_once(']')?;
        let port = match after.strip_prefix(':') {
            Some(port) => port.parse().ok()?,
            None if after.is_empty() => default,
            None => return None,
        };
        return Some((host.to_owned(), port));
    }
    match text.rsplit_once(':') {
        Some((host, port)) if !host.contains(':') => Some((host.to_owned(), port.parse().ok()?)),
        Some(_) | None => Some((text.to_owned(), default)),
    }
    .filter(|(host, _)| !host.is_empty())
}

/// The status codes `expect` takes; none: it is not written right.
#[must_use]
pub fn expected(expect: &str) -> Option<Vec<RangeInclusive<u16>>> {
    let expect = if expect.trim().is_empty() {
        EXPECT_DEFAULT
    } else {
        expect
    };
    expect
        .split(',')
        .map(|part| {
            let part = part.trim();
            let (from, to) = part.split_once('-').unwrap_or((part, part));
            let (from, to): (u16, u16) = (from.trim().parse().ok()?, to.trim().parse().ok()?);
            ((100..=599).contains(&from) && (from..=599).contains(&to)).then_some(from..=to)
        })
        .collect()
}

/// `check` cleaned: its texts on one line, its numbers within bounds, its defaults filled.
#[must_use]
pub fn normalized(mut check: Check) -> Check {
    for text in [
        &mut check.name,
        &mut check.target,
        &mut check.group,
        &mut check.method,
        &mut check.expect,
        &mut check.contains,
    ] {
        one_line(text.trim()).clone_into(text);
    }
    check.method = check.method.to_ascii_uppercase();
    if check.method.is_empty() {
        "GET".clone_into(&mut check.method);
    }
    if check.expect.is_empty() {
        EXPECT_DEFAULT.clone_into(&mut check.expect);
    }
    check.every = if check.every == 0 {
        EVERY_DEFAULT
    } else {
        check.every.clamp(EVERY_LEAST, EVERY_MOST)
    };
    check.timeout = if check.timeout == 0 {
        TIMEOUT_DEFAULT
    } else {
        check.timeout.clamp(1, TIMEOUT_MOST)
    };
    check
}

/// Whether `check` can be kept: the reason it cannot, in the person's words.
pub fn sound(check: &Check, words: &Words) -> Result<()> {
    if check.name.trim().is_empty() || check.name.contains(SEP) {
        bail!("{}", words.name_needed);
    }
    match check.kind {
        Kind::Http => {
            let lower = check.target.to_ascii_lowercase();
            if !(lower.starts_with("http://") || lower.starts_with("https://"))
                || check.host_port().is_none()
            {
                bail!("{}", words.http_target);
            }
            if !matches!(check.method.as_str(), "GET" | "HEAD") {
                bail!("{}", words.method_choice);
            }
            if expected(&check.expect).is_none() {
                bail!("{}", fill(words.expect_bad, &[("expect", &check.expect)]));
            }
        }
        Kind::Tcp | Kind::Tls => {
            if check.host_port().is_none() {
                bail!("{}", words.port_target);
            }
        }
        Kind::Domain => {
            if check.host_name().is_none() {
                bail!("{}", words.domain_target);
            }
        }
    }
    Ok(())
}

/// The checks the setting `checks` names, and what is wrong with those that cannot be kept.
#[must_use]
pub fn named(setting: Option<&Value>, words: &Words) -> (Vec<Check>, Vec<String>) {
    let mut checks: Vec<Check> = Vec::new();
    let mut problems = Vec::new();
    for (at, value) in setting
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .enumerate()
    {
        let text = |key: &str| {
            value
                .get(key)
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned()
        };
        let number = |key: &str| value.get(key).and_then(Value::as_u64).unwrap_or(0);
        let kind_text = text("kind");
        let Some(kind) = (if kind_text.is_empty() {
            Some(Kind::Http)
        } else {
            Kind::of(&kind_text)
        }) else {
            problems.push(fill(
                words.setting_kind,
                &[("at", &(at + 1).to_string()), ("kind", &kind_text)],
            ));
            continue;
        };
        let check = normalized(Check {
            name: text("name"),
            kind,
            target: text("target"),
            group: text("group"),
            method: text("method"),
            expect: text("expect"),
            contains: text("contains"),
            header_secret: None,
            header_env: Some(text("header_env")).filter(|name| !name.trim().is_empty()),
            every: number("every"),
            timeout: number("timeout"),
            insecure: value
                .get("insecure")
                .and_then(Value::as_bool)
                .unwrap_or(false),
            from_settings: true,
        });
        let name = if check.name.is_empty() {
            (at + 1).to_string()
        } else {
            check.name.clone()
        };
        if let Err(why) = sound(&check, words) {
            problems.push(fill(
                words.setting_problem,
                &[("name", &name), ("why", &why.to_string())],
            ));
        } else if checks.iter().any(|one| one.name == check.name) {
            problems.push(fill(words.setting_twice, &[("name", &name)]));
        } else {
            checks.push(check);
        }
    }
    let past = checks.len().saturating_sub(CHECKS_MOST);
    if past > 0 {
        checks.truncate(CHECKS_MOST);
        problems.push(fill(words.past_most, &[("count", &past.to_string())]));
    }
    (checks, problems)
}

/// The checks kept in `checks.json` as both runs take them (the window's and one for agents):
/// normalized, sound, not named in the settings, and room left under [`CHECKS_MOST`]; with the
/// problem to say when some were past it.
#[must_use]
pub fn kept(named: &[Check], file: Vec<Check>, words: &Words) -> (Vec<Check>, Option<String>) {
    let mut kept: Vec<Check> = file
        .into_iter()
        .map(normalized)
        .filter(|one| named.iter().all(|other| other.name != one.name) && sound(one, words).is_ok())
        .collect();
    let room = CHECKS_MOST.saturating_sub(named.len());
    let past = kept.len().saturating_sub(room);
    kept.truncate(room);
    let problem = (past > 0).then(|| fill(words.past_most, &[("count", &past.to_string())]));
    (kept, problem)
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_settings_give_200_checks_at_most_and_say_how_many_are_left_out() {
        let many: Vec<serde_json::Value> = (0..205)
            .map(|n| serde_json::json!({"name": format!("c{n}"), "kind": "tcp", "target": "127.0.0.1:1"}))
            .collect();
        let (checks, problems) = named(Some(&serde_json::json!(many)), Words::of(false));
        assert_eq!(checks.len(), CHECKS_MOST);
        assert_eq!(checks.last().map(|one| one.name.as_str()), Some("c199"));
        assert_eq!(problems, ["5 checks past the first 200 left out"]);
    }

    fn http(target: &str) -> Check {
        normalized(Check {
            name: "a".into(),
            kind: Kind::Http,
            target: target.into(),
            ..Check::default()
        })
    }

    #[test]
    fn hosts_and_ports_are_read_from_each_kind() {
        assert_eq!(
            http("https://api.example.com/health").host_port(),
            Some(("api.example.com".into(), 443))
        );
        assert_eq!(
            http("http://user@10.0.0.1:8080/x").host_port(),
            Some(("10.0.0.1".into(), 8080))
        );
        assert_eq!(
            http("https://[::1]:8443").host_port(),
            Some(("::1".into(), 8443))
        );
        let tls = Check {
            kind: Kind::Tls,
            target: "mail.example.com:465".into(),
            ..Check::default()
        };
        assert_eq!(tls.host_port(), Some(("mail.example.com".into(), 465)));
        let no_port = Check {
            kind: Kind::Tcp,
            target: "db.example.com".into(),
            ..Check::default()
        };
        assert_eq!(no_port.host_port(), None);
        let tls_443 = Check {
            kind: Kind::Tls,
            target: "github.example".into(),
            ..Check::default()
        };
        assert_eq!(tls_443.host_port(), Some(("github.example".into(), 443)));
        assert_eq!(
            http("https://api.example.com").host_name().as_deref(),
            Some("api.example.com")
        );
        assert_eq!(http("https://127.0.0.1").host_name(), None);
        assert_eq!(http("http://localhost:3000").host_name(), None);
        assert!(http("https://a.example.com").has_certificate());
        assert!(!http("http://a.example.com").has_certificate());
    }

    #[test]
    fn expected_codes_are_ranges() {
        let default = 200..=399;
        assert_eq!(expected(""), Some(vec![default]));
        assert_eq!(expected("200, 301-302"), Some(vec![200..=200, 301..=302]));
        assert_eq!(expected("2xx"), None);
        assert_eq!(expected("302-200"), None);
    }

    #[test]
    fn numbers_are_held_within_bounds() {
        let check = normalized(Check {
            every: 1,
            timeout: 600,
            method: "head".into(),
            ..Check::default()
        });
        assert_eq!(
            (check.every, check.timeout, check.method.as_str()),
            (EVERY_LEAST, TIMEOUT_MOST, "HEAD")
        );
        let check = normalized(Check::default());
        assert_eq!(
            (check.every, check.timeout, check.expect.as_str()),
            (EVERY_DEFAULT, TIMEOUT_DEFAULT, "200-399")
        );
    }

    #[test]
    fn the_settings_name_checks_and_say_what_is_wrong() {
        let words = Words::of(false);
        let (checks, problems) = named(
            Some(&serde_json::json!([
                {"name": "site", "target": "https://example.com"},
                {"name": "db", "kind": "tcp", "target": "db.example.com"},
                {"name": "site", "target": "https://example.org"},
                {"name": "ftp", "kind": "ftp", "target": "x"}
            ])),
            words,
        );
        assert_eq!(checks.len(), 1);
        assert_eq!(problems.len(), 3, "{problems:?}");
        assert!(
            problems[0].contains("db")
                && problems[1].contains("site")
                && problems[2].contains("ftp"),
            "{problems:?}"
        );
    }
}
