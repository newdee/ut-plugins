//! A Nacos registry read over HTTP: its services, each with its instances, in pages. Nacos 3.x
//! through its admin API (`/v3/admin/ns/service/list?withInstances=true`: READ on the namespace is
//! enough); Nacos 2.x through its console's catalog (`/v1/ns/catalog/services?withInstances=true`),
//! which answers the same details. Nothing is ever written to the registry.
//!
//! The design: `docs/design-discovery.md`, section 5.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Services asked for in one page.
pub const PAGE_SIZE: usize = 100;
/// The most pages read of one registry (5,000 services).
pub const PAGES_MOST: usize = 50;
/// The most bytes of one answer.
const ANSWER_MOST: u64 = 16 * 1024 * 1024;
/// How long before its end a token is taken as ended.
const TOKEN_MARGIN: Duration = Duration::from_secs(60);
/// What a server's error text is cut to.
const SAID_MOST: usize = 300;

/// The Nacos a registry is: its paths and how a token goes with a request.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Version {
    #[serde(rename = "3")]
    V3,
    #[serde(rename = "2")]
    V2,
}

impl Version {
    pub fn shown(self) -> &'static str {
        match self {
            Self::V3 => "3.x",
            Self::V2 => "2.x",
        }
    }

    fn other(self) -> Self {
        match self {
            Self::V3 => Self::V2,
            Self::V2 => Self::V3,
        }
    }

    fn login_path(self) -> &'static str {
        match self {
            Self::V3 => "/v3/auth/user/login",
            Self::V2 => "/v1/auth/login",
        }
    }

    fn list_path(self) -> &'static str {
        match self {
            Self::V3 => "/v3/admin/ns/service/list",
            Self::V2 => "/v1/ns/catalog/services",
        }
    }
}

/// One address of a service, as Nacos keeps it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Instance {
    pub ip: String,
    pub port: u16,
    pub healthy: bool,
    pub enabled: bool,
    pub weight: f64,
    pub cluster: String,
    #[serde(default)]
    pub metadata: BTreeMap<String, String>,
}

impl Instance {
    pub fn address(&self) -> String {
        if self.ip.contains(':') {
            format!("[{}]:{}", self.ip, self.port)
        } else {
            format!("{}:{}", self.ip, self.port)
        }
    }
}

/// A service in a group, with its instances.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Service {
    pub name: String,
    pub group: String,
    pub protect: f64,
    #[serde(default)]
    pub metadata: BTreeMap<String, String>,
    pub instances: Vec<Instance>,
}

/// What a read of a registry found.
#[derive(Debug, Clone, PartialEq)]
pub struct Read {
    pub services: Vec<Service>,
    /// More services than [`PAGES_MOST`] pages hold: the first are kept.
    pub cut: bool,
    pub version: Version,
    /// The configs, and whether they were cut; or why they could not be read.
    pub configs: Result<(Vec<Config>, bool), Failure>,
}

/// A config as the list names it. Its content is never kept in a file (configs hold passwords):
/// 2.x's list carries it, held in memory only.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Config {
    pub data_id: String,
    pub group: String,
    /// Nacos's type: yaml, properties, json, xml, text, html.
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub app: String,
    #[serde(default)]
    pub md5: String,
    #[serde(skip)]
    pub content: Option<String>,
}

/// A config whole, as one config's request answers.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Full {
    pub content: String,
    /// The content was longer than [`CONTENT_MOST`]: only its start is here.
    pub cut: bool,
    pub md5: String,
    pub kind: String,
    pub app: String,
    /// When it was last changed, in milliseconds.
    pub modified: Option<i64>,
    pub by: String,
    pub description: String,
}

/// A config's name: its group and data id.
#[derive(Debug, Clone, Copy)]
pub struct Named<'a> {
    pub group: &'a str,
    pub data_id: &'a str,
}

/// One change of a config, as its history lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Change {
    /// Nacos's id of the entry (`nid`).
    pub id: String,
    /// `I` added, `U` changed, `D` deleted.
    pub operation: String,
    pub by: String,
    pub from: String,
    pub at: Option<i64>,
}

/// Why a read failed, for the plugin to say in its words.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Failure {
    /// Neither version's paths answer: not a Nacos, or not at that address.
    NotNacos,
    /// The login was refused, or a token was refused after a new login: what the server said.
    Refused(String),
    /// A status not 2xx: the status and what the server said.
    Status(u16, String),
    /// Nacos's own error (`code` not 0): its code and message.
    Nacos(i64, String),
    /// The server could not be reached, or the answer could not be read.
    Network(String),
    /// The answer is not what Nacos answers.
    Malformed(String),
    /// The config asked is not there: 2.x answers nothing, 3.x 404 (code 20004).
    NoConfig,
    /// The read took longer than its time.
    Slow,
}

