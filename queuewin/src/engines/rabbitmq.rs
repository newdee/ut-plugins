//! RabbitMQ through its management plugin's HTTP API: the queues (`/api/queues`, in pages, only
//! the columns used), their consumers (`/api/consumers`), and a peek that takes messages and puts
//! them back (`POST /api/queues/{vhost}/{name}/get`, `ack_requeue_true`). Nothing else touches a
//! message.
//!
//! Design: `docs/design-queues.md` §6.

use std::collections::BTreeMap;
use std::io::ErrorKind;
use std::time::{Duration, Instant};

use anyhow::{Result, anyhow};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, utf8_percent_encode};
use serde::Deserialize;
use serde_json::{Value, json};

use super::{
    Client, GROUPS_MOST, Group, MESSAGE_MOST, Member, Message, PEEK_MOST, Peek, Read, TOPICS_MOST,
    Target, Tls, Topic, kept_bytes, left,
};

/// Queues asked for in one page (the API's most).
const PAGE_SIZE: usize = 500;
/// The most bytes of one answer that lists queues or consumers.
const ANSWER_MOST: u64 = 64 * 1024 * 1024;
/// What a server's error text is cut to.
const SAID_MOST: usize = 200;
/// The columns of a queue read.
const QUEUE_COLUMNS: &str = "name,vhost,internal,messages_ready,messages_unacknowledged,consumers,\
state,idle_since,durable,auto_delete,exclusive,type,arguments,policy,message_stats.publish,\
message_stats.deliver_get";
/// The columns of a consumer read.
const CONSUMER_COLUMNS: &str = "consumer_tag,queue.name,queue.vhost,channel_details.peer_host";
/// The properties shown with a message's headers, in this order.
const PROPERTIES: [&str; 10] = [
    "content_type",
    "content_encoding",
    "message_id",
    "correlation_id",
    "app_id",
    "type",
    "user_id",
    "reply_to",
    "expiration",
    "priority",
];
/// What a path segment keeps as it is (RFC 3986's unreserved); the rest is percent-encoded, `/`
/// too (the default vhost is `%2F`).
const SEGMENT: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'.')
    .remove(b'_')
    .remove(b'~');

pub struct Rabbitmq {
    agent: ureq::Agent,
    /// The address with its scheme and any path prefix, no trailing `/`.
    base: String,
    /// The address as errors show it: no user or password in it.
    shown: String,
    user: String,
    /// `Basic …`; none with no user.
    authorization: Option<String>,
    /// Only this virtual host; empty: all.
    vhost: String,
    /// No proxy for this machine.
    loopback: bool,
}

/// An answer: its status and body.
struct Answer {
    status: u16,
    body: Vec<u8>,
}

impl Rabbitmq {
    pub fn connect(target: &Target, until: Instant) -> Result<Self> {
        let base = base_of(&target.address, target.tls);
        let authorization = (!target.user.trim().is_empty()).then(|| {
            let pair = format!(
                "{}:{}",
                target.user.trim(),
                target.password.as_deref().unwrap_or_default()
            );
            format!("Basic {}", STANDARD.encode(pair))
        });
        let tls = ureq::tls::TlsConfig::builder()
            .disable_verification(target.tls == Tls::Insecure)
            .build();
        let agent = ureq::Agent::config_builder()
            .http_status_as_error(false)
            .tls_config(tls)
            .user_agent(concat!("unifyterm-queues/", env!("CARGO_PKG_VERSION")))
            .build()
            .into();
        let client = Self {
            agent,
            shown: shown_of(&base),
            loopback: ut_plugin_kit::address::is_loopback(&base),
            base,
            user: target.user.trim().to_owned(),
            authorization,
            vhost: target.vhost.trim().to_owned(),
        };
        client.check(until)?;
        Ok(client)
    }

    /// Asks who the user is: the address is a management API and the account is taken. Then,
    /// with a virtual host named, that the user sees it.
    fn check(&self, until: Instant) -> Result<()> {
        let answer = self.call("/api/whoami", None, ANSWER_MOST, until)?;
        let no_api = || anyhow!("no RabbitMQ management API at {}", self.shown);
        if answer.status != 200 {
            return Err(self.failure(&answer, no_api));
        }
        let whoami: Value = serde_json::from_slice(&answer.body).map_err(|_| no_api())?;
        if whoami.get("name").and_then(Value::as_str).is_none() {
            return Err(no_api());
        }
        if !self.vhost.is_empty() {
            let path = format!("{}?page=1&page_size=1&columns=name", self.queues_path());
            let answer = self.call(&path, None, ANSWER_MOST, until)?;
            if answer.status != 200 {
                return Err(self.failure(&answer, || self.no_vhost(&self.vhost)));
            }
        }
        Ok(())
    }

    fn queues_path(&self) -> String {
        if self.vhost.is_empty() {
            "/api/queues".to_owned()
        } else {
            format!("/api/queues/{}", segment(&self.vhost))
        }
    }

    /// What a 404 means for a vhost's path; with no vhost, that the API is not there.
    fn no_vhost(&self, vhost: &str) -> anyhow::Error {
        if vhost.is_empty() {
            return anyhow!("no RabbitMQ management API at {}", self.shown);
        }
        anyhow!(
            "no virtual host \"{vhost}\" at {}: it does not exist, or the user {} has no permission on it",
            self.shown,
            self.user
        )
    }

    /// The queues, at most [`TOPICS_MOST`], by vhost and name; and whether there were more.
    fn queues(&self, until: Instant) -> Result<(Vec<Topic>, bool)> {
        let mut topics = Vec::new();
        let mut there = 0;
        for page in 1..=TOPICS_MOST.div_ceil(PAGE_SIZE) {
            let path = format!(
                "{}?page={page}&page_size={PAGE_SIZE}&sort=name&columns={QUEUE_COLUMNS}",
                self.queues_path()
            );
            let answer = self.call(&path, None, ANSWER_MOST, until)?;
            // Queues deleted since the page before: there is no more.
            if page > 1 && answer.status == 400 && error_of(&answer.body) == "page_out_of_range" {
                break;
            }
            if answer.status != 200 {
                return Err(self.failure(&answer, || self.no_vhost(&self.vhost)));
            }
            let listed = page_of(&answer.body).map_err(|error| {
                anyhow!("{} answered queues RabbitMQ does not: {error}", self.shown)
            })?;
            there = listed.filtered;
            topics.extend(listed.items.into_iter().map(topic_of));
            if page >= listed.pages {
                break;
            }
        }
        let cut = there > TOPICS_MOST || topics.len() > TOPICS_MOST;
        topics.truncate(TOPICS_MOST);
        topics.sort_by(|a, b| a.vhost.cmp(&b.vhost).then_with(|| a.name.cmp(&b.name)));
        Ok((topics, cut))
    }

