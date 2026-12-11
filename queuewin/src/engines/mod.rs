//! The engines: Kafka (rdkafka), RabbitMQ (its management HTTP API, through ureq), RocketMQ
//! (rocketmq-rust's admin client) and NATS JetStream (async-nats), each behind [`Client`] and a
//! feature of its name. An engine reads what is there and what
//! it holds; the plugin computes backlog, lag and rates from it (`crate::model`). Every call is
//! read only: nothing is produced, committed, acknowledged for good or moved.
//!
//! Design: `docs/design-queues.md`.

#[cfg(feature = "kafka")]
pub mod kafka;
#[cfg(feature = "nats")]
pub mod nats;
#[cfg(feature = "rabbitmq")]
pub mod rabbitmq;
#[cfg(feature = "rocketmq")]
pub mod rocketmq;

use std::time::{Duration, Instant};

use anyhow::Result;
use serde::{Deserialize, Serialize};

/// One request to a server may take this long.
pub const REQUEST_WITHIN: Duration = Duration::from_secs(10);
/// So many topics (or queues) and groups a connection, at most; past it the read is cut and says so.
pub const TOPICS_MOST: usize = 2000;
pub const GROUPS_MOST: usize = 2000;
/// A message's value (and key) is kept up to this many bytes: what the details show, no more
/// (a peek of 500 then holds at most 32 MiB; Kafka's, gathering 1,000 before it keeps the newest,
/// 64 MiB).
pub const MESSAGE_MOST: usize = 64 * 1024;
/// A peek gives at most this many messages.
pub const PEEK_MOST: usize = 500;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Engine {
    Kafka,
    Rabbitmq,
    Rocketmq,
    Nats,
}

impl Engine {
    pub const ALL: [Self; 4] = [Self::Kafka, Self::Rabbitmq, Self::Rocketmq, Self::Nats];

    pub fn name(self) -> &'static str {
        match self {
            Self::Kafka => "kafka",
            Self::Rabbitmq => "rabbitmq",
            Self::Rocketmq => "rocketmq",
            Self::Nats => "nats",
        }
    }

    /// Its name as its makers write it.
    pub fn title(self) -> &'static str {
        match self {
            Self::Kafka => "Kafka",
            Self::Rabbitmq => "RabbitMQ",
            Self::Rocketmq => "RocketMQ",
            Self::Nats => "NATS",
        }
    }

    pub fn of_name(name: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|engine| engine.name() == name.trim().to_lowercase())
    }

    /// Peeking changes nothing there: Kafka and RocketMQ read by offset with no group, NATS by
    /// sequence with no consumer. A RabbitMQ `GET` takes the messages and puts them back, marked
    /// redelivered.
    pub fn peek_is_harmless(self) -> bool {
        !matches!(self, Self::Rabbitmq)
    }
}

/// TLS to the server. RabbitMQ: the address's scheme decides (`https://`); `insecure` there skips
/// the certificate check.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Tls {
    #[default]
    Off,
    /// TLS, the server's certificate checked against the system's roots.
    On,
    /// TLS, any certificate taken (a test server's own).
    Insecure,
}

impl Tls {
    pub fn of_name(name: &str) -> Option<Self> {
        match name.trim().to_lowercase().as_str() {
            "" | "off" => Some(Self::Off),
            "on" => Some(Self::On),
            "insecure" => Some(Self::Insecure),
            _ => None,
        }
    }
}

/// Kafka's SASL mechanism.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Mechanism {
    #[default]
    #[serde(rename = "none")]
    None,
    #[serde(rename = "PLAIN")]
    Plain,
    #[serde(rename = "SCRAM-SHA-256")]
    ScramSha256,
    #[serde(rename = "SCRAM-SHA-512")]
    ScramSha512,
}

impl Mechanism {
    pub fn of_name(name: &str) -> Option<Self> {
        match name.trim().to_uppercase().as_str() {
            "" | "NONE" => Some(Self::None),
            "PLAIN" => Some(Self::Plain),
            "SCRAM-SHA-256" => Some(Self::ScramSha256),
            "SCRAM-SHA-512" => Some(Self::ScramSha512),
            _ => None,
        }
    }

    /// librdkafka's name for it.
    pub fn name(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Plain => "PLAIN",
            Self::ScramSha256 => "SCRAM-SHA-256",
            Self::ScramSha512 => "SCRAM-SHA-512",
        }
    }
}

