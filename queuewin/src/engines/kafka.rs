//! Kafka through rdkafka (librdkafka): the cluster's metadata, each partition's first and next
//! offset, the groups with their members, each group's committed offsets and each topic's config
//! that differs from the default. Read only: no group is joined, nothing is produced or committed.
//!
//! - Offsets come from ListOffsets for every partition at once (earliest and latest), not one
//!   request a partition.
//! - A group's committed offsets come from OffsetFetch, sent by a consumer that has the group's id
//!   but never subscribes: librdkafka joins a group only on a subscription (`rdkafka_cgrp.c`).
//!   rdkafka 0.38 has no admin call for them.
//! - A peek assigns partitions to a consumer at fixed offsets. librdkafka refuses `assign` without
//!   a `group.id`, so the consumer has one ([`PEEK_GROUP`]); with explicit offsets and nothing
//!   committed it sends no request for that group but FindCoordinator.
//!
//! Design: `docs/design-queues.md` §6.

use std::collections::{BTreeSet, HashMap, VecDeque};
use std::sync::{Arc, Mutex, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Context as _, Result, anyhow};
use rdkafka::admin::{
    AdminClient, AdminOptions, ConfigEntry, ConfigSource, OwnedResourceSpecifier, ResourceSpecifier,
};
use rdkafka::client::ClientContext;
use rdkafka::config::{ClientConfig, RDKafkaLogLevel};
use rdkafka::consumer::{BaseConsumer, Consumer, ConsumerContext};
use rdkafka::error::{KafkaError, RDKafkaErrorCode};
use rdkafka::groups::GroupInfo;
use rdkafka::message::{BorrowedMessage, Headers as _, Message as _};
use rdkafka::metadata::{Metadata, MetadataPartition};
use rdkafka::{Offset, TopicPartitionList};

use super::{
    Client, Committed, GROUPS_MOST, Group, Mechanism, Member, Message, PEEK_MOST, Partition, Peek,
    REQUEST_WITHIN, Read, TOPICS_MOST, Target, Tls, Topic, kept_bytes, left,
};

/// The client id the brokers see.
const CLIENT_ID: &str = "unifyterm-queues";
/// The group id of the consumer a peek assigns partitions to. It never joins and never commits,
/// so the group never shows on the cluster.
const PEEK_GROUP: &str = "unifyterm-queues-peek";
/// Groups whose committed offsets are fetched at once.
const GROUP_WORKERS: usize = 8;
/// How long connect waits for one answer before it looks at what librdkafka reported.
const PROBE_STEP: Duration = Duration::from_millis(500);
/// How long a peek waits for one message before it looks at the clock again.
const POLL_STEP: Duration = Duration::from_millis(200);
/// The words for a user or password the cluster turned down.
const NOT_ACCEPTED: &str = "the user or password was not accepted";

/// How long every broker may stay down, with nothing more telling heard, before connect says no
/// broker answered. A refused password is heard about a second after the first "all brokers are
/// down" (measured against Kafka 3.9).
const DOWN_GRACE: Duration = Duration::from_secs(2);

/// What librdkafka said lately: enough to tell a person why a call failed.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Heard {
    /// The last error it reported other than "all brokers are down".
    error: Option<(RDKafkaErrorCode, String)>,
    /// Its last warning (or worse) log line: some causes (an unknown host, a listener that wants
    /// TLS or SASL) come only as a log line.
    warning: Option<String>,
    /// Since when every broker has been down, by its report.
    down_since: Option<Instant>,
}

impl Heard {
    /// Whether what was heard settles that the cluster cannot be reached as set.
    fn settles(&self, now: Instant) -> bool {
        self.error.as_ref().is_some_and(|(code, _)| decides(*code))
            || self
                .warning
                .as_deref()
                .is_some_and(|line| line.contains(RESOLVE_FAILED) || line.contains(WRONG_PROTOCOL))
            || self
                .down_since
                .is_some_and(|since| now.saturating_duration_since(since) >= DOWN_GRACE)
    }

    /// Whether a reason librdkafka gave (an error's or a log line's) holds the words.
    fn said(&self, words: &str) -> bool {
        self.error
            .as_ref()
            .is_some_and(|(_, reason)| reason.contains(words))
            || self
                .warning
                .as_deref()
                .is_some_and(|line| line.contains(words))
    }
}

/// librdkafka's words for a host name it cannot resolve.
const RESOLVE_FAILED: &str = "Failed to resolve";
/// librdkafka's hint when a listener closes a connection that has the wrong TLS or SASL.
const WRONG_PROTOCOL: &str = "security.protocol";

/// librdkafka's context: it drops librdkafka's log lines (the plugin's stderr stays quiet) and
/// keeps what it said lately ([`Heard`]), to say why a call failed.
#[derive(Default)]
struct Quiet {
    heard: Mutex<Heard>,
}

impl Quiet {
    fn heard(&self) -> Heard {
        self.heard
            .lock()
            .map(|heard| heard.clone())
            .unwrap_or_default()
    }

    /// Forgets what was heard, so that an old error does not explain a new failure.
    fn forget(&self) {
        if let Ok(mut heard) = self.heard.lock() {
            *heard = Heard::default();
        }
    }
}

impl ClientContext for Quiet {
    fn log(&self, level: RDKafkaLogLevel, _facility: &str, line: &str) {
        let serious = matches!(
            level,
            RDKafkaLogLevel::Emerg
                | RDKafkaLogLevel::Alert
                | RDKafkaLogLevel::Critical
                | RDKafkaLogLevel::Error
                | RDKafkaLogLevel::Warning
        );
        if let (true, Ok(mut heard)) = (serious, self.heard.lock()) {
            heard.warning = Some(line.to_owned());
        }
    }

    fn error(&self, error: KafkaError, reason: &str) {
        let (Some(code), Ok(mut heard)) = (error.rdkafka_error_code(), self.heard.lock()) else {
            return;
        };
        if code == RDKafkaErrorCode::AllBrokersDown {
            heard.down_since.get_or_insert_with(Instant::now);
        } else {
            heard.error = Some((code, reason.to_owned()));
        }
    }
}

impl ConsumerContext for Quiet {}

/// Events served at most in one go by [`serve`].
const EVENTS_MOST: usize = 1000;

/// Serves the events librdkafka queued for a consumer with nothing assigned: its errors reach
/// [`Quiet`] only when the consumer is polled, and unserved they pile up.
fn serve(consumer: &BaseConsumer<Quiet>) {
    for _ in 0..EVENTS_MOST {
        if consumer.poll(Duration::ZERO).is_none() {
            break;
        }
    }
}

pub struct Kafka {
    /// The bootstrap servers, for the words of an error.
    address: String,
    /// The settings every client of this cluster starts from.
    settings: ClientConfig,
    /// No group: metadata, offsets, the group list.
    consumer: BaseConsumer<Quiet>,
    /// The topics' config.
    admin: AdminClient<Quiet>,
    /// Runs the admin client's futures.
    runtime: tokio::runtime::Runtime,
}

impl std::fmt::Debug for Kafka {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Kafka")
            .field("address", &self.address)
            .finish_non_exhaustive()
    }
}

impl Kafka {
    pub fn connect(target: &Target, until: Instant) -> Result<Self> {
        let address = target.address.trim().to_owned();
        let settings = config_of(&settings_of(target));
        let consumer: BaseConsumer<Quiet> = consumer_config(&settings)
            .create_with_context(Quiet::default())
            .map_err(|err| anyhow!(setting_error(&err)))?;
        let admin: AdminClient<Quiet> = settings
            .create_with_context(Quiet::default())
            .map_err(|err| anyhow!(setting_error(&err)))?;
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .build()
            .context("cannot start the Kafka client's runtime")?;
        // Asks for the cluster id (a metadata request with no topics) in short steps, so that a
        // refused password or an unknown host is said at once, not after the whole wait.
        let within = left(until);
        let deadline = Instant::now() + within;
        loop {
            let step = PROBE_STEP.min(left(deadline));
            if consumer.client().fetch_cluster_id(step).is_some() {
                break;
            }
            serve(&consumer);
            let heard = consumer.context().heard();
            let now = Instant::now();
            if heard.settles(now) || now >= deadline {
                return Err(anyhow!(explain(None, &heard, &address, within)));
            }
        }
        Ok(Self {
            address,
            settings,
            consumer,
            admin,
            runtime,
        })
    }