/// Where a registry is, and as whom it is read.
#[derive(Debug, Clone, Copy)]
pub struct Target<'a> {
    pub address: &'a str,
    pub namespace: &'a str,
    pub username: &'a str,
    pub password: Option<&'a str>,
}

/// A login's token, for the version it was given by, until shortly before it ends.
#[derive(Debug, Clone)]
pub struct Token {
    value: String,
    until: Instant,
    version: Version,
}

/// How requests go: each within a time, through the proxy UnifyTerm gives (never for this
/// machine).
#[derive(Debug, Clone)]
pub struct Client {
    agent: ureq::Agent,
}

/// An answer: its status and body (JSON when it is JSON, else the text in a JSON string).
struct Answer {
    status: u16,
    body: Value,
}

impl Client {
    pub fn new(within: Duration, user_agent: &str, proxy: Option<&str>) -> anyhow::Result<Self> {
        let mut config = ureq::Agent::config_builder()
            .timeout_global(Some(within))
            .http_status_as_error(false)
            .user_agent(user_agent);
        if let Some(proxy) = proxy {
            config = config.proxy(Some(ureq::Proxy::new(proxy).map_err(|error| {
                anyhow::anyhow!(
                    "the proxy {}: {error}",
                    ut_plugin_kit::address::without_user(proxy)
                )
            })?));
        }
        Ok(Self {
            agent: config.build().into(),
        })
    }

    /// Reads `target`'s services and instances, trying `hint` first (the version found last time),
    /// with `token` kept between reads, by `until`.
    pub fn read(
        &self,
        target: &Target<'_>,
        token: &mut Option<Token>,
        hint: Option<Version>,
        until: Instant,
    ) -> Result<Read, Failure> {
        let first = hint.unwrap_or(Version::V3);
        match self.read_as(first, target, token, until) {
            Err(Failure::NotNacos) => self.read_as(first.other(), target, token, until),
            other => other,
        }
    }

    fn read_as(
        &self,
        version: Version,
        target: &Target<'_>,
        token: &mut Option<Token>,
        until: Instant,
    ) -> Result<Read, Failure> {
        let namespace = encoded(target.namespace.trim());
        let (items, cut) = self.paged(version, target, token, until, |page| {
            format!(
                "{}?namespaceId={namespace}&withInstances=true&pageNo={page}&pageSize={PAGE_SIZE}",
                version.list_path()
            )
        })?;
        // One service Nacos describes oddly (no name) is left out; the others are read.
        let services = in_order(
            items
                .iter()
                .filter_map(|item| service_of(item).ok())
                .collect(),
        );
        // The configs, in the same read: their failure (no right to read them, an old server) is
        // the configs' own, and the services stand.
        let configs = self.configs_as(version, target, token, until);
        Ok(Read {
            services,
            cut,
            version,
            configs,
        })
    }

    fn configs_as(
        &self,
        version: Version,
        target: &Target<'_>,
        token: &mut Option<Token>,
        until: Instant,
    ) -> Result<(Vec<Config>, bool), Failure> {
        let namespace = encoded(target.namespace.trim());
        let tenant = encoded(tenant_of(target.namespace));
        let (items, cut) = self.paged(version, target, token, until, |page| match version {
            Version::V3 => format!(
                "/v3/admin/cs/config/list?namespaceId={namespace}&pageNo={page}&pageSize={PAGE_SIZE}"
            ),
            Version::V2 => format!(
                "/v1/cs/configs?search=blur&dataId=&group=&tenant={tenant}&pageNo={page}&pageSize={PAGE_SIZE}"
            ),
        })?;
        let mut configs: Vec<Config> = items.iter().filter_map(config_of).collect();
        configs.sort_by(|a, b| {
            a.group
                .cmp(&b.group)
                .then_with(|| a.data_id.cmp(&b.data_id))
        });
        configs
            .dedup_by(|later, first| later.group == first.group && later.data_id == first.data_id);
        Ok((configs, cut))
    }

