//! One check run once: an HTTP request, a TCP connection, a TLS handshake. What it found, in the
//! system's or the server's words.

use std::io::Read as _;
use std::net::IpAddr;
use std::path::Path;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use ureq::ResponseExt as _;
use ut_plugin_kit::text::{one_line, shortened};

use crate::model::{Check, Kind, expected};
use crate::tls::{self, Chain, addresses, connect};

/// The most of a body read, for `contains`.
const BODY_MOST: u64 = 1024 * 1024;
/// The most redirects followed.
const REDIRECTS_MOST: u32 = 5;
/// The longest error kept.
const ERROR_MOST: usize = 300;

/// What a check found.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Outcome {
    /// When, milliseconds.
    pub at: i64,
    pub up: bool,
    /// How long it took, milliseconds; none when it never answered.
    pub millis: Option<u64>,
    /// HTTP's status code.
    pub code: Option<u16>,
    /// HTTP's status line, or what answered.
    pub said: String,
    /// Why it is down.
    pub error: Option<String>,
    /// The URL that answered after redirects, when it is not the target.
    pub final_url: Option<String>,
    pub redirects: u32,
}

/// What a run needs besides the check.
pub struct Setting<'a> {
    pub proxy: Option<&'a str>,
    pub user_agent: &'a str,
    pub header: Option<&'a str>,
    pub extra_roots: Option<&'a Path>,
}

/// Whether `host` is this machine or a private network's: reached without the proxy.
#[must_use]
pub fn is_private(host: &str) -> bool {
    let host = host.trim_matches(['[', ']']);
    if crate::model::is_local_name(host) {
        return true;
    }
    match host.parse::<IpAddr>() {
        Ok(IpAddr::V4(ip)) => ip.is_loopback() || ip.is_private() || ip.is_link_local(),
        Ok(IpAddr::V6(ip)) => {
            ip.is_loopback()
                || (ip.segments()[0] & 0xfe00) == 0xfc00
                || (ip.segments()[0] & 0xffc0) == 0xfe80
        }
        Err(_) => false,
    }
}

fn millis_of(started: Instant) -> u64 {
    u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX)
}

fn error_text(error: &str) -> String {
    shortened(&one_line(error), ERROR_MOST)
}

/// Runs `check` once.
#[must_use]
pub fn run(check: &Check, setting: &Setting<'_>, now: i64) -> (Outcome, Option<Chain>) {
    let timeout = Duration::from_secs(check.timeout);
    let mut outcome = Outcome {
        at: now,
        ..Outcome::default()
    };
    let started = Instant::now();
    let mut chain = None;
    match check.kind {
        Kind::Http => http(check, setting, timeout, &mut outcome),
        Kind::Tcp => match check
            .host_port()
            .ok_or_else(|| anyhow::anyhow!("no port"))
            .and_then(|(host, port)| {
                let until = started + timeout;
                connect(&addresses(&host, port, until)?, until)
            }) {
            Ok(_) => {
                outcome.up = true;
                outcome.millis = Some(millis_of(started));
                "connected".clone_into(&mut outcome.said);
            }
            Err(error) => outcome.error = Some(error_text(&format!("{error:#}"))),
        },
        Kind::Tls => match check.host_port() {
            Some((host, port)) => match tls::handshake(&host, port, timeout, setting.extra_roots) {
                Ok((found, took)) => {
                    outcome.millis = Some(u64::try_from(took.as_millis()).unwrap_or(u64::MAX));
                    outcome.said.clone_from(&found.version);
                    match &found.untrusted {
                        Some(why) if !check.insecure => {
                            outcome.error = Some(format!("certificate not trusted: {why}"));
                        }
                        _ => outcome.up = true,
                    }
                    chain = Some(found);
                }
                Err(error) => outcome.error = Some(error_text(&format!("{error:#}"))),
            },
            None => outcome.error = Some("no port".to_owned()),
        },
        Kind::Domain => {}
    }
    // An https check's certificate is read on a connection of its own, in the time the request
    // left: the timeout is the whole check's.
    let left = timeout.saturating_sub(started.elapsed());
    if check.kind == Kind::Http
        && check.has_certificate()
        && !left.is_zero()
        && let Some((host, port)) = check.host_port()
        && let Ok((found, _)) = tls::handshake(&host, port, left, setting.extra_roots)
    {
        chain = Some(found);
    }
    (outcome, chain)
}