    /// One readable line for a failed call.
    fn failed(&self, err: &KafkaError, within: Duration) -> anyhow::Error {
        serve(&self.consumer);
        anyhow!(explain(
            err.rdkafka_error_code(),
            &self.consumer.context().heard(),
            &self.address,
            within
        ))
    }

    fn metadata(&self, topic: Option<&str>, until: Instant) -> Result<Metadata> {
        let within = left(until);
        self.consumer
            .fetch_metadata(topic, within)
            .map_err(|err| self.failed(&err, within))
    }

    /// Each partition's first offset still there and the next to be written.
    fn watermarks(
        &self,
        parts: &[(String, i32)],
        until: Instant,
    ) -> Result<HashMap<(String, i32), (i64, i64)>> {
        if parts.is_empty() {
            return Ok(HashMap::new());
        }
        let within = left(until);
        let all_at_once =
            offsets_at(&self.consumer, parts, Offset::Beginning, until).and_then(|starts| {
                let ends = offsets_at(&self.consumer, parts, Offset::End, until)?;
                Ok(starts
                    .into_iter()
                    .filter_map(|(part, start)| ends.get(&part).map(|end| (part, (start, *end))))
                    .collect::<HashMap<_, _>>())
            });
        match all_at_once {
            Ok(marks) => Ok(marks),
            // One partition the broker would not answer for fails the whole ListOffsets: ask
            // partition by partition and leave out those that do not answer.
            Err(first) => {
                let mut marks = HashMap::new();
                for (topic, partition) in parts {
                    if Instant::now() >= until {
                        break;
                    }
                    if let Ok(mark) = self
                        .consumer
                        .fetch_watermarks(topic, *partition, left(until))
                    {
                        marks.insert((topic.clone(), *partition), mark);
                    }
                }
                if marks.is_empty() {
                    return Err(self.failed(&first, within));
                }
                Ok(marks)
            }
        }
    }

    /// Each topic's config that differs from the default, as its facts. A topic whose config could
    /// not be read says so in one fact.
    fn fill_facts(&self, topics: &mut [Topic], until: Instant) {
        if topics.is_empty() {
            return;
        }
        let names: Vec<String> = topics.iter().map(|topic| topic.name.clone()).collect();
        let specifiers: Vec<ResourceSpecifier<'_>> = names
            .iter()
            .map(|name| ResourceSpecifier::Topic(name))
            .collect();
        let within = left(until);
        let options = AdminOptions::new().request_timeout(Some(within));
        let answer = self.runtime.block_on(async {
            tokio::time::timeout(within, self.admin.describe_configs(&specifiers, &options)).await
        });
        let mut found: HashMap<String, Vec<(String, String)>> = HashMap::new();
        let whole_failure = match answer {
            Ok(Ok(results)) => {
                // No name comes with a topic's error: those topics say so below.
                for resource in results.into_iter().flatten() {
                    if let OwnedResourceSpecifier::Topic(name) = resource.specifier {
                        found.insert(name, facts_of(&resource.entries));
                    }
                }
                None
            }
            Ok(Err(err)) => Some(match err.rdkafka_error_code() {
                Some(code) => explain(Some(code), &Heard::default(), &self.address, within),
                None => err.to_string(),
            }),
            Err(_) => Some(format!(
                "no answer within {} s",
                within.as_millis().div_ceil(1000)
            )),
        };
        for topic in topics {
            topic.facts = match found.remove(&topic.name) {
                Some(facts) => facts,
                None => vec![(
                    "config".to_owned(),
                    format!(
                        "not read: {}",
                        whole_failure.as_deref().unwrap_or("the broker refused")
                    ),
                )],
            };
        }
    }
}

impl Client for Kafka {
    fn read(&mut self, until: Instant) -> Result<Read> {
        serve(&self.consumer);
        self.consumer.context().forget();
        let metadata = self.metadata(None, until)?;
        let mut topics = topics_of(&metadata);
        let mut cut = topics.len() > TOPICS_MOST;
        topics.truncate(TOPICS_MOST);

        let parts: Vec<(String, i32)> = topics
            .iter()
            .flat_map(|topic| {
                topic
                    .partitions
                    .iter()
                    .filter(|partition| partition.leader != NO_LEADER)
                    .filter_map(|partition| {
                        Some((topic.name.clone(), partition.id.parse::<i32>().ok()?))
                    })
            })
            .collect();
        let marks = self.watermarks(&parts, until)?;
        for topic in &mut topics {
            for partition in &mut topic.partitions {
                let id = partition.id.parse::<i32>().unwrap_or(-1);
                if let Some((start, end)) = marks.get(&(topic.name.clone(), id)) {
                    partition.start = *start;
                    partition.end = *end;
                }
            }
        }
        self.fill_facts(&mut topics, until);

        let within = left(until);
        let list = self
            .consumer
            .client()
            .fetch_group_list(None, within)
            .map_err(|err| self.failed(&err, within))?;
        let mut infos: Vec<&GroupInfo> = list.groups().iter().collect();
        infos.sort_by(|a, b| a.name().cmp(b.name()));
        cut |= infos.len() > GROUPS_MOST;
        infos.truncate(GROUPS_MOST);

        // Every partition read, asked of every group: OffsetFetch names the partitions it wants.
        let mut every = TopicPartitionList::with_capacity(parts.len());
        for (topic, partition) in &parts {
            every.add_partition(topic, *partition);
        }
        let asked: Vec<String> = infos
            .iter()
            .filter(|info| info.state() != "Dead")
            .map(|info| info.name().to_owned())
            .collect();
        let mut committed = committed_of(&self.settings, asked, &every, until)?;

        let groups = infos
            .into_iter()
            .map(|info| {
                let holders = holders_of(info);
                let offsets = committed
                    .remove(info.name())
                    .unwrap_or_default()
                    .into_iter()
                    .map(|(topic, partition, offset)| Committed {
                        member: holders
                            .get(&(topic.clone(), partition))
                            .cloned()
                            .unwrap_or_default(),
                        topic,
                        partition: partition.to_string(),
                        offset,
                        end: None,
                    })
                    .collect();
                Group {
                    name: info.name().to_owned(),
                    vhost: String::new(),
                    state: info.state().to_owned(),
                    members: info
                        .members()
                        .iter()
                        .map(|member| Member {
                            client: member.client_id().to_owned(),
                            host: member.client_host().trim_start_matches('/').to_owned(),
                        })
                        .collect(),
                    offsets,
                    topics: Vec::new(),
                    facts: Vec::new(),
                    scope: String::new(),
                }
            })
            .collect();
        Ok(Read {
            topics,
            groups,
            cut,
        })
    }

    fn peek(&mut self, peek: &Peek, until: Instant) -> Result<Vec<Message>> {
        serve(&self.consumer);
        self.consumer.context().forget();
        let count = i64::try_from(peek.count.clamp(1, PEEK_MOST)).unwrap_or(1);
        let metadata = self.metadata(Some(&peek.topic), until)?;
        let topic = metadata
            .topics()
            .iter()
            .find(|topic| topic.name() == peek.topic)
            .filter(|topic| topic.error().is_none() && !topic.partitions().is_empty())
            .with_context(|| format!("there is no topic {} on {}", peek.topic, self.address))?;
        let mut ids: Vec<i32> = topic
            .partitions()
            .iter()
            .map(MetadataPartition::id)
            .collect();
        if let Some(wanted) = &peek.partition {
            let id = wanted
                .trim()
                .parse::<i32>()
                .ok()
                .filter(|id| ids.contains(id))
                .with_context(|| format!("{} has no partition {wanted}", peek.topic))?;
            ids = vec![id];
        }
        let parts: Vec<(String, i32)> = ids.iter().map(|id| (peek.topic.clone(), *id)).collect();
        let marks = self.watermarks(&parts, until)?;

        // Each partition read from its end less `count` (not below its start) up to its end.
        let mut ranges: HashMap<i32, (i64, i64)> = HashMap::new();
        let mut assignment = TopicPartitionList::new();
        for id in ids {
            let Some((start, end)) = marks.get(&(peek.topic.clone(), id)).copied() else {
                continue;
            };
            if end <= start {
                continue;
            }
            let from = (end - count).max(start);
            assignment
                .add_partition_offset(&peek.topic, id, Offset::Offset(from))
                .map_err(|err| anyhow!("cannot read {} at {from}: {err}", peek.topic))?;
            ranges.insert(id, (from, end));
        }
        if ranges.is_empty() {
            return Ok(Vec::new());
        }

        let mut config = consumer_config(&self.settings);
        config
            .set("group.id", PEEK_GROUP)
            .set("enable.partition.eof", "true")
            .set("auto.offset.reset", "earliest");
        let reader: BaseConsumer<Quiet> = config
            .create_with_context(Quiet::default())
            .map_err(|err| anyhow!(setting_error(&err)))?;
        reader
            .assign(&assignment)
            .map_err(|err| anyhow!("cannot read {}: {err}", peek.topic))?;

        let (mut messages, unfinished, trouble) = drain(&reader, &ranges, until);
        if messages.is_empty() && unfinished {
            let within = left(until);
            return Err(match trouble {
                Some(err) => anyhow!(explain(
                    err.rdkafka_error_code(),
                    &reader.context().heard(),
                    &self.address,
                    within
                )),
                None => anyhow!("no message came from {} within the time given", peek.topic),
            });
        }
        keep_newest(&mut messages, PEEK_MOST);
        messages.sort_by_key(|message| {
            (
                message.partition.parse::<i32>().unwrap_or(i32::MAX),
                message.offset,
            )
        });
        Ok(messages)
    }
}