    /// One config whole: its content and when it was changed, by whom.
    pub fn config(
        &self,
        version: Version,
        target: &Target<'_>,
        token: &mut Option<Token>,
        until: Instant,
        config: Named<'_>,
    ) -> Result<Full, Failure> {
        let Named { group, data_id } = config;
        let path = match version {
            Version::V3 => format!(
                "/v3/admin/cs/config?dataId={}&groupName={}&namespaceId={}",
                encoded(data_id),
                encoded(group),
                encoded(target.namespace.trim())
            ),
            Version::V2 => format!(
                "/v1/cs/configs?show=all&dataId={}&group={}&tenant={}",
                encoded(data_id),
                encoded(group),
                encoded(tenant_of(target.namespace))
            ),
        };
        let body = match self.ask(version, target, token, until, &path) {
            Err(Failure::Status(404, _) | Failure::Nacos(20004, _)) => {
                return Err(Failure::NoConfig);
            }
            other => other?,
        };
        if body.as_str().is_some_and(|text| text.trim().is_empty()) || body.is_null() {
            return Err(Failure::NoConfig);
        }
        full_of(&body)
    }

    /// A config's changes, newest first: the last [`PAGE_SIZE`] Nacos keeps.
    pub fn history(
        &self,
        version: Version,
        target: &Target<'_>,
        token: &mut Option<Token>,
        until: Instant,
        config: Named<'_>,
    ) -> Result<Vec<Change>, Failure> {
        let Named { group, data_id } = config;
        let path = match version {
            Version::V3 => format!(
                "/v3/admin/cs/history/list?dataId={}&groupName={}&namespaceId={}&pageNo=1&pageSize={PAGE_SIZE}",
                encoded(data_id),
                encoded(group),
                encoded(target.namespace.trim())
            ),
            Version::V2 => format!(
                "/v1/cs/history?search=accurate&dataId={}&group={}&tenant={}&pageNo=1&pageSize={PAGE_SIZE}",
                encoded(data_id),
                encoded(group),
                encoded(tenant_of(target.namespace))
            ),
        };
        let (items, _) = page_of(self.ask(version, target, token, until, &path)?)?;
        Ok(items.iter().filter_map(change_of).collect())
    }

    /// The content a change's entry holds: what the config was before it (Nacos keeps the old
    /// content with an update or a delete, the new one with an add).
    pub fn change_content(
        &self,
        version: Version,
        target: &Target<'_>,
        token: &mut Option<Token>,
        until: Instant,
        config: Named<'_>,
        id: &str,
    ) -> Result<String, Failure> {
        let Named { group, data_id } = config;
        let path = match version {
            Version::V3 => format!(
                "/v3/admin/cs/history?nid={}&dataId={}&groupName={}&namespaceId={}",
                encoded(id),
                encoded(data_id),
                encoded(group),
                encoded(target.namespace.trim())
            ),
            Version::V2 => format!(
                "/v1/cs/history?nid={}&dataId={}&group={}&tenant={}",
                encoded(id),
                encoded(data_id),
                encoded(group),
                encoded(tenant_of(target.namespace))
            ),
        };
        let body = self.ask(version, target, token, until, &path)?;
        Ok(content_of(&body))
    }

    /// Every page of a list (at most [`PAGES_MOST`]), logged in again once when the token is
    /// refused; whether the list was cut.
    fn paged(
        &self,
        version: Version,
        target: &Target<'_>,
        token: &mut Option<Token>,
        until: Instant,
        path: impl Fn(usize) -> String,
    ) -> Result<(Vec<Value>, bool), Failure> {
        let mut all = Vec::new();
        let mut page = 1;
        loop {
            let body = self.answered(version, target, token, until, &path(page), page == 1)?;
            let (items, pages) = page_of(body)?;
            let got = items.len();
            all.extend(items);
            let last = pages.map_or(got < PAGE_SIZE, |pages| page >= pages) || got == 0;
            if last || page >= PAGES_MOST {
                return Ok((all, !last));
            }
            page += 1;
        }
    }

    /// One request's answer, Nacos's `{code, data}` taken off.
    fn ask(
        &self,
        version: Version,
        target: &Target<'_>,
        token: &mut Option<Token>,
        until: Instant,
        path: &str,
    ) -> Result<Value, Failure> {
        unwrapped(self.answered(version, target, token, until, path, false)?)
    }