    fn consumers(&self, until: Instant) -> Result<Vec<ConsumerJson>> {
        let path = if self.vhost.is_empty() {
            format!("/api/consumers?columns={CONSUMER_COLUMNS}")
        } else {
            format!(
                "/api/consumers/{}?columns={CONSUMER_COLUMNS}",
                segment(&self.vhost)
            )
        };
        let answer = self.call(&path, None, ANSWER_MOST, until)?;
        if answer.status != 200 {
            return Err(self.failure(&answer, || self.no_vhost(&self.vhost)));
        }
        serde_json::from_slice(&answer.body).map_err(|error| {
            anyhow!(
                "{} answered consumers RabbitMQ does not: {error}",
                self.shown
            )
        })
    }

    /// One request within its time: a GET, or a POST of `send` as JSON.
    fn call(&self, path: &str, send: Option<&Value>, limit: u64, until: Instant) -> Result<Answer> {
        if Instant::now() >= until {
            return Err(anyhow!("{} did not answer in time", self.shown));
        }
        let within = left(until);
        let url = format!("{}{}", self.base, path);
        let response = match send {
            None => self.prepared(self.agent.get(&url), within).call(),
            Some(body) => self.prepared(self.agent.post(&url), within).send_json(body),
        };
        let mut response = response.map_err(|error| unreached(&self.shown, &error, within))?;
        let status = response.status().as_u16();
        let body = response
            .body_mut()
            .with_config()
            .limit(limit)
            .read_to_vec()
            .map_err(|error| match error {
                ureq::Error::BodyExceedsLimit(_) => anyhow!(
                    "the answer from {} is over {} MiB",
                    self.shown,
                    limit / (1024 * 1024)
                ),
                other => unreached(&self.shown, &other, within),
            })?;
        Ok(Answer { status, body })
    }

    fn prepared<B>(
        &self,
        request: ureq::RequestBuilder<B>,
        within: Duration,
    ) -> ureq::RequestBuilder<B> {
        let mut request = request.header("accept", "application/json");
        if let Some(authorization) = &self.authorization {
            request = request.header("authorization", authorization);
        }
        let mut config = request.config().timeout_global(Some(within));
        if self.loopback {
            config = config.proxy(None);
        }
        config.build()
    }

    /// Why an answer that is not 2xx failed; `missing` says what a 404 means there.
    fn failure(&self, answer: &Answer, missing: impl FnOnce() -> anyhow::Error) -> anyhow::Error {
        if answer.status == 404 {
            return missing();
        }
        refusal(&self.shown, &self.user, answer.status, &answer.body)
    }
}

impl Client for Rabbitmq {
    fn read(&mut self, until: Instant) -> Result<Read> {
        let (topics, topics_cut) = self.queues(until)?;
        let (groups, groups_cut) = groups_of(self.consumers(until)?);
        Ok(Read {
            topics,
            groups,
            cut: topics_cut || groups_cut,
        })
    }

    fn peek(&mut self, peek: &Peek, until: Instant) -> Result<Vec<Message>> {
        let count = peek.count.clamp(1, PEEK_MOST);
        let vhost = [peek.vhost.trim(), self.vhost.as_str()]
            .into_iter()
            .find(|vhost| !vhost.is_empty())
            .unwrap_or("/");
        let path = format!(
            "/api/queues/{}/{}/get",
            segment(vhost),
            segment(&peek.topic)
        );
        let send = json!({
            "count": count,
            "ackmode": "ack_requeue_true",
            "encoding": "auto",
            "truncate": MESSAGE_MOST,
        });
        // Each payload cut to MESSAGE_MOST, base64 or escaped in JSON: twice that is room enough.
        let limit = u64::try_from(count * MESSAGE_MOST * 2).unwrap_or(u64::MAX) + ANSWER_MOST;
        let answer = self.call(&path, Some(&send), limit, until)?;
        if answer.status != 200 {
            return Err(self.failure(&answer, || {
                if reason_of(&answer.body) == "queue_not_found" {
                    anyhow!("no queue \"{}\" in virtual host \"{vhost}\"", peek.topic)
                } else {
                    self.no_vhost(vhost)
                }
            }));
        }
        messages_of(&answer.body).map_err(|error| {
            anyhow!(
                "{} answered messages RabbitMQ does not: {error}",
                self.shown
            )
        })
    }
}

/// The address with a scheme (`https` when TLS is asked for, else `http`) and its path prefix,
/// without a trailing `/` or a `#…` the management page adds.
fn base_of(address: &str, tls: Tls) -> String {
    let address = address.trim();
    let address = address
        .split_once('#')
        .map_or(address, |(before, _)| before);
    let address = address.trim_end_matches('/');
    if address.contains("://") {
        address.to_owned()
    } else if tls == Tls::Off {
        format!("http://{address}")
    } else {
        format!("https://{address}")
    }
}

/// The base without a `user:password@` in it.
fn shown_of(base: &str) -> String {
    let Some((scheme, rest)) = base.split_once("://") else {
        return base.to_owned();
    };
    let (authority, path) = rest.find('/').map_or((rest, ""), |at| rest.split_at(at));
    let host = authority
        .rsplit_once('@')
        .map_or(authority, |(_, host)| host);
    format!("{scheme}://{host}{path}")
}

/// A vhost or queue name as one path segment.
fn segment(name: &str) -> String {
    utf8_percent_encode(name, SEGMENT).to_string()
}

