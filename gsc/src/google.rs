//! Google, as the plugin speaks to it: a service account's key, the token it is given for it (a
//! JWT signed RS256 by ring, exchanged at Google's token address), and Search Console's requests.
//! The key's private key never leaves this file but as a signature; no error says it.

use std::time::{Duration, Instant};

use anyhow::{Context as _, Result, anyhow, bail};
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use chrono::NaiveDate;
use percent_encoding::{NON_ALPHANUMERIC, utf8_percent_encode};
use ring::rand::SystemRandom;
use ring::signature::{RSA_PKCS1_SHA256, RsaKeyPair};
use rustls_pki_types::PrivatePkcs8KeyDer;
use rustls_pki_types::pem::PemObject as _;
use serde_json::{Value, json};
use ut_plugin_kit::address::without_user;
use ut_plugin_kit::text::fill;

use crate::words::Words;

/// Google's token address and Search Console's API.
const TOKEN_URL: &str = "https://oauth2.googleapis.com/token";
const API_URL: &str = "https://searchconsole.googleapis.com";
/// The test-only argument naming a pretend Google (the base of both): `--pretend-google <base>`.
/// UnifyTerm never passes it.
pub const PRETEND: &str = "--pretend-google";
/// What the token may do: read Search Console, nothing else.
pub const SCOPE: &str = "https://www.googleapis.com/auth/webmasters.readonly";
/// How long a token asked for lasts (Google's most), and how long before its end it is asked
/// for again.
const TOKEN_LASTS: i64 = 3600;
const TOKEN_MARGIN: Duration = Duration::from_mins(5);
/// Each request's time.
pub const REQUEST_WITHIN: Duration = Duration::from_secs(20);
/// The most bytes an answer may be.
const ANSWER_MOST: u64 = 16 * 1024 * 1024;
/// The most rows a performance query gives (Google's most is 25,000; the design's 1,000).
pub const ROWS_MOST: usize = 1000;

/// A service account's key, as its JSON file holds it.
pub struct Key {
    pub email: String,
    id: String,
    pair: RsaKeyPair,
}

impl std::fmt::Debug for Key {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Key")
            .field("email", &self.email)
            .finish_non_exhaustive()
    }
}

impl Key {
    /// The key in `json` (the whole file Google gives). Refused with a reason in `words`, never
    /// with the key.
    pub fn read(json: &str, words: &Words) -> Result<Self> {
        let value: Value =
            serde_json::from_str(json.trim()).map_err(|_| anyhow!("{}", words.key_not_json))?;
        let text = |name: &str| {
            value
                .get(name)
                .and_then(Value::as_str)
                .map(str::trim)
                .unwrap_or_default()
                .to_owned()
        };
        let kind = text("type");
        if kind != "service_account" {
            let kind = format!("{:?}", if kind.is_empty() { "none" } else { &kind });
            bail!("{}", fill(words.key_not_service, &[("kind", &kind)]));
        }
        let email = text("client_email");
        if email.is_empty() {
            bail!("{}", words.key_no_email);
        }
        let pem = text("private_key");
        let der = PrivatePkcs8KeyDer::from_pem_slice(pem.as_bytes())
            .map_err(|_| anyhow!("{}", words.key_not_pem))?;
        let pair = RsaKeyPair::from_pkcs8(der.secret_pkcs8_der())
            .map_err(|_| anyhow!("{}", words.key_not_rsa))?;
        Ok(Self {
            email,
            id: text("private_key_id"),
            pair,
        })
    }

    /// The JWT asking `audience` for a token of [`SCOPE`], made at `now` (seconds since 1970).
    pub fn assertion(
        &self,
        audience: &str,
        now: i64,
    ) -> std::result::Result<String, ring::error::Unspecified> {
        let mut header = json!({"alg": "RS256", "typ": "JWT"});
        if !self.id.is_empty() {
            header["kid"] = json!(self.id);
        }
        let claims = json!({"iss": self.email, "scope": SCOPE, "aud": audience,
                            "iat": now, "exp": now + TOKEN_LASTS});
        let signed = format!(
            "{}.{}",
            URL_SAFE_NO_PAD.encode(header.to_string()),
            URL_SAFE_NO_PAD.encode(claims.to_string())
        );
        let mut signature = vec![0; self.pair.public().modulus_len()];
        self.pair.sign(
            &RSA_PKCS1_SHA256,
            &SystemRandom::new(),
            signed.as_bytes(),
            &mut signature,
        )?;
        Ok(format!("{signed}.{}", URL_SAFE_NO_PAD.encode(signature)))
    }
}