    /// One request: logged in first when a username is set, and again once when the server no
    /// longer takes the token. `first`: a 404 there says the server is not this version.
    fn answered(
        &self,
        version: Version,
        target: &Target<'_>,
        token: &mut Option<Token>,
        until: Instant,
        path: &str,
        first: bool,
    ) -> Result<Value, Failure> {
        let url = format!("{}{path}", base_of(target.address));
        let mut logged_in_now = false;
        loop {
            if Instant::now() >= until {
                return Err(Failure::Slow);
            }
            let held = self.token_for(version, target, token, until)?;
            let answer = self.get(version, &url, held.as_deref())?;
            match answer.status {
                404 if first => return Err(Failure::NotNacos),
                401 | 403 if held.is_some() && !logged_in_now => {
                    // A token the server no longer takes (it restarted, its key changed): one new
                    // login, then the same request again.
                    *token = None;
                    logged_in_now = true;
                }
                401 | 403 => return Err(Failure::Refused(said(&answer.body))),
                status if !(200..300).contains(&status) => {
                    // A 2.x server asked a 3.x path may answer 400 or 501 with its own page.
                    if first && version == Version::V3 && is_not_found_page(&answer.body) {
                        return Err(Failure::NotNacos);
                    }
                    return Err(Failure::Status(status, said(&answer.body)));
                }
                _ => return Ok(answer.body),
            }
        }
    }
    /// The token to send: none without a username; the one kept while it holds; else a new login.
    fn token_for(
        &self,
        version: Version,
        target: &Target<'_>,
        token: &mut Option<Token>,
        until: Instant,
    ) -> Result<Option<String>, Failure> {
        if target.username.trim().is_empty() {
            return Ok(None);
        }
        if let Some(kept) = token.as_ref()
            && kept.version == version
            && Instant::now() < kept.until
        {
            return Ok(Some(kept.value.clone()));
        }
        if Instant::now() >= until {
            return Err(Failure::Slow);
        }
        let url = format!("{}{}", base_of(target.address), version.login_path());
        let mut request = self.agent.post(&url);
        if ut_plugin_kit::address::is_loopback(&url) {
            request = request.config().proxy(None).build();
        }
        let response = request
            .send_form([
                ("username", target.username.trim()),
                ("password", target.password.unwrap_or_default()),
            ])
            .map_err(|error| Failure::Network(error.to_string()))?;
        let answer = answer_of(response)?;
        match answer.status {
            404 => return Err(Failure::NotNacos),
            401 | 403 => return Err(Failure::Refused(said(&answer.body))),
            status if !(200..300).contains(&status) => {
                if version == Version::V3 && is_not_found_page(&answer.body) {
                    return Err(Failure::NotNacos);
                }
                return Err(Failure::Status(status, said(&answer.body)));
            }
            _ => {}
        }
        let body = unwrapped(answer.body)?;
        let value = body
            .get("accessToken")
            .and_then(Value::as_str)
            .filter(|value| !value.is_empty())
            .ok_or_else(|| Failure::Malformed("no accessToken in the login's answer".into()))?
            .to_owned();
        let ttl = body
            .get("tokenTtl")
            .and_then(Value::as_u64)
            .unwrap_or(18_000);
        let lasts = Duration::from_secs(ttl).saturating_sub(TOKEN_MARGIN);
        *token = Some(Token {
            value: value.clone(),
            until: Instant::now() + lasts,
            version,
        });
        Ok(Some(value))
    }

    fn get(&self, version: Version, url: &str, token: Option<&str>) -> Result<Answer, Failure> {
        let url = match (version, token) {
            // 2.x reads the token as a query parameter.
            (Version::V2, Some(token)) => format!("{url}&accessToken={}", encoded(token)),
            _ => url.to_owned(),
        };
        let mut request = self.agent.get(&url);
        if ut_plugin_kit::address::is_loopback(&url) {
            request = request.config().proxy(None).build();
        }
        if let (Version::V3, Some(token)) = (version, token) {
            request = request.header("accessToken", token);
        }
        let response = request
            .call()
            .map_err(|error| Failure::Network(error.to_string()))?;
        answer_of(response)
    }
}

fn answer_of(mut response: ureq::http::Response<ureq::Body>) -> Result<Answer, Failure> {
    let status = response.status().as_u16();
    let bytes = response
        .body_mut()
        .with_config()
        .limit(ANSWER_MOST)
        .read_to_vec()
        .map_err(|error| Failure::Network(format!("reading the answer: {error}")))?;
    let body = serde_json::from_slice(&bytes)
        .unwrap_or_else(|_| Value::String(String::from_utf8_lossy(&bytes).into_owned()));
    Ok(Answer { status, body })
}

/// Services by name, then group, each once: a registry's own order may change from one read to
/// the next, and a server that pages badly may give one twice (the first is kept).
fn in_order(mut services: Vec<Service>) -> Vec<Service> {
    services.sort_by(|a, b| a.name.cmp(&b.name).then_with(|| a.group.cmp(&b.group)));
    services.dedup_by(|later, first| later.name == first.name && later.group == first.group);
    services
}