/// Why a request got no answer, in a person's words.
fn unreached(shown: &str, error: &ureq::Error, within: Duration) -> anyhow::Error {
    let seconds = within.as_secs() + u64::from(within.subsec_nanos() > 0);
    let refused = || {
        anyhow!(
            "nothing took the connection at {shown}: is the management plugin on, at this port?"
        )
    };
    match error {
        ureq::Error::Timeout(_) => anyhow!("no answer from {shown} within {seconds} s"),
        ureq::Error::ConnectionFailed => refused(),
        ureq::Error::Io(io) => match io.kind() {
            ErrorKind::TimedOut => anyhow!("no answer from {shown} within {seconds} s"),
            ErrorKind::ConnectionRefused => refused(),
            ErrorKind::HostUnreachable | ErrorKind::NetworkUnreachable => {
                anyhow!("{shown} cannot be reached from here (no route to it)")
            }
            ErrorKind::ConnectionReset
            | ErrorKind::ConnectionAborted
            | ErrorKind::NotConnected
            | ErrorKind::UnexpectedEof => anyhow!(
                "{shown} closed the connection: is it the management plugin's address, with http or https as it wants?"
            ),
            _ => anyhow!("{shown}: {}", one_line(&error.to_string())),
        },
        ureq::Error::HostNotFound => anyhow!("the host of {shown} is not known"),
        ureq::Error::BadUri(_) => anyhow!("{shown} is not an address"),
        ureq::Error::Tls(_) | ureq::Error::Rustls(_) => anyhow!(
            "TLS with {shown} failed ({}); a test server's own certificate needs tls insecure",
            one_line(&error.to_string())
        ),
        other => anyhow!("{shown}: {}", one_line(&other.to_string())),
    }
}

/// A refusal or a server error, from its status and what the server said.
fn refusal(shown: &str, user: &str, status: u16, body: &[u8]) -> anyhow::Error {
    let reason = reason_of(body);
    match (status, reason.as_str()) {
        (401, "Not management user") => {
            anyhow!("the user {user} may not use the management API: give it the monitoring tag")
        }
        (401, "Not administrator user") | (403, _) => {
            anyhow!("the user {user} may not read this: {}", said(body))
        }
        (401, _) => anyhow!("the user or password was not accepted"),
        _ => anyhow!("{shown} answered {status}: {}", said(body)),
    }
}

/// The `error` of a RabbitMQ error answer, or empty.
fn error_of(body: &[u8]) -> String {
    field_of(body, "error")
}

/// The `reason` of a RabbitMQ error answer, or empty.
fn reason_of(body: &[u8]) -> String {
    field_of(body, "reason")
}

fn field_of(body: &[u8], name: &str) -> String {
    serde_json::from_slice::<Value>(body)
        .ok()
        .and_then(|value| value.get(name).and_then(Value::as_str).map(str::to_owned))
        .unwrap_or_default()
}

/// What the server said: its reason, else its text, on one line and cut.
fn said(body: &[u8]) -> String {
    let reason = reason_of(body);
    let text = if reason.is_empty() {
        String::from_utf8_lossy(body).into_owned()
    } else {
        reason
    };
    let text = one_line(&text);
    if text.is_empty() {
        "no reason given".to_owned()
    } else {
        text
    }
}

fn one_line(text: &str) -> String {
    let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    match line.char_indices().nth(SAID_MOST) {
        Some((at, _)) => format!("{}…", &line[..at]),
        None => line,
    }
}

/// A queue as `/api/queues` gives it, the columns asked for.
#[derive(Debug, Deserialize)]
struct QueueJson {
    name: String,
    #[serde(default)]
    vhost: String,
    internal: Option<bool>,
    messages_ready: Option<u64>,
    messages_unacknowledged: Option<u64>,
    consumers: Option<u64>,
    state: Option<String>,
    idle_since: Option<String>,
    durable: Option<bool>,
    auto_delete: Option<bool>,
    exclusive: Option<bool>,
    #[serde(rename = "type")]
    kind: Option<String>,
    /// An object; `[]` from some servers when there are none.
    #[serde(default)]
    arguments: Value,
    policy: Option<String>,
    message_stats: Option<StatsJson>,
}

#[derive(Debug, Deserialize)]
struct StatsJson {
    publish: Option<u64>,
    deliver_get: Option<u64>,
}

/// One page of queues.
struct Listed {
    items: Vec<QueueJson>,
    /// Queues there in all (after the vhost).
    filtered: usize,
    pages: usize,
}

/// A page answer (`{"items": […], "filtered_count": …, "page_count": …}`), or the whole list from
/// a server that does not page.
fn page_of(body: &[u8]) -> serde_json::Result<Listed> {
    #[derive(Deserialize)]
    struct Page {
        items: Vec<QueueJson>,
        #[serde(rename = "filtered_count")]
        filtered: Option<usize>,
        #[serde(rename = "page_count")]
        pages: Option<usize>,
    }
    let value: Value = serde_json::from_slice(body)?;
    if value.is_array() {
        let items: Vec<QueueJson> = serde_json::from_value(value)?;
        return Ok(Listed {
            filtered: items.len(),
            pages: 1,
            items,
        });
    }
    let page: Page = serde_json::from_value(value)?;
    Ok(Listed {
        filtered: page.filtered.unwrap_or(page.items.len()),
        pages: page.pages.unwrap_or(1),
        items: page.items,
    })
}

