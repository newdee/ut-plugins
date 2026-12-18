//! A connection's HTTP: JSON asked for and read, the account sent as the server wants it (a user
//! and password, an Elasticsearch API key, a Loki tenant), and what went wrong said in the
//! person's words. Only reads: GET, and POST of a search.

use std::fmt;
use std::fmt::Write as _;
use std::io::ErrorKind;
use std::time::{Duration, Instant};

use anyhow::{Result, anyhow};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use serde_json::Value;
use ut_plugin_kit::text::{fill, one_line, shortened};

use crate::words::Words;

/// The most bytes of one answer: a search of 5,000 hits of big documents.
const ANSWER_MOST: u64 = 64 * 1024 * 1024;
/// Characters of what a server said kept in a refusal.
const REASON_MOST: usize = 300;

/// The account a connection is reached as.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Account {
    pub user: String,
    pub password: Option<String>,
    /// Elasticsearch's API key (`Authorization: ApiKey …`), sent instead of a user.
    pub api_key: Option<String>,
    /// Loki's tenant (`X-Scope-OrgID`).
    pub tenant: String,
}

/// A server's answer that is not 2xx: its status and what it said.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refused {
    pub status: u16,
    /// What the server said, on one line and cut.
    pub reason: String,
    said: String,
}

impl fmt::Display for Refused {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.said)
    }
}

impl std::error::Error for Refused {}

pub struct Http {
    agent: ureq::Agent,
    /// The address with its scheme and any path, no trailing `/`.
    base: String,
    /// The address as errors show it: no user or password in it.
    shown: String,
    headers: Vec<(&'static str, String)>,
    loopback: bool,
    words: &'static Words,
}

impl Http {
    /// A client of `address`; `insecure`: a server's own certificate is taken.
    pub fn new(
        address: &str,
        insecure: bool,
        account: &Account,
        proxy: Option<&str>,
        user_agent: &str,
        words: &'static Words,
    ) -> Result<Self> {
        let base = address.trim().trim_end_matches('/').to_owned();
        let tls = ureq::tls::TlsConfig::builder()
            .disable_verification(insecure)
            .build();
        let mut config = ureq::Agent::config_builder()
            .http_status_as_error(false)
            .tls_config(tls)
            .user_agent(user_agent);
        if let Some(proxy) = proxy {
            let made = ureq::Proxy::new(proxy).map_err(|error| {
                anyhow!(
                    "{}",
                    fill(
                        words.bad_proxy,
                        &[
                            ("proxy", &ut_plugin_kit::address::without_user(proxy)),
                            ("why", &one_line(&error.to_string()))
                        ]
                    )
                )
            })?;
            config = config.proxy(Some(made));
        }
        let mut headers = vec![("accept", "application/json".to_owned())];
        if let Some(key) = account.api_key.as_deref().filter(|key| !key.is_empty()) {
            headers.push(("authorization", format!("ApiKey {key}")));
        } else if !account.user.trim().is_empty() {
            let pair = format!(
                "{}:{}",
                account.user.trim(),
                account.password.as_deref().unwrap_or_default()
            );
            headers.push(("authorization", format!("Basic {}", STANDARD.encode(pair))));
        }
        if !account.tenant.trim().is_empty() {
            headers.push(("x-scope-orgid", account.tenant.trim().to_owned()));
        }
        Ok(Self {
            agent: config.build().into(),
            shown: shown_of(&base),
            loopback: ut_plugin_kit::address::is_loopback(&base),
            base,
            headers,
            words,
        })
    }

    /// The same client, sending `headers` too (an engine's own: Loki's encoding flags).
    #[must_use]
    pub fn with_headers(mut self, headers: &[(&'static str, &'static str)]) -> Self {
        self.headers.extend(
            headers
                .iter()
                .map(|(name, value)| (*name, (*value).to_owned())),
        );
        self
    }

    /// The address as the person may see it.
    #[must_use]
    pub fn shown(&self) -> &str {
        &self.shown
    }

    /// GETs `path` (with its query), as JSON.
    pub fn get(&self, path: &str, until: Instant) -> Result<Value> {
        self.json(path, None, until)
    }

    /// POSTs `body` as JSON to `path`, the answer as JSON.
    pub fn post(&self, path: &str, body: &Value, until: Instant) -> Result<Value> {
        self.json(path, Some(body), until)
    }