/// The address with its context path: `/nacos` when it names none.
pub fn base_of(address: &str) -> String {
    let address = address.trim().trim_end_matches('/');
    let after_scheme = address.split_once("://").map_or(address, |(_, rest)| rest);
    if after_scheme.contains('/') {
        address.to_owned()
    } else {
        format!("{address}/nacos")
    }
}

/// Whether `address` is one the plugin reads: http or https, with a host.
pub fn is_address(address: &str) -> bool {
    let lower = address.trim().to_ascii_lowercase();
    let rest = lower
        .strip_prefix("http://")
        .or_else(|| lower.strip_prefix("https://"));
    rest.is_some_and(|rest| !rest.is_empty() && !rest.starts_with('/'))
}

/// A value as a query parameter writes it.
fn encoded(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            out.push(char::from(byte));
        } else {
            let _ = write!(out, "%{byte:02X}");
        }
    }
    out
}

/// What a server said in an error answer: Nacos's message, else its text, on one line, shortened.
fn said(body: &Value) -> String {
    let text = match body {
        Value::String(text) => text.clone(),
        Value::Object(object) => ["message", "msg", "error", "data"]
            .iter()
            .find_map(|key| object.get(*key).and_then(Value::as_str))
            .map_or_else(|| body.to_string(), str::to_owned),
        other => other.to_string(),
    };
    ut_plugin_kit::text::shortened(&ut_plugin_kit::text::one_line(&text), SAID_MOST)
}

/// A 2.x server's answer to a path it does not have (Spring's error page or its JSON).
fn is_not_found_page(body: &Value) -> bool {
    let text = said(body).to_ascii_lowercase();
    text.contains("not found") || text.contains("no handler") || text.contains("not supported")
}

/// Nacos's `{code, message, data}` taken off; an answer without it is its own data (2.x's
/// console answers bare).
fn unwrapped(body: Value) -> Result<Value, Failure> {
    let Value::Object(object) = &body else {
        return Ok(body);
    };
    if !(object.contains_key("code") && object.contains_key("data")) {
        return Ok(body);
    }
    let code = object.get("code").and_then(Value::as_i64).unwrap_or(0);
    if code != 0 && code != 200 {
        let message = object
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or_default();
        return Err(Failure::Nacos(
            code,
            ut_plugin_kit::text::shortened(&ut_plugin_kit::text::one_line(message), SAID_MOST),
        ));
    }
    let Value::Object(mut object) = body else {
        return Err(Failure::Malformed("not an object".into()));
    };
    Ok(object.remove("data").unwrap_or(Value::Null))
}

/// A page's services, and how many pages there are when it says.
fn page_of(body: Value) -> Result<(Vec<Value>, Option<usize>), Failure> {
    match unwrapped(body)? {
        Value::Array(items) => Ok((items, None)),
        Value::Object(mut object) => {
            let pages = object
                .get("pagesAvailable")
                .and_then(Value::as_u64)
                .and_then(|pages| usize::try_from(pages).ok());
            match object.remove("pageItems") {
                Some(Value::Array(items)) => Ok((items, pages)),
                Some(Value::Null) | None if object.contains_key("totalCount") => {
                    Ok((Vec::new(), pages))
                }
                _ => Err(Failure::Malformed(
                    "the answer has no list of services".into(),
                )),
            }
        }
        Value::Null => Ok((Vec::new(), None)),
        _ => Err(Failure::Malformed(
            "the answer has no list of services".into(),
        )),
    }
}

/// Words a registry gives (a name, a group, an address): on one line, no control characters, no
/// longer than [`NAME_MOST`].
fn plain(text: &str) -> String {
    let kept: String = text
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let line = ut_plugin_kit::text::one_line(&kept);
    let line = line.trim();
    if line.chars().count() > NAME_MOST {
        line.chars().take(NAME_MOST).collect()
    } else {
        line.to_owned()
    }
}

/// What a name is cut to.
const NAME_MOST: usize = 512;

/// The most entries kept of one metadata map.
const META_ENTRIES_MOST: usize = 64;
/// What a metadata key is cut to.
const META_KEY_MOST: usize = 200;
/// What a metadata value is cut to.
const META_VALUE_MOST: usize = 1024;

/// Metadata as text: values that are not text written as JSON; at most [`META_ENTRIES_MOST`]
/// entries, keys and values cut.
fn texts(value: Option<&Value>) -> BTreeMap<String, String> {
    let cut = |text: &str, most: usize| -> String { text.chars().take(most).collect() };
    value
        .and_then(Value::as_object)
        .map(|object| {
            object
                .iter()
                .take(META_ENTRIES_MOST)
                .map(|(key, value)| {
                    let text = value
                        .as_str()
                        .map_or_else(|| value.to_string(), str::to_owned);
                    (cut(key, META_KEY_MOST), cut(&text, META_VALUE_MOST))
                })
                .collect()
        })
        .unwrap_or_default()
}

