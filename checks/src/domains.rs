//! A domain's registration: its registrable domain (the public suffix list), then RDAP, its
//! server from IANA's bootstrap file, or WHOIS on port 43 where a registry has no RDAP.

use std::io::{Read as _, Write as _};
use std::time::{Duration, Instant};

use anyhow::{Context as _, Result, anyhow, bail};
use chrono::{DateTime, NaiveDate, NaiveDateTime};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use ut_plugin_kit::text::{one_line, shortened};

use crate::tls::{Bounded, addresses, connect};

/// IANA's list of each top-level domain's RDAP servers.
pub const BOOTSTRAP: &str = "https://data.iana.org/rdap/dns.json";
/// IANA's WHOIS server: it names each top-level domain's.
pub const WHOIS_ROOT: &str = "whois.iana.org:43";
/// The most of a WHOIS answer read.
const WHOIS_MOST: usize = 64 * 1024;
/// The most WHOIS lines with dates kept.
const LINES_MOST: usize = 20;
/// The longest a WHOIS line kept.
const LINE_MOST: usize = 300;

/// The registrable domain of `host` (`api.example.co.uk` → `example.co.uk`); none for a suffix
/// the list does not know.
#[must_use]
pub fn registrable(host: &str) -> Option<String> {
    let host = host.trim().trim_end_matches('.').to_ascii_lowercase();
    let domain = psl::domain(host.as_bytes())?;
    if !domain.suffix().is_known() {
        return None;
    }
    std::str::from_utf8(domain.as_bytes())
        .ok()
        .map(str::to_owned)
}

/// What is known of a domain's registration.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Domain {
    pub registrar: String,
    /// Milliseconds.
    pub created: Option<i64>,
    pub changed: Option<i64>,
    pub ends: Option<i64>,
    pub statuses: Vec<String>,
    pub servers: Vec<String>,
    /// `RDAP` or `WHOIS`.
    pub from: String,
    /// WHOIS lines that hold dates, as the server wrote them.
    pub lines: Vec<String>,
}

/// IANA's bootstrap file: each group of top-level domains with its RDAP servers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Bootstrap {
    /// When it was read, milliseconds.
    pub at: i64,
    pub services: Vec<(Vec<String>, Vec<String>)>,
}

impl Bootstrap {
    pub fn of(answer: &Value) -> Self {
        let services = answer["services"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|service| {
                let texts = |value: &Value| -> Vec<String> {
                    value
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(Value::as_str)
                        .map(str::to_ascii_lowercase)
                        .collect()
                };
                Some((texts(service.get(0)?), texts(service.get(1)?)))
            })
            .collect();
        Self { at: 0, services }
    }

    /// The RDAP server of `domain`'s top-level domain: an https one first.
    #[must_use]
    pub fn server(&self, domain: &str) -> Option<String> {
        let top = domain.rsplit('.').next()?.to_ascii_lowercase();
        let (_, servers) = self.services.iter().find(|(tlds, _)| tlds.contains(&top))?;
        servers
            .iter()
            .find(|one| one.starts_with("https://"))
            .or_else(|| servers.first())
            .cloned()
    }
}

/// A date as registries write it: RFC 3339, `2027-03-17 12:48:36`, `2027-03-17`, `17-Mar-2027`.
#[must_use]
pub fn date_millis(text: &str) -> Option<i64> {
    let text = text.trim();
    if let Ok(at) = DateTime::parse_from_rfc3339(text) {
        return Some(at.timestamp_millis());
    }
    for format in [
        "%Y-%m-%d %H:%M:%S",
        "%Y-%m-%dT%H:%M:%S",
        "%Y.%m.%d %H:%M:%S",
        "%Y/%m/%d %H:%M:%S",
    ] {
        if let Ok(at) = NaiveDateTime::parse_from_str(text, format) {
            return Some(at.and_utc().timestamp_millis());
        }
    }
    let day = text.split([' ', 'T']).next().unwrap_or(text);
    for format in ["%Y-%m-%d", "%Y.%m.%d", "%Y/%m/%d", "%d-%b-%Y", "%d.%m.%Y"] {
        if let Ok(day) = NaiveDate::parse_from_str(day, format) {
            return day
                .and_hms_opt(0, 0, 0)
                .map(|at| at.and_utc().timestamp_millis());
        }
    }
    None
}