/// Google said nothing at all (no connection, no answer in time): not a refusal of the key.
/// Its text is the whole sentence, in the person's words.
#[derive(Debug)]
pub struct Unanswered(String);

impl std::fmt::Display for Unanswered {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl std::error::Error for Unanswered {}

/// A token Google gave, and until when it is used.
#[derive(Debug, Clone)]
pub struct Token {
    pub value: String,
    pub until: Instant,
}

/// A property of the account: its address (`sc-domain:example.com`, `https://example.com/`)
/// and the account's permission on it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Site {
    pub url: String,
    pub permission: String,
}

/// The four numbers Search Console gives for anything.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Numbers {
    pub clicks: f64,
    pub impressions: f64,
    pub ctr: f64,
    pub position: f64,
}

/// A row of a performance query: its keys (one a dimension asked), its numbers.
#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    pub keys: Vec<String>,
    pub numbers: Numbers,
}

/// A performance query: days, dimensions, an optional filter (a dimension equal to words).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Query {
    pub start: NaiveDate,
    pub end: NaiveDate,
    pub dimensions: Vec<String>,
    pub filter: Option<(String, String)>,
    pub rows: usize,
}

/// A sitemap as Google read it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Sitemap {
    pub path: String,
    pub kind: String,
    pub index: bool,
    pub pending: bool,
    pub submitted: Option<i64>,
    pub downloaded: Option<i64>,
    pub errors: u64,
    pub warnings: u64,
    /// Pages submitted, by type of content (web, image, video).
    pub contents: Vec<(String, u64)>,
}

impl Sitemap {
    pub fn pages(&self) -> u64 {
        self.contents.iter().map(|(_, count)| count).sum()
    }
}

/// Google's addresses, and how to reach them.
#[derive(Debug, Clone)]
pub struct Google {
    agent: ureq::Agent,
    direct: ureq::Agent,
    token_url: String,
    api: String,
    words: &'static Words,
}

impl Google {
    /// Google, through `proxy` when given; a pretend Google when the argument [`PRETEND`] names
    /// one.
    pub fn new(proxy: Option<&str>, user_agent: &str, words: &'static Words) -> Result<Self> {
        let config = || {
            ureq::Agent::config_builder()
                .http_status_as_error(false)
                .timeout_global(Some(REQUEST_WITHIN))
                .user_agent(user_agent)
        };
        let mut through = config();
        if let Some(proxy) = proxy {
            through = through
                .proxy(Some(ureq::Proxy::new(proxy).with_context(|| {
                    format!("the proxy {}", without_user(proxy))
                })?));
        }
        let pretend = std::env::args().skip_while(|one| one != PRETEND).nth(1);
        let (token_url, api) = match pretend {
            Some(base) if !base.trim().is_empty() => {
                let base = base.trim().trim_end_matches('/').to_owned();
                (format!("{base}/token"), base)
            }
            _ => (TOKEN_URL.to_owned(), API_URL.to_owned()),
        };
        Ok(Self {
            agent: through.build().into(),
            direct: config().proxy(None).build().into(),
            token_url,
            api,
            words,
        })
    }

    /// No answer from Google, said in the person's words.
    fn unanswered(&self, error: &ureq::Error) -> anyhow::Error {
        anyhow::Error::new(Unanswered(fill(
            self.words.unanswered,
            &[("why", &error.to_string())],
        )))
    }

    fn agent_for(&self, url: &str) -> &ureq::Agent {
        if ut_plugin_kit::address::is_loopback(url) {
            &self.direct
        } else {
            &self.agent
        }
    }