/// A service's details as Nacos gives them (`ServiceDetailInfo`).
fn service_of(item: &Value) -> Result<Service, Failure> {
    let text = |key: &str| plain(item.get(key).and_then(Value::as_str).unwrap_or_default());
    let given = [text("serviceName"), text("name")]
        .into_iter()
        .find(|name| !name.is_empty())
        .unwrap_or_default();
    // `GROUP@@name` as Nacos writes a grouped name.
    let (in_name, name) = match given.split_once("@@") {
        Some((group, bare)) => (group.to_owned(), bare.to_owned()),
        None => (String::new(), given),
    };
    if name.is_empty() {
        return Err(Failure::Malformed("a service without a name".into()));
    }
    let group = [text("groupName"), in_name]
        .into_iter()
        .find(|group| !group.is_empty())
        .unwrap_or_else(|| "DEFAULT_GROUP".to_owned());
    let mut instances = Vec::new();
    if let Some(clusters) = item.get("clusterMap").and_then(Value::as_object) {
        for (cluster_key, cluster) in clusters {
            let cluster_name = plain(
                cluster
                    .get("clusterName")
                    .and_then(Value::as_str)
                    .filter(|name| !name.is_empty())
                    .unwrap_or(cluster_key),
            );
            for host in cluster
                .get("hosts")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
            {
                instances.push(instance_of(host, &cluster_name));
            }
        }
    }
    instances.sort_by(|a, b| {
        a.cluster
            .cmp(&b.cluster)
            .then_with(|| a.address().cmp(&b.address()))
    });
    Ok(Service {
        name,
        group,
        protect: item
            .get("protectThreshold")
            .and_then(Value::as_f64)
            .unwrap_or(0.0),
        metadata: texts(item.get("metadata")),
        instances,
    })
}

fn instance_of(host: &Value, cluster: &str) -> Instance {
    let flag = |keys: &[&str], default: bool| {
        keys.iter()
            .find_map(|key| host.get(*key).and_then(Value::as_bool))
            .unwrap_or(default)
    };
    Instance {
        ip: plain(host.get("ip").and_then(Value::as_str).unwrap_or_default()),
        port: host
            .get("port")
            .and_then(Value::as_u64)
            .and_then(|port| u16::try_from(port).ok())
            .unwrap_or(0),
        healthy: flag(&["valid", "healthy"], false),
        enabled: flag(&["enabled"], true),
        weight: host.get("weight").and_then(Value::as_f64).unwrap_or(1.0),
        cluster: host
            .get("clusterName")
            .and_then(Value::as_str)
            .filter(|name| !name.is_empty())
            .map_or_else(|| cluster.to_owned(), plain),
        metadata: texts(host.get("metadata")),
    }
}

/// The namespace as 2.x's config paths name it: the public one is the empty tenant.
fn tenant_of(namespace: &str) -> &str {
    let namespace = namespace.trim();
    if namespace == "public" { "" } else { namespace }
}

/// What a config's content is cut to (more is not shown).
pub const CONTENT_MOST: usize = 1024 * 1024;

fn text_at(item: &Value, keys: &[&str]) -> String {
    keys.iter()
        .find_map(|key| item.get(*key).and_then(Value::as_str))
        .map(plain)
        .unwrap_or_default()
}

/// Content as Nacos gives it: whole (its lines kept), cut to [`CONTENT_MOST`] bytes.
fn content_of(item: &Value) -> String {
    content_kept(item).0
}

/// Content as Nacos gives it, cut to [`CONTENT_MOST`] bytes at a character's end, and whether
/// it was cut (said by the cut itself: a cut before a long character leaves fewer bytes).
fn content_kept(item: &Value) -> (String, bool) {
    let content = item
        .get("content")
        .and_then(Value::as_str)
        .unwrap_or_default();
    if content.len() <= CONTENT_MOST {
        return (content.to_owned(), false);
    }
    let mut end = CONTENT_MOST;
    while !content.is_char_boundary(end) {
        end -= 1;
    }
    (content[..end].to_owned(), true)
}