/// A domain's registration from an RDAP answer.
#[must_use]
pub fn of_rdap(answer: &Value) -> Domain {
    let mut domain = Domain {
        from: "RDAP".to_owned(),
        ..Domain::default()
    };
    for event in answer["events"].as_array().into_iter().flatten() {
        let at = event["eventDate"].as_str().and_then(date_millis);
        match event["eventAction"].as_str().unwrap_or_default() {
            "registration" => domain.created = at,
            "expiration" => domain.ends = at,
            "last changed" => domain.changed = at,
            _ => {}
        }
    }
    domain.statuses = answer["status"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(one_line)
        .collect();
    domain.servers = answer["nameservers"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|server| server["ldhName"].as_str())
        .map(|name| one_line(name).to_ascii_lowercase())
        .collect();
    let registrar = answer["entities"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|entity| {
            entity["roles"]
                .as_array()
                .is_some_and(|roles| roles.iter().any(|role| role == "registrar"))
        });
    if let Some(registrar) = registrar {
        let name = registrar["vcardArray"][1]
            .as_array()
            .into_iter()
            .flatten()
            .find(|field| field[0] == "fn")
            .and_then(|field| field[3].as_str());
        domain.registrar = one_line(name.unwrap_or_default());
    }
    domain
}

/// The value of a WHOIS line whose key is one of `keys` (in any case).
fn whois_value<'a>(lines: &[&'a str], keys: &[&str]) -> Vec<&'a str> {
    lines
        .iter()
        .filter_map(|line| {
            let (key, value) = line.split_once(':')?;
            let key = key.trim();
            keys.iter()
                .any(|one| key.eq_ignore_ascii_case(one))
                .then_some(value.trim())
                .filter(|value| !value.is_empty())
        })
        .collect()
}

/// A domain's registration from a WHOIS answer.
#[must_use]
pub fn of_whois(text: &str) -> Domain {
    let lines: Vec<&str> = text.lines().map(str::trim).collect();
    let date = |keys: &[&str]| whois_value(&lines, keys).into_iter().find_map(date_millis);
    let ends = date(&[
        "Registry Expiry Date",
        "Registrar Registration Expiration Date",
        "Expiration Time",
        "Expiration Date",
        "Expiry Date",
        "Expiry date",
        "paid-till",
        "Expires On",
        "expire",
        "expires",
    ]);
    let created = date(&[
        "Creation Date",
        "Registration Time",
        "Created On",
        "created",
        "Registered on",
    ]);
    let changed = date(&[
        "Updated Date",
        "Last Updated On",
        "changed",
        "last-update",
        "Last modified",
    ]);
    let registrar = whois_value(&lines, &["Registrar", "Sponsoring Registrar", "registrar"])
        .first()
        .map(|name| one_line(name))
        .unwrap_or_default();
    let statuses = whois_value(&lines, &["Domain Status", "status", "state"])
        .into_iter()
        .map(|status| one_line(status.split_whitespace().next().unwrap_or(status)))
        .collect();
    let mut servers: Vec<String> = whois_value(&lines, &["Name Server", "nserver", "Name Servers"])
        .into_iter()
        .map(|server| {
            one_line(server.split_whitespace().next().unwrap_or(server)).to_ascii_lowercase()
        })
        .collect();
    servers.dedup();
    let dated: Vec<String> = lines
        .iter()
        .filter(|line| !line.starts_with('%') && !line.starts_with('#'))
        .filter(|line| {
            line.split_once(':')
                .is_some_and(|(_, value)| date_millis(value).is_some())
        })
        .take(LINES_MOST)
        .map(|line| shortened(&one_line(line), LINE_MOST))
        .collect();
    Domain {
        registrar,
        created,
        changed,
        ends,
        statuses,
        servers,
        from: "WHOIS".to_owned(),
        lines: dated,
    }
}