    /// A token for `key`.
    pub fn token(&self, key: &Key) -> Result<Token> {
        let asked = Instant::now();
        let assertion = key
            .assertion(&self.token_url, chrono::Utc::now().timestamp())
            .map_err(|_| anyhow!("{}", self.words.key_cannot_sign))?;
        let form = format!(
            "grant_type={}&assertion={assertion}",
            utf8_percent_encode(
                "urn:ietf:params:oauth:grant-type:jwt-bearer",
                NON_ALPHANUMERIC
            )
        );
        let answer = self
            .agent_for(&self.token_url)
            .post(&self.token_url)
            .content_type("application/x-www-form-urlencoded")
            .send(form)
            .map_err(|error| self.unanswered(&error))?;
        let body = answered(self.words, answer)?;
        let value = body
            .get("access_token")
            .and_then(Value::as_str)
            .filter(|token| !token.is_empty())
            .with_context(|| self.words.no_token)?
            .to_owned();
        let lasts = body.get("expires_in").and_then(Value::as_u64).unwrap_or(0);
        let until = asked + Duration::from_secs(lasts).saturating_sub(TOKEN_MARGIN);
        Ok(Token { value, until })
    }

    fn get(&self, token: &Token, path: &str) -> Result<Value> {
        let url = format!("{}/{path}", self.api);
        let answer = self
            .agent_for(&url)
            .get(&url)
            .header("Authorization", &format!("Bearer {}", token.value))
            .call()
            .map_err(|error| self.unanswered(&error))?;
        answered(self.words, answer)
    }

    fn post(&self, token: &Token, path: &str, body: &Value) -> Result<Value> {
        let url = format!("{}/{path}", self.api);
        let answer = self
            .agent_for(&url)
            .post(&url)
            .header("Authorization", &format!("Bearer {}", token.value))
            .content_type("application/json")
            .send(body.to_string())
            .map_err(|error| self.unanswered(&error))?;
        answered(self.words, answer)
    }

    /// The account's properties, by address.
    pub fn sites(&self, token: &Token) -> Result<Vec<Site>> {
        let answer = self.get(token, "webmasters/v3/sites")?;
        let mut sites: Vec<Site> = answer
            .get("siteEntry")
            .and_then(Value::as_array)
            .map(|entries| {
                entries
                    .iter()
                    .filter_map(|entry| {
                        Some(Site {
                            url: entry.get("siteUrl")?.as_str()?.to_owned(),
                            permission: entry
                                .get("permissionLevel")
                                .and_then(Value::as_str)
                                .unwrap_or_default()
                                .to_owned(),
                        })
                    })
                    .collect()
            })
            .unwrap_or_default();
        sites.sort_by(|a, b| a.url.cmp(&b.url));
        Ok(sites)
    }

    /// A performance query of `site`.
    pub fn query(&self, token: &Token, site: &str, query: &Query) -> Result<Vec<Row>> {
        let mut body = json!({
            "startDate": query.start.format("%Y-%m-%d").to_string(),
            "endDate": query.end.format("%Y-%m-%d").to_string(),
            "dimensions": query.dimensions,
            "rowLimit": query.rows.clamp(1, ROWS_MOST),
            "dataState": "all",
            "type": "web",
        });
        if let Some((dimension, expression)) = &query.filter {
            body["dimensionFilterGroups"] = json!([{"filters": [
                {"dimension": dimension, "operator": "equals", "expression": expression}]}]);
        }
        let answer = self.post(
            token,
            &format!(
                "webmasters/v3/sites/{}/searchAnalytics/query",
                encoded(site)
            ),
            &body,
        )?;
        Ok(answer
            .get("rows")
            .and_then(Value::as_array)
            .map(|rows| rows.iter().map(row_of).collect())
            .unwrap_or_default())
    }