/// What a peek's reader gives by `until`: the messages in each partition's range (from, end),
/// whether a partition did not reach its end, and the last error it polled.
fn drain(
    reader: &BaseConsumer<Quiet>,
    ranges: &HashMap<i32, (i64, i64)>,
    until: Instant,
) -> (Vec<Message>, bool, Option<KafkaError>) {
    let mut open: BTreeSet<i32> = ranges.keys().copied().collect();
    let mut messages: Vec<Message> = Vec::new();
    let mut trouble: Option<KafkaError> = None;
    while !open.is_empty() && Instant::now() < until {
        match reader.poll(POLL_STEP.min(left(until))) {
            None => {}
            Some(Err(KafkaError::PartitionEOF(id))) => {
                open.remove(&id);
            }
            Some(Err(err)) => trouble = Some(err),
            Some(Ok(message)) => {
                let id = message.partition();
                let Some((from, end)) = ranges.get(&id).copied() else {
                    continue;
                };
                let offset = message.offset();
                if offset >= end - 1 {
                    open.remove(&id);
                }
                if (from..end).contains(&offset) {
                    messages.push(message_of(&message));
                    keep_newest(&mut messages, 2 * PEEK_MOST);
                }
            }
        }
    }
    (messages, !open.is_empty(), trouble)
}

/// [`Partition::leader`] of a partition with no leader now.
const NO_LEADER: &str = "none";

/// The settings of a client of the target, as librdkafka names them.
fn settings_of(target: &Target) -> Vec<(&'static str, String)> {
    let within = REQUEST_WITHIN.as_millis().to_string();
    let sasl = target.mechanism != Mechanism::None;
    let tls = target.tls != Tls::Off;
    let protocol = match (tls, sasl) {
        (false, false) => "PLAINTEXT",
        (true, false) => "SSL",
        (false, true) => "SASL_PLAINTEXT",
        (true, true) => "SASL_SSL",
    };
    let mut settings = vec![
        ("bootstrap.servers", target.address.trim().to_owned()),
        ("client.id", CLIENT_ID.to_owned()),
        ("security.protocol", protocol.to_owned()),
        ("socket.timeout.ms", within.clone()),
        ("socket.connection.setup.timeout.ms", within.clone()),
        ("request.timeout.ms", within),
    ];
    if sasl {
        settings.push(("sasl.mechanism", target.mechanism.name().to_owned()));
        settings.push(("sasl.username", target.user.clone()));
        settings.push(("sasl.password", target.password.clone().unwrap_or_default()));
    }
    match target.tls {
        Tls::Off => {}
        // Windows: librdkafka reads the system's root store by itself. Elsewhere the vendored
        // OpenSSL looks in its own build path, so librdkafka probes the usual places.
        Tls::On => {
            if !cfg!(windows) {
                settings.push(("ssl.ca.location", "probe".to_owned()));
            }
        }
        Tls::Insecure => {
            settings.push(("enable.ssl.certificate.verification", "false".to_owned()));
            settings.push(("ssl.endpoint.identification.algorithm", "none".to_owned()));
        }
    }
    settings
}

/// The settings kcat needs to reach the target as the plugin does: the protocol, the mechanism,
/// the user and the TLS checks, as kcat's `-X` arguments. Never the password: kcat cannot ask for
/// one, so it comes from kcat's own config file (`sasl.password` there).
pub fn kcat_arguments(target: &Target) -> Vec<String> {
    const FOR_KCAT: [&str; 5] = [
        "security.protocol",
        "sasl.mechanism",
        "sasl.username",
        "enable.ssl.certificate.verification",
        "ssl.endpoint.identification.algorithm",
    ];
    settings_of(target)
        .into_iter()
        .filter(|(name, _)| FOR_KCAT.contains(name))
        .flat_map(|(name, value)| ["-X".to_owned(), format!("{name}={value}")])
        .collect()
}