/// Where and how to reach one cluster.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Target {
    pub engine: Engine,
    /// Kafka: `host:9092,host:9092`; RabbitMQ: `http(s)://host:15672`; RocketMQ: the name
    /// server(s), `host:9876;host:9876`.
    pub address: String,
    /// Kafka's SASL user; RabbitMQ's user; RocketMQ's ACL access key. Empty: none.
    pub user: String,
    /// Its password (RocketMQ: the secret key).
    pub password: Option<String>,
    pub tls: Tls,
    pub mechanism: Mechanism,
    /// RabbitMQ: only this virtual host; empty: every one the user sees.
    pub vhost: String,
    /// NATS: the path of a `.creds` file (the file holds the secret); empty: none.
    pub creds: String,
}

/// What one read found.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Read {
    pub topics: Vec<Topic>,
    pub groups: Vec<Group>,
    /// More topics or groups than [`TOPICS_MOST`] / [`GROUPS_MOST`]: the rest were left out.
    pub cut: bool,
}

/// A Kafka or RocketMQ topic, or a RabbitMQ queue.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Topic {
    pub name: String,
    /// RabbitMQ's virtual host; empty for the others.
    pub vhost: String,
    /// The engine's own: `__consumer_offsets`, `_schemas`-like ones Kafka marks internal, `amq.*`,
    /// RocketMQ's system topics (`RMQ_SYS_*`, `%RETRY%*`, `%DLQ%*`, `SCHEDULE_TOPIC_*`, the
    /// broker and cluster names, `TBW102`, `OFFSET_MOVED_EVENT`, `SELF_TEST_TOPIC`, …).
    pub internal: bool,
    /// Kafka's partitions; RocketMQ's message queues. Empty for RabbitMQ.
    pub partitions: Vec<Partition>,
    /// RabbitMQ: ready plus unacked. Kafka and RocketMQ: none (the plugin computes it).
    pub backlog: Option<u64>,
    /// RabbitMQ: the messages ready (not delivered).
    pub ready: Option<u64>,
    /// RabbitMQ: delivered, not yet acknowledged.
    pub unacked: Option<u64>,
    /// RabbitMQ: messages published into it in all, delivered from it in all (counters since the
    /// queue began, for in/s and out/s); none when the server does not say.
    pub published: Option<u64>,
    pub delivered: Option<u64>,
    /// RabbitMQ: its consumers now.
    pub consumers: Option<u64>,
    /// RabbitMQ: running, idle, flow, …; empty for the others.
    pub state: String,
    /// What the details show of it, as label and value: Kafka's config that differs from the
    /// default; RabbitMQ's durable, arguments (TTL, DLX, max length), policy; RocketMQ's
    /// permission and queue counts.
    pub facts: Vec<(String, String)>,
}

/// A Kafka partition or a RocketMQ message queue.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Partition {
    /// Kafka: `"3"`; RocketMQ: `"broker-a:3"` (broker name and queue id).
    pub id: String,
    /// The first offset still there, and the next to be written.
    pub start: i64,
    pub end: i64,
    /// Kafka: the leader broker's id; RocketMQ: the broker's address.
    pub leader: String,
    /// Kafka: `"3 replicas, 3 in sync"`; empty for RocketMQ.
    pub replicas: String,
}

/// A Kafka or RocketMQ consumer group; for RabbitMQ the consumers of one queue.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Group {
    pub name: String,
    pub vhost: String,
    /// Kafka: Stable, Empty, PreparingRebalance, CompletingRebalance, Dead; RocketMQ: its
    /// consume type and model (`push, clustering`), or Empty with no client online; RabbitMQ:
    /// Stable (consumers on it).
    pub state: String,
    pub members: Vec<Member>,
    /// Where the group is, partition by partition (Kafka, RocketMQ). Empty for RabbitMQ.
    pub offsets: Vec<Committed>,
    /// RabbitMQ: the topics (the one queue) it reads; the others: none (taken from `offsets`).
    pub topics: Vec<String>,
    /// What the details show of it, as label and value: NATS's ack pending, redelivered and
    /// config; empty for the others.
    pub facts: Vec<(String, String)>,
    /// Where its name is unique, past the connection and the virtual host: NATS's stream (two
    /// streams may each have a consumer `worker`); empty for the others.
    pub scope: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Member {
    /// Kafka's client id; RocketMQ's client id; RabbitMQ's consumer tag.
    pub client: String,
    /// Where it runs: its host or address.
    pub host: String,
}