fn topic_of(queue: QueueJson) -> Topic {
    let backlog = match (queue.messages_ready, queue.messages_unacknowledged) {
        (None, None) => None,
        (ready, unacked) => Some(ready.unwrap_or(0).saturating_add(unacked.unwrap_or(0))),
    };
    // The management page shows a running queue with nothing to do as idle.
    let state = match (queue.state, queue.idle_since) {
        (Some(state), Some(_)) if state == "running" => "idle".to_owned(),
        (state, _) => state.unwrap_or_default(),
    };
    let mut facts = Vec::new();
    for (label, value) in [
        ("durable", queue.durable),
        ("auto-delete", queue.auto_delete),
        ("exclusive", queue.exclusive),
    ] {
        if let Some(value) = value {
            facts.push((
                label.to_owned(),
                if value { "yes" } else { "no" }.to_owned(),
            ));
        }
    }
    if let Some(kind) = queue.kind.filter(|kind| !kind.is_empty()) {
        facts.push(("type".to_owned(), kind));
    }
    facts.extend(
        texts_of(&queue.arguments)
            .into_iter()
            // The type says it already.
            .filter(|(name, _)| name != "x-queue-type"),
    );
    if let Some(policy) = queue.policy.filter(|policy| !policy.is_empty()) {
        facts.push(("policy".to_owned(), policy));
    }
    let counters = queue.message_stats;
    Topic {
        internal: queue.internal == Some(true) || queue.name.starts_with("amq."),
        name: queue.name,
        vhost: queue.vhost,
        partitions: Vec::new(),
        backlog,
        ready: queue.messages_ready,
        unacked: queue.messages_unacknowledged,
        published: counters.as_ref().and_then(|counters| counters.publish),
        delivered: counters.as_ref().and_then(|counters| counters.deliver_get),
        consumers: queue.consumers,
        state,
        facts,
    }
}

/// An object's entries as text, by name: strings as they are, the rest as JSON. Not an object:
/// none.
fn texts_of(value: &Value) -> Vec<(String, String)> {
    let mut texts: Vec<(String, String)> = value
        .as_object()
        .into_iter()
        .flatten()
        .map(|(name, value)| (name.clone(), text_of(value)))
        .collect();
    texts.sort();
    texts
}

fn text_of(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        other => other.to_string(),
    }
}

/// A consumer as `/api/consumers` gives it, the columns asked for.
#[derive(Debug, Deserialize)]
struct ConsumerJson {
    #[serde(default)]
    consumer_tag: String,
    queue: QueueRef,
    /// An object; `[]` when the channel is gone.
    #[serde(default)]
    channel_details: Value,
}

#[derive(Debug, Deserialize)]
struct QueueRef {
    name: String,
    #[serde(default)]
    vhost: String,
}

/// One group per queue with consumers, by vhost and queue, at most [`GROUPS_MOST`]; and whether
/// there were more.
fn groups_of(consumers: Vec<ConsumerJson>) -> (Vec<Group>, bool) {
    let mut by_queue: BTreeMap<(String, String), Vec<Member>> = BTreeMap::new();
    for consumer in consumers {
        let host = consumer
            .channel_details
            .get("peer_host")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned();
        by_queue
            .entry((consumer.queue.vhost, consumer.queue.name))
            .or_default()
            .push(Member {
                client: consumer.consumer_tag,
                host,
            });
    }
    let cut = by_queue.len() > GROUPS_MOST;
    let groups = by_queue
        .into_iter()
        .take(GROUPS_MOST)
        .map(|((vhost, name), mut members)| {
            members.sort_by(|a, b| a.client.cmp(&b.client).then_with(|| a.host.cmp(&b.host)));
            Group {
                topics: vec![name.clone()],
                name,
                vhost,
                state: "Stable".to_owned(),
                members,
                offsets: Vec::new(),
                facts: Vec::new(),
                scope: String::new(),
            }
        })
        .collect();
    (groups, cut)
}

/// A message as `…/get` gives it.
#[derive(Debug, Deserialize)]
struct GotJson {
    payload_bytes: Option<u64>,
    #[serde(default)]
    redelivered: bool,
    #[serde(default)]
    routing_key: String,
    /// An object; `[]` when the message has none.
    #[serde(default)]
    properties: Value,
    #[serde(default)]
    payload: String,
    #[serde(default)]
    payload_encoding: String,
}

fn messages_of(body: &[u8]) -> Result<Vec<Message>> {
    let got: Vec<GotJson> = serde_json::from_slice(body)?;
    got.into_iter()
        .enumerate()
        .map(|(place, got)| message_of(place, got))
        .collect()
}

fn message_of(place: usize, got: GotJson) -> Result<Message> {
    let payload = if got.payload_encoding == "base64" {
        STANDARD
            .decode(got.payload.as_bytes())
            .map_err(|error| anyhow!("message {place}'s payload is not base64: {error}"))?
    } else {
        got.payload.into_bytes()
    };
    let (value, kept) = kept_bytes(&payload);
    let properties = &got.properties;
    let time = properties
        .get("timestamp")
        .and_then(Value::as_i64)
        .and_then(|seconds| seconds.checked_mul(1000));
    let mut headers = texts_of(properties.get("headers").unwrap_or(&Value::Null));
    headers.extend(PROPERTIES.iter().filter_map(|name| {
        properties
            .get(*name)
            .filter(|value| !value.is_null())
            .map(|value| ((*name).to_owned(), text_of(value)))
    }));
    Ok(Message {
        partition: String::new(),
        offset: i64::try_from(place).unwrap_or(i64::MAX),
        time,
        key: kept_bytes(got.routing_key.as_bytes()).0,
        headers,
        value,
        size: got.payload_bytes.unwrap_or(kept),
        redelivered: got.redelivered,
    })
}

#[cfg(test)]
mod tests {
    use std::io::{BufRead, BufReader, Write as _};
    use std::net::TcpListener;
    use std::sync::mpsc;
    use std::thread;

    use super::super::{Engine, Mechanism};
    use super::*;