fn config_of(settings: &[(&'static str, String)]) -> ClientConfig {
    let mut config = ClientConfig::new();
    for (key, value) in settings {
        config.set(*key, value.as_str());
    }
    config
}

/// A consumer's settings: it commits nothing, stores nothing, creates no topic, and sees every
/// message written (offsets up to the high watermark, as the topic's end is counted).
fn consumer_config(settings: &ClientConfig) -> ClientConfig {
    let mut config = settings.clone();
    config
        .set("enable.auto.commit", "false")
        .set("enable.auto.offset.store", "false")
        .set("allow.auto.create.topics", "false")
        .set("isolation.level", "read_uncommitted")
        // The admin client's setting: a consumer only warns that it ignores it.
        .remove("request.timeout.ms");
    config
}

/// A client librdkafka would not make, said without the setting's value (it may be the password).
fn setting_error(err: &KafkaError) -> String {
    match err {
        KafkaError::ClientConfig(_, _, key, _) => format!("the Kafka setting {key} is not valid"),
        other => format!("cannot make a Kafka client: {other}"),
    }
}

/// An error librdkafka reports that settles that the cluster cannot be reached as set.
fn decides(code: RDKafkaErrorCode) -> bool {
    matches!(
        code,
        RDKafkaErrorCode::Authentication
            | RDKafkaErrorCode::SaslAuthenticationFailed
            | RDKafkaErrorCode::SSL
            | RDKafkaErrorCode::Resolve
    )
}

/// One line for a person: why a call failed, from its own error code and what librdkafka said
/// lately. Never a stack, never the password.
fn explain(
    code: Option<RDKafkaErrorCode>,
    heard: &Heard,
    address: &str,
    within: Duration,
) -> String {
    use RDKafkaErrorCode as Code;
    let seconds = within.as_millis().div_ceil(1000);
    let heard_code = heard.error.as_ref().map(|(code, _)| *code);
    match code {
        Some(Code::Authentication | Code::SaslAuthenticationFailed) => NOT_ACCEPTED.to_owned(),
        Some(Code::TopicAuthorizationFailed) => "the user may not describe that topic".to_owned(),
        Some(Code::GroupAuthorizationFailed) => "the user may not describe that group".to_owned(),
        Some(Code::ClusterAuthorizationFailed) => {
            "the user may not describe the cluster".to_owned()
        }
        Some(Code::UnknownTopicOrPartition | Code::UnknownTopic | Code::UnknownPartition) => {
            format!("{address} has no topic or partition by that name")
        }
        // A SASL handshake the listener does not take is not a wrong password.
        _ if heard.said("handshake failed") && heard.said("SASL") => format!(
            "{address} does not take this SASL mechanism: does the listener use SASL at all?"
        ),
        _ if matches!(
            heard_code,
            Some(Code::Authentication | Code::SaslAuthenticationFailed)
        ) =>
        {
            NOT_ACCEPTED.to_owned()
        }
        _ if heard_code == Some(Code::SSL) => format!("the TLS handshake with {address} failed"),
        _ if heard_code == Some(Code::Resolve) || heard.said(RESOLVE_FAILED) => {
            format!("the host name in {address} is not known")
        }
        _ if heard.said(WRONG_PROTOCOL) => format!(
            "{address} closed the connection: does the server expect the TLS and SASL set here?"
        ),
        None
        | Some(
            Code::OperationTimedOut
            | Code::RequestTimedOut
            | Code::AllBrokersDown
            | Code::BrokerTransportFailure,
        ) => {
            if heard.down_since.is_some() && code.is_none() {
                format!("no broker answered at {address}")
            } else {
                format!("no broker answered at {address} within {seconds} s")
            }
        }
        Some(other) => format!("{address}: {other}"),
    }
}

/// Kafka's own topics: the ones it marks internal (`__consumer_offsets`, `__transaction_state`,
/// `__share_group_state`) all start with two underscores; Confluent's schema registry and its
/// platform keep theirs in `_schemas` and `_confluent-*`.
fn is_internal(name: &str) -> bool {
    name.starts_with("__") || name == "_schemas" || name.starts_with("_confluent")
}

/// "3 replicas, 2 in sync".
fn replicas_text(replicas: usize, in_sync: usize) -> String {
    let word = if replicas == 1 { "replica" } else { "replicas" };
    format!("{replicas} {word}, {in_sync} in sync")
}

/// The topics of the metadata, by name, each with its partitions by id (offsets not yet read).
fn topics_of(metadata: &Metadata) -> Vec<Topic> {
    let mut topics: Vec<Topic> = metadata
        .topics()
        .iter()
        .filter(|topic| topic.error().is_none() || !topic.partitions().is_empty())
        .map(|topic| {
            let mut partitions: Vec<&MetadataPartition> = topic.partitions().iter().collect();
            partitions.sort_by_key(|partition| partition.id());
            Topic {
                name: topic.name().to_owned(),
                internal: is_internal(topic.name()),
                partitions: partitions
                    .into_iter()
                    .map(|partition| Partition {
                        id: partition.id().to_string(),
                        start: 0,
                        end: 0,
                        leader: if partition.leader() < 0 {
                            NO_LEADER.to_owned()
                        } else {
                            partition.leader().to_string()
                        },
                        replicas: replicas_text(partition.replicas().len(), partition.isr().len()),
                    })
                    .collect(),
                ..Topic::default()
            }
        })
        .collect();
    topics.sort_by(|a, b| a.name.cmp(&b.name));
    topics
}

/// The offset of each partition at a point: [`Offset::Beginning`] (the first still there) or
/// [`Offset::End`] (the next to be written), all in one ListOffsets a leader. ListOffsets reads
/// the timestamps -2 and -1 as these points, and librdkafka passes them through.
fn offsets_at(
    consumer: &BaseConsumer<Quiet>,
    parts: &[(String, i32)],
    point: Offset,
    until: Instant,
) -> Result<HashMap<(String, i32), i64>, KafkaError> {
    let mut asked = TopicPartitionList::with_capacity(parts.len());
    for (topic, partition) in parts {
        asked.add_partition_offset(topic, *partition, point)?;
    }
    let answered = consumer.offsets_for_times(asked, left(until))?;
    Ok(answered
        .elements()
        .iter()
        .filter_map(|element| match element.offset() {
            Offset::Offset(offset) => {
                Some(((element.topic().to_owned(), element.partition()), offset))
            }
            _ => None,
        })
        .collect())
}

/// A group's committed offsets: topic, partition, offset.
type Offsets = Vec<(String, i32, i64)>;

/// Each named group's committed offsets on the partitions asked, read by [`GROUP_WORKERS`]
/// threads at once. A group not answered by `until`, or whose fetch failed, has none. The threads
/// are left to end alone: closing a consumer may outlast `until`.
fn committed_of(
    settings: &ClientConfig,
    groups: Vec<String>,
    partitions: &TopicPartitionList,
    until: Instant,
) -> Result<HashMap<String, Offsets>> {
    let mut found = HashMap::new();
    let wanted = groups.len();
    if wanted == 0 || partitions.count() == 0 {
        return Ok(found);
    }
    let queue = Arc::new(Mutex::new(VecDeque::from(groups)));
    let (sender, receiver) = mpsc::channel();
    for _ in 0..GROUP_WORKERS.min(wanted) {
        let queue = Arc::clone(&queue);
        let sender = sender.clone();
        let config = consumer_config(settings);
        let partitions = partitions.clone();
        thread::Builder::new()
            .name("kafka-offsets".to_owned())
            .spawn(move || {
                loop {
                    let next = queue.lock().ok().and_then(|mut queue| queue.pop_front());
                    let Some(group) = next else { break };
                    if Instant::now() >= until {
                        break;
                    }
                    let got = committed(&config, &group, &partitions, until);
                    if sender.send((group, got)).is_err() {
                        break;
                    }
                }
            })
            .context("cannot start a thread to read the groups' offsets")?;
    }
    drop(sender);
    while found.len() < wanted {
        let Ok((group, got)) =
            receiver.recv_timeout(until.saturating_duration_since(Instant::now()))
        else {
            break;
        };
        if let Ok(offsets) = got {
            found.insert(group, offsets);
        }
    }
    Ok(found)
}

/// One group's committed offsets: OffsetFetch from a consumer with the group's id, which never
/// subscribes and so never joins the group, and commits nothing.
fn committed(
    config: &ClientConfig,
    group: &str,
    partitions: &TopicPartitionList,
    until: Instant,
) -> Result<Offsets, KafkaError> {
    let mut config = config.clone();
    config.set("group.id", group);
    let consumer: BaseConsumer<Quiet> = config.create_with_context(Quiet::default())?;
    let answered = consumer.committed_offsets(partitions.clone(), left(until))?;
    let mut offsets: Offsets = answered
        .elements()
        .iter()
        .filter_map(|element| match element.offset() {
            Offset::Offset(offset) => {
                Some((element.topic().to_owned(), element.partition(), offset))
            }
            _ => None,
        })
        .collect();
    offsets.sort();
    Ok(offsets)
}

/// Who holds each partition in a group: the member's client id, from its assignment. Only groups
/// of the consumer protocol carry assignments in that shape.
fn holders_of(info: &GroupInfo) -> HashMap<(String, i32), String> {
    if info.protocol_type() != "consumer" {
        return HashMap::new();
    }
    let mut holders = HashMap::new();
    for member in info.members() {
        let Some(assigned) = member.assignment().and_then(assigned_partitions) else {
            continue;
        };
        for part in assigned {
            holders.insert(part, member.client_id().to_owned());
        }
    }
    holders
}

/// The partitions in a consumer group member's assignment: Kafka's `ConsumerProtocolAssignment`
/// (versions 0 to 3, not flexible): an i16 version, then an i32 count of topics, each an i16-long
/// UTF-8 name and an i32 count of i32 partitions; the user data after it is not read. Big endian.
/// None: not that shape.
fn assigned_partitions(bytes: &[u8]) -> Option<Vec<(String, i32)>> {
    let mut reader = Reader { bytes, at: 0 };
    let version = reader.i16()?;
    if version < 0 {
        return None;
    }
    let mut parts = Vec::new();
    for _ in 0..reader.count()? {
        let length = usize::try_from(reader.i16()?).ok()?;
        let topic = String::from_utf8(reader.take(length)?.to_vec()).ok()?;
        for _ in 0..reader.count()? {
            parts.push((topic.clone(), reader.i32()?));
        }
    }
    Some(parts)
}

/// Reads big-endian numbers off the front of some bytes.
struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    fn take(&mut self, length: usize) -> Option<&'a [u8]> {
        let end = self.at.checked_add(length)?;
        let taken = self.bytes.get(self.at..end)?;
        self.at = end;
        Some(taken)
    }

    fn i16(&mut self) -> Option<i16> {
        Some(i16::from_be_bytes(self.take(2)?.try_into().ok()?))
    }

    fn i32(&mut self) -> Option<i32> {
        Some(i32::from_be_bytes(self.take(4)?.try_into().ok()?))
    }

    /// An array's count: -1 (null) is none; more items than bytes left is not the shape.
    fn count(&mut self) -> Option<usize> {
        let count = self.i32()?;
        if count == -1 {
            return Some(0);
        }
        let count = usize::try_from(count).ok()?;
        (count <= self.bytes.len() - self.at).then_some(count)
    }
}