    fn json(&self, path: &str, body: Option<&Value>, until: Instant) -> Result<Value> {
        let words = self.words;
        let now = Instant::now();
        if now >= until {
            return Err(anyhow!(
                "{}",
                fill(words.too_late, &[("address", &self.shown)])
            ));
        }
        let within = until - now;
        let url = format!("{}{path}", self.base);
        let response = match body {
            None => self.prepared(self.agent.get(&url), within).call(),
            Some(body) => self.prepared(self.agent.post(&url), within).send_json(body),
        };
        let mut response = response.map_err(|error| self.unreached(&error, within))?;
        let status = response.status().as_u16();
        let bytes = response
            .body_mut()
            .with_config()
            .limit(ANSWER_MOST)
            .read_to_vec()
            .map_err(|error| match error {
                ureq::Error::BodyExceedsLimit(_) => anyhow!(
                    "{}",
                    fill(
                        words.too_big,
                        &[
                            ("address", &self.shown),
                            ("mib", &(ANSWER_MOST / (1024 * 1024)).to_string())
                        ]
                    )
                ),
                other => self.unreached(&other, within),
            })?;
        if !(200..300).contains(&status) {
            return Err(self.refusal(status, &bytes).into());
        }
        serde_json::from_slice(&bytes)
            .map_err(|_| anyhow!("{}", fill(words.not_json, &[("address", &self.shown)])))
    }

    fn prepared<B>(
        &self,
        request: ureq::RequestBuilder<B>,
        within: Duration,
    ) -> ureq::RequestBuilder<B> {
        let mut request = request;
        for (name, value) in &self.headers {
            request = request.header(*name, value);
        }
        let mut config = request.config().timeout_global(Some(within));
        if self.loopback {
            config = config.proxy(None);
        }
        config.build()
    }

    /// Why a server refused, in the person's words, its own words after.
    fn refusal(&self, status: u16, body: &[u8]) -> Refused {
        let words = self.words;
        let reason = reason_of(body);
        let address = self.shown.as_str();
        let said = match status {
            401 => fill(words.unauthorized, &[("address", address)]),
            403 => fill(words.forbidden, &[("address", address), ("why", &reason)]),
            _ => fill(
                words.answered,
                &[
                    ("address", address),
                    ("status", &status.to_string()),
                    ("why", &reason),
                ],
            ),
        };
        Refused {
            status,
            reason,
            said,
        }
    }

    /// Why a request got no answer, in the person's words.
    fn unreached(&self, error: &ureq::Error, within: Duration) -> anyhow::Error {
        let words = self.words;
        let address = self.shown.as_str();
        let seconds = (within.as_secs() + u64::from(within.subsec_nanos() > 0)).to_string();
        let said = |word: &str| fill(word, &[("address", address), ("seconds", &seconds)]);
        let text = match error {
            ureq::Error::Timeout(_) => said(words.no_answer),
            ureq::Error::ConnectionFailed => said(words.refused),
            ureq::Error::Io(io) => match io.kind() {
                ErrorKind::TimedOut => said(words.no_answer),
                ErrorKind::ConnectionRefused => said(words.refused),
                ErrorKind::HostUnreachable | ErrorKind::NetworkUnreachable => {
                    said(words.unreachable)
                }
                ErrorKind::ConnectionReset
                | ErrorKind::ConnectionAborted
                | ErrorKind::NotConnected
                | ErrorKind::UnexpectedEof => said(words.closed),
                _ => format!("{address}: {}", one_line(&error.to_string())),
            },
            ureq::Error::HostNotFound => said(words.host_unknown),
            ureq::Error::BadUri(_) => said(words.not_address),
            ureq::Error::Tls(_) | ureq::Error::Rustls(_) => fill(
                words.tls_failed,
                &[("address", address), ("why", &one_line(&error.to_string()))],
            ),
            other => format!("{address}: {}", one_line(&other.to_string())),
        };
        anyhow!("{text}")
    }
}

/// What a server said in an error answer: Elasticsearch's and OpenSearch's
/// `error.root_cause[0].reason` or `error.reason`, a JSON `error` or `message`, else its text.
#[must_use]
pub fn reason_of(body: &[u8]) -> String {
    let text = String::from_utf8_lossy(body);
    let found = serde_json::from_str::<Value>(&text).ok().and_then(|value| {
        [
            "/error/root_cause/0/reason",
            "/error/reason",
            "/error",
            "/message",
        ]
        .iter()
        .find_map(|path| {
            value
                .pointer(path)
                .and_then(Value::as_str)
                .map(str::to_owned)
        })
    });
    let reason = found.unwrap_or_else(|| text.into_owned());
    let reason = one_line(reason.trim());
    if reason.is_empty() {
        "-".to_owned()
    } else {
        shortened(&reason, REASON_MOST)
    }
}

/// The address without a `user:password@` in it.
#[must_use]
pub fn shown_of(base: &str) -> String {
    let Some((scheme, rest)) = base.split_once("://") else {
        return base.to_owned();
    };
    let (authority, path) = rest.find('/').map_or((rest, ""), |at| rest.split_at(at));
    let host = authority
        .rsplit_once('@')
        .map_or(authority, |(_, host)| host);
    format!("{scheme}://{host}{path}")
}

/// `text` as one part of a URL's path or query: every byte but letters, digits and `-._~`
/// written as `%XX`.
#[must_use]
pub fn encoded(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
            out.push(char::from(byte));
        } else {
            let _ = write!(out, "%{byte:02X}");
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead as _, BufReader, Read as _, Write as _};
    use std::net::TcpListener;