    /// `/api/queues?page=1&page_size=500&sort=name&columns=…` as RabbitMQ 4.4 answered it (names
    /// made up).
    const QUEUES: &str = r#"{"filtered_count":5,"item_count":5,"items":[{"arguments":{"x-queue-type":"classic"},"auto_delete":false,"consumers":0,"durable":true,"exclusive":false,"idle_since":"2026-12-10T10:16:19.776+00:00","internal":false,"message_stats":{"publish":1},"messages_ready":1,"messages_unacknowledged":0,"name":"audit-log","policy":null,"state":"running","type":"classic","vhost":"/"},{"arguments":{"x-queue-type":"classic"},"auto_delete":false,"consumers":0,"durable":true,"exclusive":false,"idle_since":"2026-12-10T10:16:58.116+00:00","internal":false,"message_stats":{"deliver_get":3,"publish":3},"messages_ready":3,"messages_unacknowledged":0,"name":"orders","policy":null,"state":"running","type":"classic","vhost":"shop"},{"arguments":{"x-queue-type":"classic"},"auto_delete":false,"consumers":1,"durable":true,"exclusive":false,"idle_since":"2026-12-10T10:16:30.458+00:00","internal":false,"messages_ready":0,"messages_unacknowledged":0,"name":"payments","policy":"shop-limits","state":"running","type":"classic","vhost":"shop"},{"arguments":{"x-dead-letter-exchange":"reminders-dlx","x-max-length":1000,"x-message-ttl":600000,"x-queue-type":"classic"},"auto_delete":false,"consumers":0,"durable":true,"exclusive":false,"idle_since":"2026-12-10T10:16:19.676+00:00","internal":false,"messages_ready":0,"messages_unacknowledged":0,"name":"reminders","policy":null,"state":"running","type":"classic","vhost":"shop"},{"arguments":{"x-queue-type":"quorum"},"auto_delete":false,"consumers":0,"durable":true,"exclusive":false,"internal":false,"message_stats":{"publish":1},"messages_ready":1,"messages_unacknowledged":0,"name":"shipments","policy":null,"state":"running","type":"quorum","vhost":"shop"}],"page":1,"page_count":1,"page_size":500,"total_count":5}"#;

    /// `/api/consumers?columns=…` as RabbitMQ 4.4 answered it, a second consumer added.
    const CONSUMERS: &str = r#"[{"channel_details":{"peer_host":"10.0.0.7","peer_port":63112},"consumer_tag":"billing-worker-1","queue":{"name":"payments","vhost":"shop"}},{"channel_details":[],"consumer_tag":"amq.ctag-made-up","queue":{"name":"payments","vhost":"shop"}},{"channel_details":{"peer_host":"10.0.0.9","peer_port":5001},"consumer_tag":"auditor","queue":{"name":"audit-log","vhost":"/"}}]"#;

    /// `POST /api/queues/shop/orders/get` as RabbitMQ 4.4 answered it: a text, JSON with headers
    /// and properties, bytes in base64.
    const GOT: &str = r#"[{"payload_bytes":17,"redelivered":false,"exchange":"","routing_key":"orders","message_count":2,"properties":[],"payload":"order 1001 placed","payload_encoding":"string"},{"payload_bytes":14,"redelivered":false,"exchange":"","routing_key":"orders","message_count":1,"properties":{"app_id":"shop-web","timestamp":1765360000,"message_id":"m-1002","correlation_id":"c-77","headers":{"attempt":2,"tenant":"acme-test"},"content_type":"application/json"},"payload":"{\"order\":1002}","payload_encoding":"string"},{"payload_bytes":4,"redelivered":true,"exchange":"","routing_key":"orders","message_count":0,"properties":[],"payload":"AAEC/w==","payload_encoding":"base64"}]"#;

    fn pairs(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
        pairs
            .iter()
            .map(|(label, value)| ((*label).to_owned(), (*value).to_owned()))
            .collect()
    }

    #[test]
    fn a_page_of_queues_becomes_topics_with_backlog_state_and_facts() {
        let listed = page_of(QUEUES.as_bytes()).expect("valid JSON");
        assert_eq!((listed.filtered, listed.pages), (5, 1));
        let topics: Vec<Topic> = listed.items.into_iter().map(topic_of).collect();
        assert_eq!(topics.len(), 5);
        let orders = &topics[1];
        assert_eq!(
            orders,
            &Topic {
                name: "orders".into(),
                vhost: "shop".into(),
                internal: false,
                partitions: Vec::new(),
                backlog: Some(3),
                ready: Some(3),
                unacked: Some(0),
                published: Some(3),
                delivered: Some(3),
                consumers: Some(0),
                state: "idle".into(),
                facts: pairs(&[
                    ("durable", "yes"),
                    ("auto-delete", "no"),
                    ("exclusive", "no"),
                    ("type", "classic"),
                ]),
            }
        );
        let payments = &topics[2];
        assert_eq!(payments.consumers, Some(1));
        assert_eq!((payments.published, payments.delivered), (None, None));
        assert_eq!(
            payments.facts.last().expect("there"),
            &pairs(&[("policy", "shop-limits")])[0]
        );
        assert_eq!(
            topics[3].facts[4..],
            pairs(&[
                ("x-dead-letter-exchange", "reminders-dlx"),
                ("x-max-length", "1000"),
                ("x-message-ttl", "600000"),
            ])[..]
        );
        let shipments = &topics[4];
        assert_eq!(shipments.state, "running");
        assert!(shipments.facts.contains(&("type".into(), "quorum".into())));
        assert_eq!(topics[0].vhost, "/");
    }

    #[test]
    fn amq_names_and_the_internal_flag_mark_a_queue_internal() {
        let queue = |name: &str, internal: bool| {
            serde_json::from_value::<QueueJson>(json!({"name": name, "internal": internal}))
                .expect("there")
        };
        assert!(topic_of(queue("amq.gen-made-up", false)).internal);
        assert!(topic_of(queue("shovel-made-up", true)).internal);
        assert!(!topic_of(queue("orders", false)).internal);
    }

    #[test]
    fn a_queue_with_no_counts_or_arguments_has_no_backlog_and_no_argument_facts() {
        let queue: QueueJson = serde_json::from_value(
            json!({"name": "fresh", "vhost": "shop", "arguments": [], "state": "running"}),
        )
        .expect("there");
        let topic = topic_of(queue);
        assert_eq!(
            (topic.backlog, topic.ready, topic.unacked),
            (None, None, None)
        );
        assert_eq!(topic.state, "running");
        assert_eq!(topic.facts, Vec::<(String, String)>::new());
        let unacked: QueueJson = serde_json::from_value(
            json!({"name": "busy", "messages_ready": 4, "messages_unacknowledged": 6, "state": "flow"}),
        )
        .expect("there");
        let topic = topic_of(unacked);
        assert_eq!((topic.backlog, topic.state.as_str()), (Some(10), "flow"));
    }