    /// The sitemaps of `site`, by address.
    pub fn sitemaps(&self, token: &Token, site: &str) -> Result<Vec<Sitemap>> {
        let answer = self.get(
            token,
            &format!("webmasters/v3/sites/{}/sitemaps", encoded(site)),
        )?;
        let mut sitemaps: Vec<Sitemap> = answer
            .get("sitemap")
            .and_then(Value::as_array)
            .map(|all| all.iter().map(sitemap_of).collect())
            .unwrap_or_default();
        sitemaps.sort_by(|a, b| a.path.cmp(&b.path));
        Ok(sitemaps)
    }

    /// Google's index state of `page` of `site` (its `inspectionResult`).
    pub fn inspect(&self, token: &Token, site: &str, page: &str, language: &str) -> Result<Value> {
        let answer = self.post(
            token,
            "v1/urlInspection/index:inspect",
            &json!({"inspectionUrl": page, "siteUrl": site, "languageCode": language}),
        )?;
        answer
            .get("inspectionResult")
            .cloned()
            .context("Google gave no inspection result")
    }
}

/// `site` as a part of a request's path: every character but letters and digits escaped.
pub fn encoded(site: &str) -> String {
    utf8_percent_encode(site, NON_ALPHANUMERIC).to_string()
}

/// The answer's JSON, or Google's own words for why not.
fn answered(words: &Words, mut answer: ureq::http::Response<ureq::Body>) -> Result<Value> {
    let status = answer.status().as_u16();
    let bytes = answer
        .body_mut()
        .with_config()
        .limit(ANSWER_MOST)
        .read_to_vec()
        .map_err(|error| {
            anyhow!(
                "{}",
                fill(words.answer_unread, &[("why", &error.to_string())])
            )
        })?;
    let value: Option<Value> = serde_json::from_slice(&bytes).ok();
    if (200..300).contains(&status) {
        return value.with_context(|| words.answer_not_json);
    }
    let said = value.as_ref().map(said_of).unwrap_or_default();
    if said.is_empty() {
        bail!(
            "{}",
            fill(words.google_said, &[("status", &status.to_string())])
        );
    }
    bail!("{}", ut_plugin_kit::text::one_line(&said))
}

/// Google's words in an error: `STATUS: message` from the API, `error: description` from the
/// token address.
fn said_of(value: &Value) -> String {
    let text = |value: Option<&Value>| {
        value
            .and_then(Value::as_str)
            .unwrap_or_default()
            .trim()
            .to_owned()
    };
    match value.get("error") {
        Some(Value::Object(error)) => {
            let status = text(error.get("status"));
            let message = text(error.get("message"));
            match (status.is_empty(), message.is_empty()) {
                (false, false) => format!("{status}: {message}"),
                (true, false) => message,
                _ => status,
            }
        }
        Some(Value::String(code)) => {
            let description = text(value.get("error_description"));
            if description.is_empty() {
                code.clone()
            } else {
                format!("{code}: {description}")
            }
        }
        _ => String::new(),
    }
}

fn number(value: &Value, name: &str) -> f64 {
    value.get(name).and_then(Value::as_f64).unwrap_or(0.0)
}

fn row_of(value: &Value) -> Row {
    Row {
        keys: value
            .get("keys")
            .and_then(Value::as_array)
            .map(|keys| {
                keys.iter()
                    .map(|key| key.as_str().unwrap_or_default().to_owned())
                    .collect()
            })
            .unwrap_or_default(),
        numbers: Numbers {
            clicks: number(value, "clicks"),
            impressions: number(value, "impressions"),
            ctr: number(value, "ctr"),
            position: number(value, "position"),
        },
    }
}

/// A count Google writes as a string (int64) or a number.
fn count(value: Option<&Value>) -> u64 {
    match value {
        Some(Value::String(text)) => text.trim().parse().unwrap_or(0),
        Some(value) => value.as_u64().unwrap_or(0),
        None => 0,
    }
}

/// An RFC 3339 moment as milliseconds since 1970.
fn moment(value: Option<&Value>) -> Option<i64> {
    let text = value?.as_str()?;
    chrono::DateTime::parse_from_rfc3339(text)
        .ok()
        .map(|at| at.timestamp_millis())
}