/// Asks the WHOIS server `server` (`host` or `host:port`) about `query`.
pub fn whois(server: &str, query: &str, timeout: Duration) -> Result<String> {
    let until = Instant::now() + timeout;
    let (host, port) =
        crate::model::split_host_port(server, 43).with_context(|| server.to_owned())?;
    let socket = connect(&addresses(&host, port, until)?, until)?;
    // The whole answer within `timeout`, however it comes.
    let mut socket = Bounded {
        socket: &socket,
        until,
    };
    socket.write_all(format!("{query}\r\n").as_bytes())?;
    let mut bytes = Vec::new();
    socket
        .take(u64::try_from(WHOIS_MOST).unwrap_or(u64::MAX))
        .read_to_end(&mut bytes)
        .map_err(|error| anyhow!("{server}: {error}"))?;
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

/// The WHOIS server the root names for `domain`'s top-level domain.
pub fn whois_server(root: &str, domain: &str, timeout: Duration) -> Result<String> {
    let top = domain.rsplit('.').next().unwrap_or(domain);
    let answer = whois(root, top, timeout)?;
    let lines: Vec<&str> = answer.lines().map(str::trim).collect();
    whois_value(&lines, &["refer", "whois"])
        .first()
        .map(|server| (*server).to_owned())
        .with_context(|| format!("{root} names no WHOIS server for .{top}"))
}

/// Reads `domain`'s registration: RDAP when its registry has a server, else WHOIS.
pub fn read(
    agent: &ureq::Agent,
    bootstrap: &Bootstrap,
    whois_root: &str,
    domain: &str,
    timeout: Duration,
) -> Result<Domain> {
    if let Some(server) = bootstrap.server(domain) {
        let url = format!("{}/domain/{domain}", server.trim_end_matches('/'));
        let mut answer = agent
            .get(&url)
            .header("accept", "application/rdap+json, application/json")
            .config()
            .timeout_global(Some(timeout))
            .build()
            .call()
            .map_err(|error| anyhow!("{url}: {error}"))?;
        let status = answer.status().as_u16();
        if status == 404 {
            bail!("{domain} is not registered ({server} knows no such domain)");
        }
        if !(200..300).contains(&status) {
            bail!("{url} answered {status}");
        }
        let bytes = answer
            .body_mut()
            .with_config()
            .limit(1024 * 1024)
            .read_to_vec()
            .map_err(|error| anyhow!("{url}: {error}"))?;
        let value: Value =
            serde_json::from_slice(&bytes).map_err(|_| anyhow!("{url}: no RDAP answer"))?;
        return Ok(of_rdap(&value));
    }
    let server = whois_server(whois_root, domain, timeout)?;
    Ok(of_whois(&whois(&server, domain, timeout)?))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_whois_answer_ends_at_its_timeout_however_the_server_drips() {
        let port = crate::tls::tests::dripping(b"Domain Name: MADE-UP.CN\r\n");
        let started = Instant::now();
        let done = whois(
            &format!("127.0.0.1:{port}"),
            "made-up.cn",
            Duration::from_secs(1),
        );
        assert!(done.is_err(), "{done:?}");
        assert!(
            started.elapsed() < Duration::from_secs(2),
            "{:?}",
            started.elapsed()
        );
    }

    #[test]
    fn hosts_have_their_registrable_domains() {
        assert_eq!(
            registrable("api.example.com").as_deref(),
            Some("example.com")
        );
        assert_eq!(
            registrable("www.shop.example.co.uk").as_deref(),
            Some("example.co.uk")
        );
        assert_eq!(registrable("example.com.").as_deref(), Some("example.com"));
        assert_eq!(registrable("com"), None);
        assert_eq!(registrable("printer.made-up-suffix"), None);
    }

    #[test]
    fn dates_are_read_as_registries_write_them() {
        let day = 1_805_241_600_000; // 2027-03-17
        assert_eq!(date_millis("2027-03-17T00:00:00Z"), Some(day));
        assert_eq!(date_millis("2027-03-17 00:00:00"), Some(day));
        assert_eq!(date_millis("2027-03-17"), Some(day));
        assert_eq!(date_millis("17-Mar-2027"), Some(day));
        assert_eq!(date_millis("soon"), None);
    }

    #[test]
    fn rdap_gives_the_end_the_registrar_and_the_statuses() {
        let answer = json!({"objectClassName": "domain", "ldhName": "MADE-UP-SHOP.COM",
            "status": ["client transfer prohibited"],
            "events": [{"eventAction": "registration", "eventDate": "2019-08-13T04:00:00Z"},
                       {"eventAction": "expiration", "eventDate": "2027-03-17T00:00:00Z"},
                       {"eventAction": "last changed", "eventDate": "2026-08-14T07:01:44Z"}],
            "nameservers": [{"objectClassName": "nameserver", "ldhName": "NS1.MADE-UP-DNS.NET"}],
            "entities": [{"objectClassName": "entity", "roles": ["registrar"],
                "vcardArray": ["vcard", [["version", {}, "text", "4.0"], ["fn", {}, "text", "Made Up Registrar, Inc."]]]}]});
        let domain = of_rdap(&answer);
        assert_eq!(domain.ends, Some(1_805_241_600_000));
        assert_eq!(domain.registrar, "Made Up Registrar, Inc.");
        assert_eq!(domain.statuses, ["client transfer prohibited"]);
        assert_eq!(domain.servers, ["ns1.made-up-dns.net"]);
    }

    #[test]
    fn whois_gives_the_same_from_its_lines() {
        let text = "Domain Name: made-up-shop.cn\nROID: 20190101s10001s00000000-cn\nDomain Status: clientTransferProhibited\nRegistrant: Made Up\nSponsoring Registrar: Made Up Registrar Co., Ltd.\nName Server: ns1.made-up-dns.cn\nName Server: ns2.made-up-dns.cn\nRegistration Time: 2019-03-17 12:48:36\nExpiration Time: 2027-03-17 00:00:00\nDNSSEC: unsigned\n";
        let domain = of_whois(text);
        assert_eq!(domain.ends, Some(1_805_241_600_000));
        assert_eq!(domain.registrar, "Made Up Registrar Co., Ltd.");
        assert_eq!(domain.statuses, ["clientTransferProhibited"]);
        assert_eq!(domain.servers, ["ns1.made-up-dns.cn", "ns2.made-up-dns.cn"]);
        assert_eq!(
            domain.lines,
            [
                "Registration Time: 2019-03-17 12:48:36",
                "Expiration Time: 2027-03-17 00:00:00"
            ]
        );
    }

    #[test]
    fn the_bootstrap_names_each_registry_s_server() {
        let bootstrap = Bootstrap::of(&json!({"services": [
            [["com", "net"], ["https://rdap.made-up-registry.test/com/v1/"]],
            [["org"], ["http://rdap.org.test/", "https://rdap.org.test/"]]
        ]}));
        assert_eq!(
            bootstrap.server("made-up-shop.com").as_deref(),
            Some("https://rdap.made-up-registry.test/com/v1/")
        );
        assert_eq!(
            bootstrap.server("a.org").as_deref(),
            Some("https://rdap.org.test/")
        );
        assert_eq!(bootstrap.server("made-up-shop.cn"), None);
    }
}