    #[test]
    fn a_server_that_does_not_page_gives_its_whole_list() {
        let listed = page_of(br#"[{"name":"orders","vhost":"shop"}]"#).expect("valid JSON");
        assert_eq!(
            (listed.filtered, listed.pages, listed.items.len()),
            (1, 1, 1)
        );
        assert!(page_of(b"<html>").is_err());
    }

    #[test]
    fn consumers_become_one_stable_group_per_queue() {
        let consumers: Vec<ConsumerJson> = serde_json::from_str(CONSUMERS).expect("valid JSON");
        let (groups, cut) = groups_of(consumers);
        assert!(!cut);
        assert_eq!(
            groups,
            vec![
                Group {
                    name: "audit-log".into(),
                    vhost: "/".into(),
                    state: "Stable".into(),
                    members: vec![Member {
                        client: "auditor".into(),
                        host: "10.0.0.9".into()
                    }],
                    offsets: Vec::new(),
                    topics: vec!["audit-log".into()],
                    facts: Vec::new(),
                    scope: String::new(),
                },
                Group {
                    name: "payments".into(),
                    vhost: "shop".into(),
                    state: "Stable".into(),
                    members: vec![
                        Member {
                            client: "amq.ctag-made-up".into(),
                            host: String::new()
                        },
                        Member {
                            client: "billing-worker-1".into(),
                            host: "10.0.0.7".into()
                        },
                    ],
                    offsets: Vec::new(),
                    topics: vec!["payments".into()],
                    facts: Vec::new(),
                    scope: String::new(),
                },
            ]
        );
    }

    #[test]
    fn groups_past_the_most_are_cut() {
        let consumers = (0..=GROUPS_MOST)
            .map(|at| ConsumerJson {
                consumer_tag: "worker".into(),
                queue: QueueRef {
                    name: format!("q{at:05}"),
                    vhost: "shop".into(),
                },
                channel_details: Value::Null,
            })
            .collect();
        let (groups, cut) = groups_of(consumers);
        assert!(cut);
        assert_eq!(groups.len(), GROUPS_MOST);
    }

    #[test]
    fn a_get_answer_becomes_messages_in_order_with_headers_and_decoded_values() {
        let messages = messages_of(GOT.as_bytes()).expect("valid JSON");
        assert_eq!(messages.len(), 3);
        assert_eq!(
            messages[0],
            Message {
                partition: String::new(),
                offset: 0,
                time: None,
                key: b"orders".to_vec(),
                headers: Vec::new(),
                value: b"order 1001 placed".to_vec(),
                size: 17,
                redelivered: false,
            }
        );
        let second = &messages[1];
        assert_eq!(second.offset, 1);
        assert_eq!(second.time, Some(1_765_360_000_000));
        assert_eq!(second.value, br#"{"order":1002}"#.to_vec());
        assert_eq!(
            second.headers,
            pairs(&[
                ("attempt", "2"),
                ("tenant", "acme-test"),
                ("content_type", "application/json"),
                ("message_id", "m-1002"),
                ("correlation_id", "c-77"),
                ("app_id", "shop-web"),
            ])
        );
        let third = &messages[2];
        assert_eq!(third.value, vec![0, 1, 2, 255]);
        assert_eq!(third.size, 4);
        assert!(third.redelivered);
    }

    #[test]
    fn a_payload_that_is_not_base64_is_said() {
        let error = messages_of(br#"[{"payload":"%%","payload_encoding":"base64"}]"#)
            .expect_err("it fails")
            .to_string();
        assert!(
            error.starts_with("message 0's payload is not base64"),
            "{error}"
        );
    }

    #[test]
    fn addresses_keep_their_prefix_and_get_a_scheme() {
        assert_eq!(
            base_of(" http://mq.test:15672/ ", Tls::Off),
            "http://mq.test:15672"
        );
        assert_eq!(
            base_of("https://mq.test/rabbitmq/", Tls::On),
            "https://mq.test/rabbitmq"
        );
        assert_eq!(
            base_of("http://mq.test:15672/#/queues", Tls::Off),
            "http://mq.test:15672"
        );
        assert_eq!(base_of("mq.test:15672", Tls::Off), "http://mq.test:15672");
        assert_eq!(
            base_of("mq.test:15671", Tls::Insecure),
            "https://mq.test:15671"
        );
        assert_eq!(
            shown_of("http://demo:secret@mq.test:15672/rabbitmq"),
            "http://mq.test:15672/rabbitmq"
        );
    }

    #[test]
    fn vhost_and_queue_names_are_one_encoded_segment() {
        assert_eq!(segment("/"), "%2F");
        assert_eq!(segment("shop/eu"), "shop%2Feu");
        assert_eq!(segment("orders.eu-1_a~b"), "orders.eu-1_a~b");
        assert_eq!(segment("new orders?#"), "new%20orders%3F%23");
        assert_eq!(segment("订单"), "%E8%AE%A2%E5%8D%95");
    }

    #[test]
    fn refusals_are_said_in_one_line_without_the_password() {
        let said = |status: u16, body: &str| {
            refusal("http://mq.test:15672", "demo", status, body.as_bytes()).to_string()
        };
        assert_eq!(
            said(
                401,
                r#"{"error":"not_authorized","reason":"Not_Authorized"}"#
            ),
            "the user or password was not accepted"
        );
        assert_eq!(said(401, ""), "the user or password was not accepted");
        assert_eq!(
            said(
                401,
                r#"{"error":"not_authorised","reason":"Not management user"}"#
            ),
            "the user demo may not use the management API: give it the monitoring tag"
        );
        assert_eq!(
            said(500, "<html>\n<body>broken\n</body></html>"),
            "http://mq.test:15672 answered 500: <html> <body>broken </body></html>"
        );
        assert_eq!(
            said(
                400,
                r#"{"error":"bad_request","reason":"queue is a stream"}"#
            ),
            "http://mq.test:15672 answered 400: queue is a stream"
        );
    }

    #[test]
    fn a_connection_refused_closed_or_unanswered_is_said_as_such() {
        let shown = "http://mq.test:15672";
        let within = Duration::from_secs(10);
        let io = |kind| ureq::Error::Io(std::io::Error::from(kind));
        for error in [
            ureq::Error::ConnectionFailed,
            io(ErrorKind::ConnectionRefused),
        ] {
            assert_eq!(
                unreached(shown, &error, within).to_string(),
                "nothing took the connection at http://mq.test:15672: is the management plugin on, at this port?"
            );
        }
        for error in [
            ureq::Error::Timeout(ureq::Timeout::Global),
            io(ErrorKind::TimedOut),
        ] {
            assert_eq!(
                unreached(shown, &error, within).to_string(),
                "no answer from http://mq.test:15672 within 10 s"
            );
        }
        assert!(
            unreached(shown, &io(ErrorKind::UnexpectedEof), within)
                .to_string()
                .starts_with("http://mq.test:15672 closed the connection")
        );
        assert!(
            unreached(shown, &io(ErrorKind::HostUnreachable), within)
                .to_string()
                .ends_with("cannot be reached from here (no route to it)")
        );
        assert_eq!(
            unreached(
                shown,
                &ureq::Error::HostNotFound,
                Duration::from_millis(2500)
            )
            .to_string(),
            "the host of http://mq.test:15672 is not known"
        );
    }

    fn target(address: &str, vhost: &str) -> Target {
        Target {
            engine: Engine::Rabbitmq,
            address: address.to_owned(),
            user: "demo".to_owned(),
            password: Some("made-up-secret".to_owned()),
            tls: Tls::Off,
            mechanism: Mechanism::None,
            vhost: vhost.to_owned(),
            creds: String::new(),
        }
    }

    fn soon() -> Instant {
        Instant::now() + Duration::from_secs(10)
    }

    /// A fake management API on this machine: each connection gets the next answer (status and
    /// body); each request's first line and authorization header are sent back.
    fn fake(answers: Vec<(u16, &'static str)>) -> (String, mpsc::Receiver<(String, String)>) {
        let listener = TcpListener::bind("127.0.0.1:0").expect("the fake server works");
        let address = format!(
            "http://{}/rabbitmq/",
            listener.local_addr().expect("the fake server works")
        );
        let (tell, heard) = mpsc::channel();
        thread::spawn(move || {
            for (status, body) in answers {
                let (mut stream, _) = listener.accept().expect("the fake server works");
                let mut reader = BufReader::new(stream.try_clone().expect("the fake server works"));
                let mut first = String::new();
                reader.read_line(&mut first).expect("the fake server works");
                let mut authorization = String::new();
                let mut length = 0;
                loop {
                    let mut line = String::new();
                    reader.read_line(&mut line).expect("the fake server works");
                    let line = line.trim_end();
                    if line.is_empty() {
                        break;
                    }
                    let (name, value) = line.split_once(": ").unwrap_or((line, ""));
                    match name.to_lowercase().as_str() {
                        "authorization" => value.clone_into(&mut authorization),
                        "content-length" => length = value.parse().expect("the fake server works"),
                        _ => {}
                    }
                }
                let mut sent = vec![0; length];
                std::io::Read::read_exact(&mut reader, &mut sent).expect("the fake server works");
                tell.send((first.trim_end().to_owned(), authorization))
                    .expect("there");
                write!(
                    stream,
                    "HTTP/1.1 {status} X\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                    body.len()
                )
                .expect("there");
            }
        });
        (address, heard)
    }

    #[test]
    fn a_read_goes_through_the_prefix_with_the_vhost_encoded_and_basic_auth() {
        let (address, heard) = fake(vec![
            (200, r#"{"name":"demo","tags":["monitoring"]}"#),
            (
                200,
                r#"{"filtered_count":1,"items":[],"page":1,"page_count":1}"#,
            ),
            (200, QUEUES),
            (200, CONSUMERS),
        ]);
        let mut client = Rabbitmq::connect(&target(&address, "/"), soon()).expect("it connects");
        let read = client.read(soon()).expect("it reads");
        assert_eq!(
            (read.topics.len(), read.groups.len(), read.cut),
            (5, 2, false)
        );
        let requests: Vec<(String, String)> = heard.try_iter().collect();
        let lines: Vec<&str> = requests.iter().map(|(line, _)| line.as_str()).collect();
        assert_eq!(
            lines,
            vec![
                "GET /rabbitmq/api/whoami HTTP/1.1",
                "GET /rabbitmq/api/queues/%2F?page=1&page_size=1&columns=name HTTP/1.1",
                &format!(
                    "GET /rabbitmq/api/queues/%2F?page=1&page_size=500&sort=name&columns={QUEUE_COLUMNS} HTTP/1.1"
                ),
                &format!("GET /rabbitmq/api/consumers/%2F?columns={CONSUMER_COLUMNS} HTTP/1.1"),
            ]
        );
        let basic = format!("Basic {}", STANDARD.encode("demo:made-up-secret"));
        assert!(
            requests
                .iter()
                .all(|(_, authorization)| *authorization == basic)
        );
    }

    #[test]
    fn a_peek_posts_a_requeueing_get_for_the_queue() {
        let (address, heard) = fake(vec![
            (200, r#"{"name":"demo","tags":["administrator"]}"#),
            (200, GOT),
        ]);
        let mut client = Rabbitmq::connect(&target(&address, ""), soon()).expect("it connects");
        let peek = Peek {
            topic: "new orders".into(),
            vhost: "shop".into(),
            partition: Some("ignored".into()),
            count: 3,
        };
        let messages = client.peek(&peek, soon()).expect("it peeks");
        assert_eq!(messages.len(), 3);
        let lines: Vec<String> = heard.try_iter().map(|(line, _)| line).collect();
        assert_eq!(
            lines[1],
            "POST /rabbitmq/api/queues/shop/new%20orders/get HTTP/1.1"
        );
    }

    #[test]
    fn a_wrong_password_a_missing_api_and_a_missing_vhost_are_said() {
        let said = |answers: Vec<(u16, &'static str)>, vhost: &str| {
            let (address, _heard) = fake(answers);
            let error = Rabbitmq::connect(&target(&address, vhost), soon())
                .err()
                .expect("there")
                .to_string();
            (address.trim_end_matches('/').to_owned(), error)
        };
        let (_, error) = said(
            vec![(
                401,
                r#"{"error":"not_authorized","reason":"Not_Authorized"}"#,
            )],
            "",
        );
        assert_eq!(error, "the user or password was not accepted");
        let (address, error) = said(
            vec![(404, r#"{"error":"not_found","reason":"Not Found"}"#)],
            "",
        );
        assert_eq!(error, format!("no RabbitMQ management API at {address}"));
        let (address, error) = said(vec![(200, "<html>a page</html>")], "");
        assert_eq!(error, format!("no RabbitMQ management API at {address}"));
        let (address, error) = said(
            vec![
                (200, r#"{"name":"demo","tags":["monitoring"]}"#),
                (404, r#"{"error":"not_found","reason":"Not Found"}"#),
            ],
            "nowhere",
        );
        assert_eq!(
            error,
            format!(
                "no virtual host \"nowhere\" at {address}: it does not exist, or the user demo has no permission on it"
            )
        );
        assert!(!error.contains("made-up-secret"));
    }

    #[test]
    fn a_closed_port_says_nothing_took_the_connection() {
        let port = TcpListener::bind("127.0.0.1:0")
            .expect("there")
            .local_addr()
            .expect("there")
            .port();
        let address = format!("http://127.0.0.1:{port}");
        let error = Rabbitmq::connect(&target(&address, ""), soon())
            .err()
            .expect("there")
            .to_string();
        assert!(
            error.starts_with(&format!("nothing took the connection at {address}")),
            "{error}"
        );
    }

    /// Against a real server named by `QUEUES_TEST_RABBITMQ` (and `…_USER`, `…_PASSWORD`), holding
    /// the made-up vhost `shop`: `orders` with 3 messages (a text, JSON with headers, 4 bytes),
    /// `payments` empty with the policy `shop-limits` and one consumer `billing-worker-1`,
    /// `shipments` (quorum) and `reminders` (x-message-ttl 600000).
    #[test]
    #[ignore = "needs a RabbitMQ server: QUEUES_TEST_RABBITMQ"]
    fn a_real_server_gives_its_queues_consumers_and_messages_back() {
        let mut client = Rabbitmq::connect(&real_target(), soon()).expect("it connects");
        let read = client.read(soon()).expect("it reads");
        let topic = |read: &Read, name: &str| {
            read.topics
                .iter()
                .find(|topic| topic.name == name)
                .cloned()
                .expect("there")
        };
        assert!(read.topics.iter().all(|topic| topic.vhost == "shop"));
        assert!(!read.cut);
        let orders = topic(&read, "orders");
        assert_eq!(
            (orders.backlog, orders.ready, orders.unacked),
            (Some(3), Some(3), Some(0))
        );
        assert!(orders.published >= Some(3));
        let payments = topic(&read, "payments");
        assert_eq!((payments.backlog, payments.consumers), (Some(0), Some(1)));
        assert!(
            payments
                .facts
                .contains(&("policy".into(), "shop-limits".into()))
        );
        assert!(
            topic(&read, "shipments")
                .facts
                .contains(&("type".into(), "quorum".into()))
        );
        assert!(
            topic(&read, "reminders")
                .facts
                .contains(&("x-message-ttl".into(), "600000".into()))
        );
        let group = read
            .groups
            .iter()
            .find(|group| group.name == "payments")
            .expect("there");
        assert_eq!(group.members[0].client, "billing-worker-1");
        assert_ne!(group.members[0].host, "");

        let peek = Peek {
            topic: "orders".into(),
            vhost: "shop".into(),
            partition: None,
            count: 10,
        };
        let values = |messages: &[Message]| -> Vec<Vec<u8>> {
            messages
                .iter()
                .map(|message| message.value.clone())
                .collect()
        };
        let first = client.peek(&peek, soon()).expect("it peeks");
        let expected = vec![
            b"order 1001 placed".to_vec(),
            br#"{"order":1002}"#.to_vec(),
            vec![0, 1, 2, 255],
        ];
        assert_eq!(values(&first), expected);
        assert_eq!(first[1].time, Some(1_765_360_000_000));
        assert!(
            first[1]
                .headers
                .contains(&("tenant".into(), "acme-test".into()))
        );
        // The messages went back: the queue holds them, in order, marked redelivered.
        let again = client.peek(&peek, soon()).expect("it peeks");
        assert_eq!(values(&again), expected);
        assert!(again.iter().all(|message| message.redelivered));
        let after = client.read(soon()).expect("it reads");
        assert_eq!(topic(&after, "orders").backlog, Some(3));
    }

    fn real_target() -> Target {
        let address = std::env::var("QUEUES_TEST_RABBITMQ").expect("the variable is set");
        Target {
            user: std::env::var("QUEUES_TEST_RABBITMQ_USER").unwrap_or_default(),
            password: std::env::var("QUEUES_TEST_RABBITMQ_PASSWORD").ok(),
            ..target(&address, "shop")
        }
    }

    /// Against the same server: every vhost, and the refusals in words.
    #[test]
    #[ignore = "needs a RabbitMQ server: QUEUES_TEST_RABBITMQ"]
    fn a_real_server_reads_every_vhost_and_says_why_it_refuses() {
        let target = real_target();
        let refused = |target: &Target| {
            Rabbitmq::connect(target, soon())
                .err()
                .expect("it fails")
                .to_string()
        };
        let wrong = Target {
            password: Some("not-the-password".into()),
            ..target.clone()
        };
        assert_eq!(refused(&wrong), "the user or password was not accepted");
        let every = Target {
            vhost: String::new(),
            ..target.clone()
        };
        let all = Rabbitmq::connect(&every, soon())
            .expect("it connects")
            .read(soon())
            .expect("it reads");
        assert!(all.topics.iter().any(|topic| topic.vhost == "shop"));
        assert!(all.topics.iter().any(|topic| topic.vhost != "shop"));
        let nowhere = Target {
            vhost: "nowhere-made-up".into(),
            ..target.clone()
        };
        assert!(refused(&nowhere).starts_with("no virtual host \"nowhere-made-up\" at "));
        let missing = Peek {
            topic: "no-such-queue".into(),
            vhost: "shop".into(),
            partition: None,
            count: 1,
        };
        let mut client = Rabbitmq::connect(&target, soon()).expect("it connects");
        assert_eq!(
            client
                .peek(&missing, soon())
                .expect_err("it fails")
                .to_string(),
            "no queue \"no-such-queue\" in virtual host \"shop\""
        );
    }
}