fn http(check: &Check, setting: &Setting<'_>, timeout: Duration, outcome: &mut Outcome) {
    let private = check.host_port().is_some_and(|(host, _)| is_private(&host));
    // The same roots as the certificate's own handshake trusts.
    let trusted = tls::trusted(setting.extra_roots);
    let roots = if trusted.is_empty() {
        ureq::tls::RootCerts::WebPki
    } else {
        let certs: Vec<ureq::tls::Certificate<'static>> = trusted
            .iter()
            .map(|der| ureq::tls::Certificate::from_der(der.as_ref()).to_owned())
            .collect();
        ureq::tls::RootCerts::new_with_certs(&certs)
    };
    let tls = ureq::tls::TlsConfig::builder()
        .disable_verification(check.insecure)
        .root_certs(roots)
        .build();
    let mut config = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .timeout_global(Some(timeout))
        .max_redirects(REDIRECTS_MOST)
        .save_redirect_history(true)
        .user_agent(setting.user_agent)
        .tls_config(tls);
    // Said both ways: ureq's default takes a proxy from the environment (`ALL_PROXY`, …).
    if private {
        config = config.proxy(None);
    } else if let Some(proxy) = setting.proxy {
        match ureq::Proxy::new(proxy) {
            Ok(proxy) => config = config.proxy(Some(proxy)),
            Err(error) => {
                outcome.error = Some(error_text(&format!(
                    "the proxy {}: {error}",
                    ut_plugin_kit::address::without_user(proxy)
                )));
                return;
            }
        }
    }
    let agent: ureq::Agent = config.build().into();
    let mut request = if check.method == "HEAD" {
        agent.head(&check.target)
    } else {
        agent.get(&check.target)
    };
    if let Some((name, value)) = setting.header.and_then(|header| header.split_once(':')) {
        request = request.header(name.trim(), value.trim());
    }
    // Timed from the request on: the roots and the agent made ready before are not the server's.
    let started = Instant::now();
    let mut response = match request.call() {
        Ok(response) => response,
        Err(error) => {
            outcome.error = Some(error_text(&error.to_string()));
            return;
        }
    };
    let status = response.status();
    outcome.code = Some(status.as_u16());
    format!(
        "{} {}",
        status.as_u16(),
        status.canonical_reason().unwrap_or_default()
    )
    .trim()
    .clone_into(&mut outcome.said);
    let final_url = response.get_uri().to_string();
    if final_url.trim_end_matches('/') != check.target.trim_end_matches('/') {
        outcome.final_url = Some(final_url);
    }
    outcome.redirects = response.get_redirect_history().map_or(0, |history| {
        u32::try_from(history.len().saturating_sub(1)).unwrap_or(u32::MAX)
    });
    let wanted = expected(&check.expect).unwrap_or_default();
    if !wanted.iter().any(|range| range.contains(&status.as_u16())) {
        outcome.error = Some(format!(
            "status {} is not {}",
            status.as_u16(),
            check.expect
        ));
        outcome.millis = Some(millis_of(started));
        return;
    }
    if !check.contains.is_empty() && check.method != "HEAD" {
        let mut body = Vec::new();
        let read = response
            .body_mut()
            .as_reader()
            .take(BODY_MOST)
            .read_to_end(&mut body);
        if let Err(error) = read {
            outcome.error = Some(error_text(&error.to_string()));
            return;
        }
        if !String::from_utf8_lossy(&body).contains(&check.contains) {
            outcome.error = Some(format!("the body does not hold {:?}", check.contains));
            outcome.millis = Some(millis_of(started));
            return;
        }
    }
    outcome.millis = Some(millis_of(started));
    outcome.up = true;
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An https check of a server that sends a byte at a time: the request takes the whole
    /// second, and the certificate's own handshake gets none more.
    #[test]
    fn an_https_check_keeps_to_its_timeout_with_its_certificate() {
        let port = crate::tls::tests::dripping(&[0x16, 0x03, 0x03, 0x40, 0x00]);
        let check = crate::model::normalized(Check {
            name: "slow".into(),
            kind: Kind::Http,
            target: format!("https://127.0.0.1:{port}/"),
            timeout: 1,
            ..Check::default()
        });
        let setting = Setting {
            proxy: None,
            user_agent: "test",
            header: None,
            extra_roots: None,
        };
        let started = Instant::now();
        let (outcome, _) = run(&check, &setting, 0);
        assert!(!outcome.up);
        assert!(
            started.elapsed() < Duration::from_millis(1600),
            "{:?}",
            started.elapsed()
        );
    }

    #[test]
    fn private_hosts_are_known() {
        for host in [
            "localhost",
            "127.0.0.1",
            "10.1.2.3",
            "192.168.1.1",
            "[::1]",
            "fd00::1",
            "printer.local",
        ] {
            assert!(is_private(host), "{host}");
        }
        for host in ["example.com", "8.8.8.8", "2001:db8::1"] {
            assert!(!is_private(host), "{host}");
        }
    }
}