/// A group's offset on one partition.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Committed {
    pub topic: String,
    /// As [`Partition::id`].
    pub partition: String,
    pub offset: i64,
    /// RocketMQ says the end with the offset (its broker offset); Kafka: none (the topic's end).
    pub end: Option<i64>,
    /// The member reading it now: its client id, or empty.
    pub member: String,
}

/// A message peeked at.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Message {
    /// As [`Partition::id`]; RabbitMQ: empty.
    pub partition: String,
    /// Kafka and RocketMQ: its offset; RabbitMQ: its place in what `GET` gave (0, 1, …).
    pub offset: i64,
    /// When it was written, in milliseconds since 1970, when known.
    pub time: Option<i64>,
    /// Kafka's key; RocketMQ's keys; RabbitMQ's routing key. Cut at [`MESSAGE_MOST`].
    pub key: Vec<u8>,
    /// Kafka's headers; RocketMQ's user properties and tags; RabbitMQ's headers and properties.
    pub headers: Vec<(String, String)>,
    /// Cut at [`MESSAGE_MOST`].
    pub value: Vec<u8>,
    /// Its whole size, before any cut.
    pub size: u64,
    /// RabbitMQ: it had been delivered before.
    pub redelivered: bool,
}

/// What to peek at.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Peek {
    pub topic: String,
    pub vhost: String,
    /// One partition (as [`Partition::id`]); none: every partition.
    pub partition: Option<String>,
    /// The last so many of each partition (RabbitMQ: of the queue), 1 to [`PEEK_MOST`].
    pub count: usize,
}

/// A connection to one cluster, made once and kept while it answers.
pub trait Client: Send {
    /// Reads the topics (or queues), their partitions' offsets, the groups and where they are.
    fn read(&mut self, until: Instant) -> Result<Read>;
    /// The last messages of a topic, read without a group and without committing (RabbitMQ:
    /// taken and put back). Oldest first: partition by partition, each by offset (RabbitMQ: the
    /// next to be delivered first; NATS: by sequence).
    fn peek(&mut self, peek: &Peek, until: Instant) -> Result<Vec<Message>>;
}

/// Connects to the target's engine. Says why it cannot in words a person reads (no stack, no
/// password).
pub fn connect(target: &Target, until: Instant) -> Result<Box<dyn Client>> {
    match target.engine {
        #[cfg(feature = "kafka")]
        Engine::Kafka => Ok(Box::new(kafka::Kafka::connect(target, until)?)),
        #[cfg(feature = "rabbitmq")]
        Engine::Rabbitmq => Ok(Box::new(rabbitmq::Rabbitmq::connect(target, until)?)),
        #[cfg(feature = "rocketmq")]
        Engine::Rocketmq => Ok(Box::new(rocketmq::Rocketmq::connect(target, until)?)),
        #[cfg(feature = "nats")]
        Engine::Nats => Ok(Box::new(nats::Nats::connect(target, until)?)),
        #[cfg(not(all(
            feature = "kafka",
            feature = "rabbitmq",
            feature = "rocketmq",
            feature = "nats"
        )))]
        other => anyhow::bail!("{}", not_built(other)),
    }
}

/// Why `engine` cannot be reached: this plugin was built without it. A plugin names only the
/// engines it is built with, so this is a plugin's fault, not the person's.
#[cfg(not(all(
    feature = "kafka",
    feature = "rabbitmq",
    feature = "rocketmq",
    feature = "nats"
)))]
pub fn not_built(engine: Engine) -> String {
    format!("this plugin was built without {}", engine.name())
}

/// How long a word from the server that names nothing (a state, a client id, a header) may be.
const WORD_MOST: usize = 512;

/// A name from the server as the plugin keeps it: one line, without control or direction
/// characters (they could move the terminal's cursor; `\u{1f}` would split a row's id). Nothing
/// else changes: spaces and length stay, as the name also addresses the server (a peek, a page).
/// A name that held such characters no longer matches the server's: reads go on, a peek of it
/// fails with the server's "not found".
fn plain(text: &mut String) {
    let cleaned = ut_plugin_kit::text::one_line(text);
    if cleaned != *text {
        *text = cleaned;
    }
}