    #[test]
    fn a_server_s_reason_is_its_own_words() {
        let elastic = br#"{"error":{"root_cause":[{"type":"query_shard_exception","reason":"Failed to parse query [level:(error]"}],"type":"search_phase_execution_exception","reason":"all shards failed"},"status":400}"#;
        assert_eq!(reason_of(elastic), "Failed to parse query [level:(error]");
        assert_eq!(reason_of(br#"{"error":"no such thing"}"#), "no such thing");
        assert_eq!(
            reason_of(b"parse error at line 1, col 7: syntax error\n"),
            "parse error at line 1, col 7: syntax error"
        );
        assert_eq!(reason_of(b""), "-");
        assert_eq!(shown_of("https://a:b@host:9200/x"), "https://host:9200/x");
        assert_eq!(encoded("{app=\"a b\"}"), "%7Bapp%3D%22a%20b%22%7D");
    }

    /// One answer to one request, and what was asked.
    fn served(status: u16, body: &'static str) -> (String, std::sync::mpsc::Receiver<String>) {
        let listener = TcpListener::bind("127.0.0.1:0").expect("a port");
        let address = format!("http://{}", listener.local_addr().expect("its address"));
        let (tell, told) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().expect("a connection");
            let mut reader = BufReader::new(stream.try_clone().expect("a stream"));
            let mut asked = String::new();
            let mut length = 0;
            loop {
                let mut line = String::new();
                if reader.read_line(&mut line).is_err() || line.trim_end().is_empty() {
                    break;
                }
                if let Some((name, value)) = line.trim_end().split_once(": ")
                    && name.eq_ignore_ascii_case("content-length")
                {
                    length = value.parse().unwrap_or(0);
                }
                asked.push_str(&line);
            }
            let mut sent = vec![0; length];
            let _ = reader.read_exact(&mut sent);
            asked.push_str("\r\n");
            asked.push_str(&String::from_utf8_lossy(&sent));
            let _ = tell.send(asked);
            let _ = write!(
                stream,
                "HTTP/1.1 {status} X\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                body.len()
            );
        });
        (address, told)
    }

    #[test]
    fn the_account_is_sent_and_refusals_say_why() {
        let words = Words::of(false);
        let until = || Instant::now() + Duration::from_secs(5);
        let (address, asked) = served(200, r#"{"ok":true}"#);
        let account = Account {
            user: "reader".into(),
            password: Some("made-up".into()),
            api_key: None,
            tenant: "team-a".into(),
        };
        let http = Http::new(&address, false, &account, None, "test", words).expect("made");
        let got = http
            .post("/x/_search", &serde_json::json!({"size": 1}), until())
            .expect("an answer");
        assert_eq!(got, serde_json::json!({"ok": true}));
        let asked = asked.recv().expect("asked").to_lowercase();
        assert!(asked.starts_with("post /x/_search "), "{asked}");
        assert!(
            asked.contains("authorization: basic cmvhzgvyom1hzgutdxa="),
            "{asked}"
        );
        assert!(asked.contains("x-scope-orgid: team-a"), "{asked}");
        let sent = asked.split_once("\r\n\r\n").map_or("", |(_, body)| body);
        let sent: Value = serde_json::from_str(sent).unwrap_or_default();
        assert_eq!(sent, serde_json::json!({"size": 1}), "{asked}");

        let (address, asked) = served(401, "");
        let keyed = Account {
            api_key: Some("a2V5".into()),
            ..account
        };
        let http = Http::new(&address, false, &keyed, None, "test", words).expect("made");
        let refused = http.get("/", until()).expect_err("refused");
        assert_eq!(
            refused.to_string(),
            format!("{address} did not take the user, password or key")
        );
        assert!(
            asked
                .recv()
                .expect("asked")
                .contains("authorization: ApiKey a2V5")
        );

        let (address, _) = served(
            404,
            r#"{"error":{"root_cause":[{"reason":"no such index [x]"}]},"status":404}"#,
        );
        let http =
            Http::new(&address, false, &Account::default(), None, "test", words).expect("made");
        let refused = http.get("/x/_search", until()).expect_err("refused");
        let status = refused
            .downcast_ref::<Refused>()
            .map(|refused| refused.status);
        assert_eq!(status, Some(404));
        assert_eq!(
            refused.to_string(),
            format!("{address} answered 404: no such index [x]")
        );

        let (address, _) = served(200, "<html>");
        let http =
            Http::new(&address, false, &Account::default(), None, "test", words).expect("made");
        let refused = http.get("/", until()).expect_err("not JSON");
        assert!(
            refused.to_string().contains("did not answer JSON"),
            "{refused}"
        );

        let closed = TcpListener::bind("127.0.0.1:0").expect("a port");
        let address = format!("http://{}", closed.local_addr().expect("its address"));
        drop(closed);
        let http =
            Http::new(&address, false, &Account::default(), None, "test", words).expect("made");
        let refused = http.get("/", until()).expect_err("nothing there");
        assert!(
            refused.to_string().contains("Nothing took the connection"),
            "{refused}"
        );
    }
}