/// Milliseconds from a number, or from 2.x's ISO time (`2026-12-10T16:44:06.242+08:00`); 0 is
/// none (3.1's list gives 0).
fn millis_at(item: &Value, keys: &[&str]) -> Option<i64> {
    keys.iter().find_map(|key| match item.get(*key)? {
        Value::Number(number) => number.as_i64().filter(|at| *at > 0),
        Value::String(text) => chrono::DateTime::parse_from_rfc3339(text)
            .ok()
            .map(|at| at.timestamp_millis()),
        _ => None,
    })
}

/// A config of a list: 3.x's `groupName`, 2.x's `group`.
fn config_of(item: &Value) -> Option<Config> {
    let data_id = text_at(item, &["dataId"]);
    if data_id.is_empty() {
        return None;
    }
    let group = text_at(item, &["groupName", "group"]);
    Some(Config {
        data_id,
        group: if group.is_empty() {
            "DEFAULT_GROUP".to_owned()
        } else {
            group
        },
        kind: text_at(item, &["type"]),
        app: text_at(item, &["appName"]),
        md5: text_at(item, &["md5"]),
        content: item
            .get("content")
            .and_then(Value::as_str)
            .map(|_| content_of(item)),
    })
}

fn full_of(body: &Value) -> Result<Full, Failure> {
    if !body.is_object() {
        return Err(Failure::Malformed(
            "the config's answer is not an object".into(),
        ));
    }
    let (content, cut) = content_kept(body);
    Ok(Full {
        content,
        cut,
        md5: text_at(body, &["md5"]),
        kind: text_at(body, &["type"]),
        app: text_at(body, &["appName"]),
        modified: millis_at(body, &["modifyTime", "lastModifiedTime"]),
        by: text_at(body, &["createUser", "srcUser"]),
        description: text_at(body, &["desc"]),
    })
}