/// A word from the server that addresses nothing: plain (see [`plain`]), trimmed and cut.
fn plain_word(text: &mut String) {
    let cleaned = ut_plugin_kit::text::shortened(&ut_plugin_kit::text::one_line(text), WORD_MOST);
    if cleaned != *text {
        *text = cleaned;
    }
}

/// A read as the plugin keeps it: every name and word from the server plain (see [`plain`]).
/// Whoever names a topic, a queue, a group or a client is not trusted with the terminal.
pub fn plain_read(mut read: Read) -> Read {
    for topic in &mut read.topics {
        plain(&mut topic.name);
        plain(&mut topic.vhost);
        plain_word(&mut topic.state);
        for part in &mut topic.partitions {
            plain(&mut part.id);
            plain_word(&mut part.leader);
            plain_word(&mut part.replicas);
        }
        for (name, value) in &mut topic.facts {
            plain_word(name);
            plain_word(value);
        }
    }
    for group in &mut read.groups {
        plain(&mut group.name);
        plain(&mut group.vhost);
        plain_word(&mut group.state);
        group.topics.iter_mut().for_each(plain);
        plain(&mut group.scope);
        for (name, value) in &mut group.facts {
            plain_word(name);
            plain_word(value);
        }
        for member in &mut group.members {
            plain_word(&mut member.client);
            plain_word(&mut member.host);
        }
        for committed in &mut group.offsets {
            plain(&mut committed.topic);
            plain(&mut committed.partition);
            plain_word(&mut committed.member);
        }
    }
    read
}

/// Peeked messages with their partitions and headers plain (their keys and values are bytes,
/// shown as text on one line, laid out, or as hex).
pub fn plain_messages(mut messages: Vec<Message>) -> Vec<Message> {
    for message in &mut messages {
        plain(&mut message.partition);
        for (name, value) in &mut message.headers {
            plain_word(name);
            plain_word(value);
        }
    }
    messages
}

/// Bytes cut to [`MESSAGE_MOST`], with their whole length.
pub fn kept_bytes(bytes: &[u8]) -> (Vec<u8>, u64) {
    let whole = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
    (bytes[..bytes.len().min(MESSAGE_MOST)].to_vec(), whole)
}

/// The time left until `until`, at least a millisecond and at most [`REQUEST_WITHIN`].
#[cfg(any(feature = "kafka", feature = "rabbitmq", feature = "rocketmq"))]
pub fn left(until: Instant) -> Duration {
    until
        .saturating_duration_since(Instant::now())
        .clamp(Duration::from_millis(1), REQUEST_WITHIN)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Names from a server that means harm: the escapes and the id separator go, spaces and
    /// length stay (they address the server); words that address nothing are cut too.
    #[test]
    fn names_from_the_server_are_kept_plain_and_whole() {
        let long = "x".repeat(WORD_MOST + 100);
        let read = plain_read(Read {
            topics: vec![Topic {
                name: "orders\u{1b}[2J\u{1f}t\nx".into(),
                vhost: " eu west ".into(),
                state: long.clone(),
                partitions: vec![Partition {
                    id: "0".into(),
                    leader: "broker\u{202e}1".into(),
                    ..Partition::default()
                }],
                facts: vec![("retention.ms".into(), "1\r\n2".into())],
                ..Topic::default()
            }],
            groups: vec![Group {
                name: "g".repeat(300),
                members: vec![Member {
                    client: "c\u{7}".into(),
                    host: "h".into(),
                }],
                ..Group::default()
            }],
            cut: false,
        });
        let topic = &read.topics[0];
        assert_eq!(topic.name, "orders\u{fffd}[2J\u{fffd}t x");
        assert!(!topic.name.contains('\u{1f}'), "the row id's separator");
        assert_eq!(
            topic.vhost, " eu west ",
            "spaces stay: the vhost addresses the server"
        );
        assert_eq!(topic.state.chars().count(), WORD_MOST + 1, "cut, with …");
        assert_eq!(topic.partitions[0].leader, "broker\u{fffd}1");
        assert_eq!(topic.facts[0].1, "1  2");
        assert_eq!(read.groups[0].name.len(), 300, "a name is not cut");
        assert_eq!(read.groups[0].members[0].client, "c\u{fffd}");
        let messages = plain_messages(vec![Message {
            partition: "0".into(),
            headers: vec![("trace\u{1b}".into(), "v\n".into())],
            ..Message::default()
        }]);
        assert_eq!(messages[0].headers[0], ("trace\u{fffd}".into(), "v".into()));
    }
}