/// A topic's config that differs from the default, by name: the entries set on the topic itself.
/// Brokers before Kafka 1.1 do not say where an entry comes from; then those not default.
/// A sensitive entry's value is never sent: it shows as hidden.
fn facts_of(entries: &[ConfigEntry]) -> Vec<(String, String)> {
    let mut facts: Vec<(String, String)> = entries
        .iter()
        .filter(|entry| match entry.source {
            ConfigSource::DynamicTopic => true,
            ConfigSource::Unknown => !entry.is_default,
            _ => false,
        })
        .map(|entry| {
            let value = match &entry.value {
                Some(value) => value.clone(),
                None if entry.is_sensitive => "(hidden)".to_owned(),
                None => String::new(),
            };
            (entry.name.clone(), value)
        })
        .collect();
    facts.sort();
    facts
}

fn message_of(message: &BorrowedMessage<'_>) -> Message {
    let (key, _) = kept_bytes(message.key().unwrap_or_default());
    let (value, size) = kept_bytes(message.payload().unwrap_or_default());
    let headers = message
        .headers()
        .map(|headers| {
            headers
                .iter()
                .map(|header| {
                    (
                        header.key.to_owned(),
                        header
                            .value
                            .map(|value| String::from_utf8_lossy(value).into_owned())
                            .unwrap_or_default(),
                    )
                })
                .collect()
        })
        .unwrap_or_default();
    Message {
        partition: message.partition().to_string(),
        offset: message.offset(),
        time: message.timestamp().to_millis(),
        key,
        headers,
        value,
        size,
        redelivered: false,
    }
}