fn sitemap_of(value: &Value) -> Sitemap {
    let mut contents: Vec<(String, u64)> = value
        .get("contents")
        .and_then(Value::as_array)
        .map(|contents| {
            contents
                .iter()
                .map(|one| {
                    (
                        one.get("type")
                            .and_then(Value::as_str)
                            .unwrap_or_default()
                            .to_owned(),
                        count(one.get("submitted")),
                    )
                })
                .collect()
        })
        .unwrap_or_default();
    contents.sort();
    Sitemap {
        path: value
            .get("path")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned(),
        kind: value
            .get("type")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned(),
        index: value
            .get("isSitemapsIndex")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        pending: value
            .get("isPending")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        submitted: moment(value.get("lastSubmitted")),
        downloaded: moment(value.get("lastDownloaded")),
        errors: count(value.get("errors")),
        warnings: count(value.get("warnings")),
        contents,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn google_s_words_are_said_as_it_says_them() {
        assert_eq!(
            said_of(
                &json!({"error": {"code": 403, "status": "PERMISSION_DENIED",
                "message": "User does not have sufficient permission for site 'https://made-up.example/'."}})
            ),
            "PERMISSION_DENIED: User does not have sufficient permission for site 'https://made-up.example/'."
        );
        assert_eq!(
            said_of(
                &json!({"error": "invalid_grant", "error_description": "Invalid JWT Signature."})
            ),
            "invalid_grant: Invalid JWT Signature."
        );
        assert_eq!(said_of(&json!({"error": "invalid_grant"})), "invalid_grant");
        assert_eq!(said_of(&json!({"nothing": 1})), "");
    }

    #[test]
    fn a_property_is_escaped_whole_in_a_path() {
        assert_eq!(
            encoded("sc-domain:made-up.example"),
            "sc%2Ddomain%3Amade%2Dup%2Eexample"
        );
        assert_eq!(
            encoded("https://made-up.example/"),
            "https%3A%2F%2Fmade%2Dup%2Eexample%2F"
        );
    }

    #[test]
    fn a_sitemap_s_counts_are_read_as_google_writes_them() {
        let sitemap = sitemap_of(&json!({
            "path": "https://made-up.example/sitemap.xml", "type": "sitemap",
            "isPending": false, "isSitemapsIndex": false,
            "lastSubmitted": "2026-12-01T08:00:00.000Z", "lastDownloaded": "2026-12-10T08:00:00Z",
            "warnings": "2", "errors": "1",
            "contents": [{"type": "web", "submitted": "120", "indexed": "0"},
                         {"type": "image", "submitted": 30}]}));
        assert_eq!(sitemap.errors, 1);
        assert_eq!(sitemap.warnings, 2);
        assert_eq!(sitemap.pages(), 150);
        assert_eq!(
            sitemap.contents,
            [("image".to_owned(), 30), ("web".to_owned(), 120)]
        );
        assert_eq!(sitemap.submitted, Some(1_796_112_000_000));
    }

    #[test]
    fn a_key_that_is_not_a_service_account_s_is_refused_without_its_secret() {
        for (json, said) in [
            ("not json", "not JSON"),
            (
                r#"{"type": "authorized_user", "refresh_token": "made-up-secret"}"#,
                "authorized_user",
            ),
            (
                r#"{"type": "service_account", "private_key": "made-up-secret"}"#,
                "client_email",
            ),
            (
                r#"{"type": "service_account", "client_email": "a@b", "private_key": "made-up-secret"}"#,
                "not a PEM private key",
            ),
        ] {
            let error = Key::read(json, Words::of(false))
                .expect_err("refused")
                .to_string();
            assert!(error.contains(said), "{error}");
            assert!(!error.contains("made-up-secret"), "{error}");
        }
        let said = Key::read(r#"{"type": "authorized_user"}"#, Words::of(true))
            .expect_err("refused")
            .to_string();
        assert_eq!(
            said,
            "这不是服务账号的密钥（类型是 \"authorized_user\"）：请在 Google Cloud 的 IAM 里为服务账号创建 JSON 密钥"
        );
    }
}