fn change_of(item: &Value) -> Option<Change> {
    let id = match item.get("id")? {
        Value::String(id) => id.clone(),
        Value::Number(id) => id.to_string(),
        _ => return None,
    };
    Some(Change {
        id,
        operation: text_at(item, &["opType"]),
        by: text_at(item, &["srcUser"]),
        from: text_at(item, &["srcIp"]),
        at: millis_at(item, &["modifyTime", "lastModifiedTime"]),
    })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn an_address_gets_nacos_as_its_path_unless_it_names_one() {
        assert_eq!(
            base_of("http://127.0.0.1:8848"),
            "http://127.0.0.1:8848/nacos"
        );
        assert_eq!(
            base_of("http://127.0.0.1:8848/"),
            "http://127.0.0.1:8848/nacos"
        );
        assert_eq!(
            base_of("https://reg.example/registry/"),
            "https://reg.example/registry"
        );
        assert!(is_address("http://127.0.0.1:8848"));
        assert!(is_address(" HTTPS://reg.example "));
        assert!(!is_address("ftp://reg.example"));
        assert!(!is_address("http://"));
        assert!(!is_address("reg.example:8848"));
    }

    #[test]
    fn a_namespace_is_put_in_the_query_as_its_bytes() {
        assert_eq!(encoded("dev"), "dev");
        assert_eq!(encoded("a b&c=d"), "a%20b%26c%3Dd");
        assert_eq!(encoded("测"), "%E6%B5%8B");
    }

    #[test]
    fn a_3x_page_and_a_2x_list_give_the_same_services() {
        let detail = json!({
            "namespace": "dev", "serviceName": "orders", "groupName": "SHOP",
            "protectThreshold": 0.5, "metadata": {"team": "shop", "level": 2},
            "clusterMap": {"DEFAULT": {"clusterName": "DEFAULT", "metadata": {}, "hosts": [
                {"ip": "10.0.0.2", "port": 9090, "valid": false, "enabled": true, "weight": 1.0,
                 "metadata": {"protocol": "grpc"}},
                {"ip": "10.0.0.1", "port": 9090, "valid": true, "enabled": false, "weight": 0.5}
            ]}}
        });
        let three = json!({"code": 0, "message": "success",
            "data": {"totalCount": 1, "pageNumber": 1, "pagesAvailable": 1, "pageItems": [detail]}});
        let two = json!([detail]);
        for body in [three, two] {
            let (items, _) = page_of(body).expect("a page");
            let service = service_of(&items[0]).expect("a service");
            assert_eq!(service.name, "orders");
            assert_eq!(service.group, "SHOP");
            assert!((service.protect - 0.5).abs() < f64::EPSILON);
            assert_eq!(service.metadata["level"], "2");
            let addresses: Vec<String> = service.instances.iter().map(Instance::address).collect();
            assert_eq!(addresses, ["10.0.0.1:9090", "10.0.0.2:9090"]);
            assert!(service.instances[0].healthy && !service.instances[0].enabled);
            assert!(!service.instances[1].healthy && service.instances[1].enabled);
            assert_eq!(service.instances[1].metadata["protocol"], "grpc");
        }
    }

    #[test]
    fn a_grouped_name_and_nacos_errors_are_read() {
        let service = service_of(&json!({"name": "PAY@@gateway"})).expect("a service");
        assert_eq!(
            (service.name.as_str(), service.group.as_str()),
            ("gateway", "PAY")
        );
        assert_eq!(
            page_of(json!({"code": 20004, "message": "namespace not\nfound", "data": null})),
            Err(Failure::Nacos(20004, "namespace not found".into()))
        );
        assert!(matches!(
            page_of(json!({"code": 0, "data": {"count": 1}})),
            Err(Failure::Malformed(_))
        ));
        assert!(service_of(&json!({"groupName": "X"})).is_err());
    }

    #[test]
    fn metadata_and_names_have_bounds() {
        let big: serde_json::Map<String, Value> = (0..100)
            .map(|n| {
                (
                    format!("k{n:03}{}", "x".repeat(300)),
                    json!("v".repeat(5000)),
                )
            })
            .collect();
        let kept = texts(Some(&Value::Object(big)));
        assert_eq!(kept.len(), META_ENTRIES_MOST);
        assert!(kept.keys().all(|key| key.chars().count() == META_KEY_MOST));
        assert!(
            kept.values()
                .all(|value| value.chars().count() == META_VALUE_MOST)
        );
        let service = service_of(&json!({"serviceName": format!("a\u{7}b\n{}", "n".repeat(600))}))
            .expect("a service");
        assert!(service.name.starts_with("a b "), "{}", &service.name[..10]);
        assert_eq!(service.name.chars().count(), NAME_MOST);
    }

    #[test]
    fn services_come_in_order_each_once() {
        let named = |name: &str, group: &str| Service {
            name: name.into(),
            group: group.into(),
            protect: 0.0,
            metadata: BTreeMap::new(),
            instances: Vec::new(),
        };
        let services = in_order(vec![
            named("orders", "B"),
            named("billing", "A"),
            named("orders", "A"),
            named("orders", "B"),
        ]);
        let shown: Vec<String> = services
            .iter()
            .map(|service| format!("{}@@{}", service.group, service.name))
            .collect();
        assert_eq!(shown, ["A@@billing", "A@@orders", "B@@orders"]);
    }

    #[test]
    fn an_ipv6_instance_is_bracketed() {
        let instance = instance_of(
            &json!({"ip": "fd00::1", "port": 50051, "healthy": true}),
            "DEFAULT",
        );
        assert_eq!(instance.address(), "[fd00::1]:50051");
        assert!(instance.healthy && instance.enabled);
    }

    #[test]
    fn content_is_said_cut_by_the_cut_not_by_its_length() {
        let exactly = "a".repeat(CONTENT_MOST);
        let (kept, cut) = content_kept(&json!({"content": exactly}));
        assert_eq!(
            (kept.len(), cut),
            (CONTENT_MOST, false),
            "whole, though at the most"
        );
        // A 3-byte character across the most: the cut leaves CONTENT_MOST - 1 bytes.
        let across = format!("{}订", "a".repeat(CONTENT_MOST - 1));
        let (kept, cut) = content_kept(&json!({"content": across}));
        assert_eq!((kept.len(), cut), (CONTENT_MOST - 1, true));
    }

    /// Names come from whoever published the config: a row id's separator, a line break or a
    /// terminal's escape never reach a cell, an id or a tool's line.
    #[test]
    fn a_config_s_names_are_plain_one_line_text() {
        let config = config_of(&json!({
            "dataId": "app\u{1f}x\n\u{1b}[31mred.yaml",
            "groupName": "G\r\nROUP\u{202e}",
            "type": "yaml",
            "appName": "\u{7}shop",
        }))
        .expect("a config");
        for text in [&config.data_id, &config.group, &config.app] {
            assert!(
                !text.chars().any(|c| c.is_control() || c == '\u{202e}'),
                "{text:?}"
            );
        }
        assert!(config.data_id.ends_with("red.yaml"), "{:?}", config.data_id);
        let change = change_of(
            &json!({"id": 1, "opType": "U", "srcUser": "ops\u{1b}]0;x\u{7}",
                                       "srcIp": "10.0.0.9\n"}),
        )
        .expect("a change");
        assert!(!change.by.chars().any(char::is_control), "{:?}", change.by);
        assert_eq!(change.from, "10.0.0.9");
    }
}