/// Keeps the `most` newest messages (by time, then partition and offset) once there are more.
fn keep_newest(messages: &mut Vec<Message>, most: usize) {
    if messages.len() <= most {
        return;
    }
    messages.sort_by_key(|message| {
        (
            message.time.unwrap_or(i64::MIN),
            message.partition.parse::<i32>().unwrap_or(i32::MAX),
            message.offset,
        )
    });
    let extra = messages.len() - most;
    messages.drain(..extra);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn target(address: &str) -> Target {
        Target {
            engine: super::super::Engine::Kafka,
            address: address.to_owned(),
            user: String::new(),
            password: None,
            tls: Tls::Off,
            mechanism: Mechanism::None,
            vhost: String::new(),
            creds: String::new(),
        }
    }

    fn setting<'a>(settings: &'a [(&'static str, String)], key: &str) -> Option<&'a str> {
        settings
            .iter()
            .find(|(name, _)| *name == key)
            .map(|(_, value)| value.as_str())
    }

    #[test]
    fn the_security_protocol_follows_tls_and_the_mechanism() {
        let cases = [
            (Tls::Off, Mechanism::None, "PLAINTEXT"),
            (Tls::On, Mechanism::None, "SSL"),
            (Tls::Insecure, Mechanism::None, "SSL"),
            (Tls::Off, Mechanism::Plain, "SASL_PLAINTEXT"),
            (Tls::On, Mechanism::ScramSha256, "SASL_SSL"),
            (Tls::Insecure, Mechanism::ScramSha512, "SASL_SSL"),
        ];
        for (tls, mechanism, protocol) in cases {
            let mut target = target("broker-1.example:9092");
            target.tls = tls;
            target.mechanism = mechanism;
            let settings = settings_of(&target);
            assert_eq!(
                setting(&settings, "security.protocol"),
                Some(protocol),
                "{tls:?} {mechanism:?}"
            );
        }
    }

    #[test]
    fn kcat_is_given_the_protocol_mechanism_and_user_but_never_the_password() {
        let mut secured = target("broker-1.example:9093");
        secured.tls = Tls::Insecure;
        secured.mechanism = Mechanism::ScramSha512;
        secured.user = "reader".to_owned();
        secured.password = Some("made-up-secret".to_owned());
        let args = kcat_arguments(&secured);
        assert_eq!(
            args,
            [
                "-X",
                "security.protocol=SASL_SSL",
                "-X",
                "sasl.mechanism=SCRAM-SHA-512",
                "-X",
                "sasl.username=reader",
                "-X",
                "enable.ssl.certificate.verification=false",
                "-X",
                "ssl.endpoint.identification.algorithm=none",
            ]
        );
        assert!(!args.concat().contains("made-up-secret"));
        assert_eq!(
            kcat_arguments(&target("broker-1.example:9092")),
            ["-X", "security.protocol=PLAINTEXT"]
        );
    }

    #[test]
    fn sasl_settings_come_only_with_a_mechanism() {
        let mut plain = target(" broker-1.example:9092,broker-2.example:9092 ");
        plain.user = "reader".to_owned();
        plain.password = Some("made-up-secret".to_owned());
        let settings = settings_of(&plain);
        assert_eq!(setting(&settings, "sasl.mechanism"), None);
        assert_eq!(setting(&settings, "sasl.password"), None);
        assert_eq!(
            setting(&settings, "bootstrap.servers"),
            Some("broker-1.example:9092,broker-2.example:9092")
        );

        plain.mechanism = Mechanism::ScramSha512;
        let settings = settings_of(&plain);
        assert_eq!(setting(&settings, "sasl.mechanism"), Some("SCRAM-SHA-512"));
        assert_eq!(setting(&settings, "sasl.username"), Some("reader"));
        assert_eq!(setting(&settings, "sasl.password"), Some("made-up-secret"));
    }

    #[test]
    fn an_insecure_tls_skips_the_certificate_check_and_timeouts_stay_within_a_request() {
        let mut insecure = target("broker-1.example:9093");
        insecure.tls = Tls::Insecure;
        let settings = settings_of(&insecure);
        assert_eq!(
            setting(&settings, "enable.ssl.certificate.verification"),
            Some("false")
        );
        assert_eq!(setting(&settings, "socket.timeout.ms"), Some("10000"));
        assert_eq!(setting(&settings, "request.timeout.ms"), Some("10000"));
        let checked = settings_of(&Target {
            tls: Tls::On,
            ..insecure
        });
        assert_eq!(
            setting(&checked, "enable.ssl.certificate.verification"),
            None
        );
    }

    #[test]
    fn consumers_never_commit_and_see_every_written_message() {
        let config = consumer_config(&config_of(&settings_of(&target("broker-1.example:9092"))));
        assert_eq!(config.get("enable.auto.commit"), Some("false"));
        assert_eq!(config.get("enable.auto.offset.store"), Some("false"));
        assert_eq!(config.get("allow.auto.create.topics"), Some("false"));
        assert_eq!(config.get("isolation.level"), Some("read_uncommitted"));
        assert_eq!(config.get("group.id"), None);
        assert_eq!(config.get("request.timeout.ms"), None);
        assert_eq!(config.get("socket.timeout.ms"), Some("10000"));
    }

    fn heard_error(code: RDKafkaErrorCode, reason: &str) -> Heard {
        Heard {
            error: Some((code, reason.to_owned())),
            ..Heard::default()
        }
    }

    fn heard_warning(line: &str) -> Heard {
        Heard {
            warning: Some(line.to_owned()),
            ..Heard::default()
        }
    }

    #[test]
    fn errors_read_as_one_line_for_a_person() {
        let address = "broker-1.example:9092";
        let within = Duration::from_millis(9_600);
        let nothing = Heard::default();
        let timed_out = Some(RDKafkaErrorCode::OperationTimedOut);
        assert_eq!(
            explain(timed_out, &nothing, address, within),
            "no broker answered at broker-1.example:9092 within 10 s"
        );
        // Words librdkafka 2.16 gives (seen against Kafka 3.9), each to its line.
        let refused = heard_error(
            RDKafkaErrorCode::Authentication,
            "sasl_plaintext://broker-1.example:9094/bootstrap: SASL authentication error: \
             Authentication failed: Invalid username or password (after 305ms in state AUTH_REQ)",
        );
        assert_eq!(explain(None, &refused, address, within), NOT_ACCEPTED);
        let not_sasl = heard_error(
            RDKafkaErrorCode::Authentication,
            "sasl_plaintext://broker-1.example:9092/bootstrap: SASL PLAIN mechanism handshake \
             failed: Broker: Request not valid in current SASL state: broker's supported \
             mechanisms:  (after 0ms in state AUTH_HANDSHAKE)",
        );
        assert_eq!(
            explain(None, &not_sasl, address, within),
            "broker-1.example:9092 does not take this SASL mechanism: does the listener use SASL \
             at all?"
        );
        let unknown = heard_warning(
            "Failed to resolve 'broker-1.example:9092': No such host is known. (after 2ms in \
             state CONNECT)",
        );
        assert_eq!(
            explain(timed_out, &unknown, address, within),
            "the host name in broker-1.example:9092 is not known"
        );
        let wrong_protocol = heard_warning(
            "Disconnected while requesting ApiVersion: might be caused by incorrect \
             security.protocol configuration (connecting to a SSL listener?)",
        );
        assert!(
            explain(None, &wrong_protocol, address, within).contains("TLS and SASL"),
            "a plain client on a SASL listener is told so"
        );
        let down = Heard {
            down_since: Some(Instant::now()),
            ..Heard::default()
        };
        assert_eq!(
            explain(None, &down, address, within),
            "no broker answered at broker-1.example:9092"
        );
        assert_eq!(
            explain(
                Some(RDKafkaErrorCode::TopicAuthorizationFailed),
                &nothing,
                address,
                within
            ),
            "the user may not describe that topic"
        );
        for line in [
            explain(
                Some(RDKafkaErrorCode::NotCoordinator),
                &nothing,
                address,
                within,
            ),
            explain(None, &nothing, address, within),
        ] {
            assert!(!line.contains('\n'), "{line}");
        }
    }

    #[test]
    fn connect_stops_waiting_once_what_was_heard_settles_it() {
        let now = Instant::now();
        assert!(!Heard::default().settles(now));
        assert!(heard_error(RDKafkaErrorCode::Authentication, "refused").settles(now));
        assert!(heard_warning("Failed to resolve 'x:9092'").settles(now));
        assert!(!heard_warning("request.timeout.ms is a producer property").settles(now));
        assert!(
            !heard_error(RDKafkaErrorCode::BrokerTransportFailure, "Disconnected").settles(now)
        );
        let down = Heard {
            down_since: Some(now),
            ..Heard::default()
        };
        assert!(!down.settles(now), "a moment of all brokers down waits");
        assert!(down.settles(now + DOWN_GRACE));
    }

    #[test]
    fn all_brokers_down_does_not_hide_a_telling_error() {
        let quiet = Quiet::default();
        quiet.error(
            KafkaError::Global(RDKafkaErrorCode::Authentication),
            "Invalid username or password",
        );
        quiet.error(
            KafkaError::Global(RDKafkaErrorCode::AllBrokersDown),
            "1/1 brokers are down",
        );
        let heard = quiet.heard();
        assert_eq!(
            heard.error.map(|(code, _)| code),
            Some(RDKafkaErrorCode::Authentication)
        );
        assert!(heard.down_since.is_some());
        quiet.log(RDKafkaLogLevel::Debug, "BROKER", "chatter");
        assert_eq!(quiet.heard().warning, None);
        quiet.forget();
        assert_eq!(quiet.heard(), Heard::default());
    }

    #[test]
    fn a_bad_setting_is_named_without_its_value() {
        let err = KafkaError::ClientConfig(
            rdkafka::types::RDKafkaConfRes::RD_KAFKA_CONF_INVALID,
            "Invalid value".to_owned(),
            "sasl.password".to_owned(),
            "made-up-secret".to_owned(),
        );
        let line = setting_error(&err);
        assert!(line.contains("sasl.password"), "{line}");
        assert!(!line.contains("made-up-secret"), "{line}");
    }

    #[test]
    fn kafka_s_own_topics_are_internal() {
        for name in [
            "__consumer_offsets",
            "__transaction_state",
            "_schemas",
            "_confluent-metrics",
        ] {
            assert!(is_internal(name), "{name}");
        }
        for name in ["orders", "payments_v2", "_orders"] {
            assert!(!is_internal(name), "{name}");
        }
    }

    #[test]
    fn replicas_are_counted_in_words() {
        assert_eq!(replicas_text(3, 2), "3 replicas, 2 in sync");
        assert_eq!(replicas_text(1, 1), "1 replica, 1 in sync");
    }

    /// A `ConsumerProtocolAssignment` as Kafka's clients write it.
    fn assignment(version: i16, topics: &[(&str, &[i32])], user_data: &[u8]) -> Vec<u8> {
        let mut bytes = version.to_be_bytes().to_vec();
        bytes.extend(i32::try_from(topics.len()).expect("few").to_be_bytes());
        for (topic, partitions) in topics {
            bytes.extend(i16::try_from(topic.len()).expect("short").to_be_bytes());
            bytes.extend(topic.as_bytes());
            bytes.extend(i32::try_from(partitions.len()).expect("few").to_be_bytes());
            for partition in *partitions {
                bytes.extend(partition.to_be_bytes());
            }
        }
        bytes.extend(i32::try_from(user_data.len()).expect("few").to_be_bytes());
        bytes.extend(user_data);
        bytes
    }

    #[test]
    fn a_member_s_assignment_gives_the_partitions_it_holds() {
        let bytes = assignment(3, &[("orders", &[0, 2]), ("payments", &[1])], b"xyz");
        assert_eq!(
            assigned_partitions(&bytes),
            Some(vec![
                ("orders".to_owned(), 0),
                ("orders".to_owned(), 2),
                ("payments".to_owned(), 1),
            ])
        );
        assert_eq!(
            assigned_partitions(&assignment(0, &[], &[])),
            Some(Vec::new())
        );
    }

    #[test]
    fn a_broken_assignment_gives_none() {
        let bytes = assignment(1, &[("orders", &[0, 1, 2])], &[]);
        assert_eq!(assigned_partitions(&bytes[..bytes.len() - 9]), None);
        assert_eq!(assigned_partitions(&[0]), None);
        assert_eq!(assigned_partitions(&[0xff, 0xff, 0, 0, 0, 0]), None);
        // A count far past the bytes there.
        assert_eq!(assigned_partitions(&[0, 0, 0x7f, 0xff, 0xff, 0xff]), None);
    }

    fn entry(name: &str, value: &str, source: ConfigSource, is_default: bool) -> ConfigEntry {
        ConfigEntry {
            name: name.to_owned(),
            value: Some(value.to_owned()),
            source,
            is_read_only: false,
            is_default,
            is_sensitive: false,
        }
    }

    #[test]
    fn only_config_set_on_the_topic_is_a_fact() {
        let mut secret = entry("sasl.secret", "", ConfigSource::DynamicTopic, false);
        secret.value = None;
        secret.is_sensitive = true;
        let entries = [
            entry("retention.ms", "3600000", ConfigSource::DynamicTopic, false),
            entry("cleanup.policy", "delete", ConfigSource::Default, true),
            entry(
                "segment.bytes",
                "1073741824",
                ConfigSource::StaticBroker,
                false,
            ),
            entry(
                "compression.type",
                "zstd",
                ConfigSource::DynamicTopic,
                false,
            ),
            secret,
        ];
        assert_eq!(
            facts_of(&entries),
            vec![
                ("compression.type".to_owned(), "zstd".to_owned()),
                ("retention.ms".to_owned(), "3600000".to_owned()),
                ("sasl.secret".to_owned(), "(hidden)".to_owned()),
            ]
        );
        let old_broker = [
            entry("retention.ms", "60000", ConfigSource::Unknown, false),
            entry("cleanup.policy", "delete", ConfigSource::Unknown, true),
        ];
        assert_eq!(
            facts_of(&old_broker),
            vec![("retention.ms".to_owned(), "60000".to_owned())]
        );
    }

    #[test]
    fn a_peek_keeps_the_newest_messages_when_there_are_too_many() {
        let mut messages: Vec<Message> = (0..5)
            .map(|offset| Message {
                partition: "0".to_owned(),
                offset,
                time: Some(1_000 + offset),
                ..Message::default()
            })
            .collect();
        keep_newest(&mut messages, 10);
        assert_eq!(messages.len(), 5);
        keep_newest(&mut messages, 2);
        let offsets: Vec<i64> = messages.iter().map(|message| message.offset).collect();
        assert_eq!(offsets, vec![3, 4]);
    }

    #[test]
    fn a_port_where_no_broker_listens_is_said_fast_and_plainly() {
        let started = Instant::now();
        let err = Kafka::connect(&target("127.0.0.1:1"), started + Duration::from_secs(8))
            .expect_err("nothing listens on port 1");
        let took = started.elapsed();
        assert!(took < Duration::from_secs(7), "took {took:?}");
        assert_eq!(err.to_string(), "no broker answered at 127.0.0.1:1");
    }

    #[test]
    fn an_unknown_host_name_is_said_without_waiting_for_the_time_out() {
        let started = Instant::now();
        let err = Kafka::connect(
            &target("no-such-broker.invalid:9092"),
            started + Duration::from_secs(10),
        )
        .expect_err("the name does not resolve");
        let took = started.elapsed();
        assert!(took < Duration::from_secs(8), "took {took:?}");
        let line = err.to_string();
        assert!(
            line == "the host name in no-such-broker.invalid:9092 is not known"
                || line == "no broker answered at no-such-broker.invalid:9092",
            "{line}"
        );
    }

    /// Tests against a real cluster, named by `QUEUES_TEST_KAFKA` (`host:9092`). Each makes its
    /// own topics and groups (with a suffix of its own) and deletes them after.
    mod real {
        use std::sync::atomic::{AtomicBool, Ordering};

        use rdkafka::admin::{NewTopic, TopicReplication};
        use rdkafka::consumer::CommitMode;
        use rdkafka::message::{Header, OwnedHeaders};
        use rdkafka::producer::{BaseProducer, BaseRecord, Producer as _};

        use super::*;

        fn server() -> Option<String> {
            std::env::var("QUEUES_TEST_KAFKA")
                .ok()
                .filter(|address| !address.trim().is_empty())
        }

        fn plain(address: &str) -> ClientConfig {
            let mut config = ClientConfig::new();
            config.set("bootstrap.servers", address);
            config
        }

        fn suffix() -> String {
            let nanos = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .expect("after 1970")
                .subsec_nanos();
            format!("{}-{nanos}", std::process::id())
        }

        fn runtime() -> tokio::runtime::Runtime {
            tokio::runtime::Builder::new_current_thread()
                .enable_time()
                .build()
                .expect("a runtime")
        }

        fn produce(producer: &BaseProducer, topic: &str, partition: i32, key: &str, value: &str) {
            let headers = OwnedHeaders::new()
                .insert(Header {
                    key: "source",
                    value: Some("test"),
                })
                .insert(Header {
                    key: "trace",
                    value: Some(&[0xff_u8, b'a'][..]),
                });
            producer
                .send(
                    BaseRecord::to(topic)
                        .partition(partition)
                        .key(key)
                        .payload(value)
                        .headers(headers),
                )
                .map_err(|(err, _)| err)
                .expect("sent");
        }

        fn group_of<'a>(read: &'a Read, name: &str) -> &'a Group {
            read.groups
                .iter()
                .find(|group| group.name == name)
                .unwrap_or_else(|| panic!("group {name} in {:?}", read.groups))
        }

        fn topic_of<'a>(read: &'a Read, name: &str) -> &'a Topic {
            read.topics
                .iter()
                .find(|topic| topic.name == name)
                .unwrap_or_else(|| panic!("topic {name}"))
        }

        fn offsets(group: &Group) -> Vec<(String, String, i64, String)> {
            group
                .offsets
                .iter()
                .map(|c| {
                    (
                        c.topic.clone(),
                        c.partition.clone(),
                        c.offset,
                        c.member.clone(),
                    )
                })
                .collect()
        }

        /// The names one run makes, each with the run's suffix.
        struct Names {
            orders: String,
            payments: String,
            billing: String,
            shipping: String,
            shipper: String,
        }

        /// Made-up data on the cluster: `orders` (2 partitions: 5 and 3 messages), `payments`
        /// (1 partition, 2 messages, retention.ms set); group `billing` committed at orders 3
        /// and 1 and gone (Empty); group `shipping` with one member reading payments, committed
        /// at its end (Stable). Deleted on drop.
        struct Fixture {
            address: String,
            names: Names,
            runtime: tokio::runtime::Runtime,
            admin: AdminClient<rdkafka::client::DefaultClientContext>,
            stop: Arc<AtomicBool>,
            member: Option<thread::JoinHandle<()>>,
        }

        impl Fixture {
            fn make(address: &str) -> Self {
                let sfx = suffix();
                let names = Names {
                    orders: format!("orders-{sfx}"),
                    payments: format!("payments-{sfx}"),
                    billing: format!("billing-{sfx}"),
                    shipping: format!("shipping-{sfx}"),
                    shipper: format!("shipper-{sfx}"),
                };
                let runtime = runtime();
                let admin: AdminClient<_> = plain(address).create().expect("admin");
                let made = runtime
                    .block_on(
                        admin.create_topics(
                            &[
                                NewTopic::new(&names.orders, 2, TopicReplication::Fixed(1)),
                                NewTopic::new(&names.payments, 1, TopicReplication::Fixed(1))
                                    .set("retention.ms", "3600000"),
                            ],
                            &Self::options(),
                        ),
                    )
                    .expect("topics made");
                assert!(made.iter().all(Result::is_ok), "{made:?}");

                let producer: BaseProducer = plain(address).create().expect("producer");
                for n in 0..5 {
                    produce(
                        &producer,
                        &names.orders,
                        0,
                        &format!("k{n}"),
                        &format!("order {n}"),
                    );
                }
                for n in 0..3 {
                    produce(
                        &producer,
                        &names.orders,
                        1,
                        &format!("j{n}"),
                        &format!("late {n}"),
                    );
                }
                for n in 0..2 {
                    produce(
                        &producer,
                        &names.payments,
                        0,
                        &format!("p{n}"),
                        &format!("paid {n}"),
                    );
                }
                producer.flush(Duration::from_secs(10)).expect("flushed");

                let mut config = plain(address);
                config
                    .set("group.id", &names.billing)
                    .set("enable.auto.commit", "false");
                let consumer: BaseConsumer = config.create().expect("consumer");
                let mut tpl = TopicPartitionList::new();
                tpl.add_partition_offset(&names.orders, 0, Offset::Offset(3))
                    .expect("p0");
                tpl.add_partition_offset(&names.orders, 1, Offset::Offset(1))
                    .expect("p1");
                // A new cluster makes its offsets topic on the first commit: until then the
                // coordinator is not there.
                let mut tries = 0;
                while let Err(err) = consumer.commit(&tpl, CommitMode::Sync) {
                    tries += 1;
                    assert!(tries < 40, "not committed: {err}");
                    thread::sleep(Duration::from_millis(500));
                }
                drop(consumer);

                let stop = Arc::new(AtomicBool::new(false));
                let member = Some(Self::member(address, &names, Arc::clone(&stop)));
                Self {
                    address: address.to_owned(),
                    names,
                    runtime,
                    admin,
                    stop,
                    member,
                }
            }

            fn options() -> AdminOptions {
                AdminOptions::new().operation_timeout(Some(Duration::from_secs(10)))
            }

            /// A member of `shipping` that reads payments, commits after both messages and
            /// stays until told to stop.
            fn member(
                address: &str,
                names: &Names,
                stop: Arc<AtomicBool>,
            ) -> thread::JoinHandle<()> {
                let mut config = plain(address);
                config
                    .set("group.id", &names.shipping)
                    .set("client.id", &names.shipper)
                    .set("enable.auto.commit", "false")
                    .set("auto.offset.reset", "earliest");
                let payments = names.payments.clone();
                thread::spawn(move || {
                    let consumer: BaseConsumer = config.create().expect("member");
                    consumer.subscribe(&[&payments]).expect("subscribed");
                    let mut seen = 0;
                    while !stop.load(Ordering::SeqCst) {
                        if let Some(Ok(_)) = consumer.poll(Duration::from_millis(100)) {
                            seen += 1;
                            if seen == 2 {
                                consumer
                                    .commit_consumer_state(CommitMode::Sync)
                                    .expect("committed");
                            }
                        }
                    }
                })
            }
        }

        impl Drop for Fixture {
            fn drop(&mut self) {
                self.stop.store(true, Ordering::SeqCst);
                if let Some(member) = self.member.take() {
                    let _ = member.join();
                }
                let names = &self.names;
                let _ = self.runtime.block_on(
                    self.admin
                        .delete_groups(&[&names.billing, &names.shipping], &Self::options()),
                );
                let _ = self.runtime.block_on(
                    self.admin
                        .delete_topics(&[&names.orders, &names.payments], &Self::options()),
                );
            }
        }

        fn peek_at(topic: &str, partition: Option<&str>, count: usize) -> Peek {
            Peek {
                topic: topic.to_owned(),
                vhost: String::new(),
                partition: partition.map(str::to_owned),
                count,
            }
        }

        fn soon(seconds: u64) -> Instant {
            Instant::now() + Duration::from_secs(seconds)
        }

        /// Reads until the member of `shipping` has settled in and committed.
        fn settled_read(kafka: &mut Kafka, names: &Names) -> Read {
            let started = Instant::now();
            loop {
                let read = kafka.read(soon(30)).expect("read");
                let settled = read.groups.iter().any(|group| {
                    group.name == names.shipping
                        && group.state == "Stable"
                        && !group.offsets.is_empty()
                });
                if settled || started.elapsed() > Duration::from_secs(30) {
                    return read;
                }
                thread::sleep(Duration::from_millis(500));
            }
        }

        fn check_topics(read: &Read, names: &Names) {
            let topic = topic_of(read, &names.orders);
            assert!(!topic.internal);
            let marks: Vec<(String, i64, i64, String, String)> = topic
                .partitions
                .iter()
                .map(|p| {
                    (
                        p.id.clone(),
                        p.start,
                        p.end,
                        p.leader.clone(),
                        p.replicas.clone(),
                    )
                })
                .collect();
            assert_eq!(
                marks,
                vec![
                    ("0".into(), 0, 5, "1".into(), "1 replica, 1 in sync".into()),
                    ("1".into(), 0, 3, "1".into(), "1 replica, 1 in sync".into()),
                ]
            );
            assert_eq!(topic.backlog, None);
            let facts = &topic_of(read, &names.payments).facts;
            assert!(
                facts.contains(&("retention.ms".to_owned(), "3600000".to_owned())),
                "{facts:?}"
            );
            assert!(topic_of(read, "__consumer_offsets").internal);
            assert!(!read.cut);
        }

        fn check_groups(read: &Read, names: &Names) {
            let group = group_of(read, &names.billing);
            assert_eq!(group.state, "Empty");
            assert_eq!(group.members, Vec::<Member>::new());
            assert_eq!(
                offsets(group),
                vec![
                    (names.orders.clone(), "0".into(), 3, String::new()),
                    (names.orders.clone(), "1".into(), 1, String::new()),
                ]
            );

            let group = group_of(read, &names.shipping);
            assert_eq!(group.state, "Stable");
            assert_eq!(group.members.len(), 1);
            assert_eq!(group.members[0].client, names.shipper);
            assert_ne!(group.members[0].host, "");
            assert!(!group.members[0].host.starts_with('/'));
            assert_eq!(
                offsets(group),
                vec![(names.payments.clone(), "0".into(), 2, names.shipper.clone())]
            );
        }

        fn check_peeks(kafka: &mut Kafka, names: &Names) {
            // The last two of each partition, in order, with keys, headers and times.
            let peeked = kafka
                .peek(&peek_at(&names.orders, None, 2), soon(20))
                .expect("peeked");
            let seen: Vec<(String, i64, Vec<u8>, Vec<u8>)> = peeked
                .iter()
                .map(|m| {
                    (
                        m.partition.clone(),
                        m.offset,
                        m.key.clone(),
                        m.value.clone(),
                    )
                })
                .collect();
            assert_eq!(
                seen,
                vec![
                    ("0".into(), 3, b"k3".to_vec(), b"order 3".to_vec()),
                    ("0".into(), 4, b"k4".to_vec(), b"order 4".to_vec()),
                    ("1".into(), 1, b"j1".to_vec(), b"late 1".to_vec()),
                    ("1".into(), 2, b"j2".to_vec(), b"late 2".to_vec()),
                ]
            );
            assert_eq!(
                peeked[0].headers,
                vec![
                    ("source".to_owned(), "test".to_owned()),
                    ("trace".to_owned(), "\u{fffd}a".to_owned()),
                ]
            );
            assert_eq!(peeked[0].size, 7);
            assert!(peeked.iter().all(|m| m.time.is_some_and(|t| t > 0)));

            // One partition, more than it holds: all of it.
            let one = kafka
                .peek(&peek_at(&names.orders, Some("1"), 10), soon(20))
                .expect("peeked one partition");
            let offsets_seen: Vec<i64> = one.iter().map(|m| m.offset).collect();
            assert_eq!(offsets_seen, vec![0, 1, 2]);
            assert!(one.iter().all(|m| m.partition == "1"));

            let missing = kafka
                .peek(
                    &peek_at(&format!("{}-missing", names.orders), None, 5),
                    soon(10),
                )
                .expect_err("no such topic");
            assert!(missing.to_string().contains("no topic"), "{missing}");
            let no_partition = kafka
                .peek(&peek_at(&names.orders, Some("7"), 5), soon(10))
                .expect_err("no such partition");
            assert!(
                no_partition.to_string().contains("no partition 7"),
                "{no_partition}"
            );
        }

        #[test]
        #[ignore = "needs a Kafka named by QUEUES_TEST_KAFKA"]
        fn a_real_cluster_s_topics_groups_and_last_messages_are_read_without_joining_or_committing()
        {
            let Some(address) = server() else {
                eprintln!("QUEUES_TEST_KAFKA is not set");
                return;
            };
            let fixture = Fixture::make(&address);
            let names = &fixture.names;
            let mut kafka = Kafka::connect(&target(&fixture.address), soon(10)).expect("connects");
            let read = settled_read(&mut kafka, names);
            check_topics(&read, names);
            check_groups(&read, names);

            // Reading again joined nothing and moved nothing.
            let again = kafka.read(soon(30)).expect("read again");
            check_groups(&again, names);

            check_peeks(&mut kafka, names);
            // Peeking committed nothing, and no group of the plugin's shows.
            let after = kafka.read(soon(30)).expect("read after the peeks");
            check_groups(&after, names);
            assert!(!after.groups.iter().any(|group| group.name == PEEK_GROUP));
        }

        #[test]
        #[ignore = "needs a Kafka named by QUEUES_TEST_KAFKA"]
        fn a_group_s_committed_offsets_are_read_without_joining_it() {
            let Some(address) = server() else {
                eprintln!("QUEUES_TEST_KAFKA is not set");
                return;
            };
            let fixture = Fixture::make(&address);
            let names = &fixture.names;
            let mut kafka = Kafka::connect(&target(&address), soon(10)).expect("connects");
            for _ in 0..3 {
                let read = kafka.read(soon(30)).expect("read");
                let group = group_of(&read, &names.billing);
                assert_eq!(group.state, "Empty");
                assert_eq!(group.members, Vec::<Member>::new());
                assert_eq!(group.offsets.len(), 2);
            }
        }

        #[test]
        #[ignore = "needs a SASL/PLAIN listener named by QUEUES_TEST_KAFKA_SASL"]
        fn a_sasl_listener_takes_the_right_password_and_turns_down_a_wrong_one() {
            let Ok(address) = std::env::var("QUEUES_TEST_KAFKA_SASL") else {
                eprintln!("QUEUES_TEST_KAFKA_SASL is not set");
                return;
            };
            let user = std::env::var("QUEUES_TEST_KAFKA_USER").expect("QUEUES_TEST_KAFKA_USER");
            let password =
                std::env::var("QUEUES_TEST_KAFKA_PASSWORD").expect("QUEUES_TEST_KAFKA_PASSWORD");
            let mut target = target(&address);
            target.mechanism = Mechanism::Plain;
            target.user = user;
            target.password = Some(password.clone());
            let mut kafka = Kafka::connect(&target, soon(10)).expect("the right password connects");
            let read = kafka.read(soon(30)).expect("read over SASL");
            assert!(
                read.topics
                    .iter()
                    .any(|topic| topic.name == "__consumer_offsets")
            );
            assert!(
                read.topics
                    .iter()
                    .all(|topic| topic.partitions.iter().all(|p| p.end >= p.start))
            );

            target.password = Some(format!("{password}-wrong"));
            let started = Instant::now();
            let err =
                Kafka::connect(&target, soon(10)).expect_err("a wrong password is turned down");
            assert_eq!(err.to_string(), NOT_ACCEPTED);
            assert!(
                started.elapsed() < Duration::from_secs(8),
                "took {:?}",
                started.elapsed()
            );
            assert!(!err.to_string().contains(&password));

            if let Some(plain_address) = server() {
                let mut on_plain = target.clone();
                on_plain.address = plain_address;
                let err = Kafka::connect(&on_plain, soon(10))
                    .expect_err("SASL on a plain listener fails");
                assert!(
                    err.to_string()
                        .contains("does not take this SASL mechanism"),
                    "{err}"
                );
            }

            target.mechanism = Mechanism::None;
            let err =
                Kafka::connect(&target, soon(5)).expect_err("no SASL on a SASL listener fails");
            assert!(!err.to_string().contains('\n'), "{err}");
        }
    }
}
