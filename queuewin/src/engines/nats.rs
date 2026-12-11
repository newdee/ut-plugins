//! NATS JetStream through async-nats, NATS's own client: the account's streams and each stream's
//! consumers, read through the JetStream API. Peeking gets messages by sequence (`MSG.GET`): no
//! consumer is made, nothing is acknowledged.
//!
//! A stream is a topic with no partitions: its backlog is the largest pending of its consumers
//! (with none, its messages). A consumer is a group with one offset on its stream: where it is
//! (its delivered stream sequence) and, as the end, that plus its pending, so its lag is its
//! pending (filtered subjects and deleted messages counted as NATS counts them).
//!
//! Design: `docs/design-nats.md`.

use std::future::Future;
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{Context as _, Result, anyhow, bail};
use async_nats::jetstream::consumer::{self, AckPolicy, DeliverPolicy};
use async_nats::jetstream::stream::{self, DiscardPolicy, RetentionPolicy, StorageType};
use async_nats::jetstream::{self, Context};
use async_nats::rustls;
use async_nats::{ConnectErrorKind, ConnectOptions, ServerAddr};
use futures::{StreamExt, TryStreamExt, stream as each};

use super::{
    Client, Committed, GROUPS_MOST, Group, Member, Message, PEEK_MOST, Peek, REQUEST_WITHIN, Read,
    TOPICS_MOST, Target, Tls, Topic, kept_bytes,
};

/// The client's own worker threads: so its pings go on while the plugin waits between reads.
const WORKERS: usize = 2;
/// Closing the runtime when the connection is dropped.
const SHUTDOWN_WITHIN: Duration = Duration::from_secs(3);
/// Streams asked for their consumers at once; messages asked for at once in a peek.
const IN_FLIGHT: usize = 16;
/// A stream this full (of its message or byte limit) says so in its state.
const FULL_PERCENT: u64 = 90;
/// Sequences tried past the ones found deleted, at most, in a peek.
const GAPS_MOST: u64 = 2000;
/// The prefixes NATS gives the streams under a key-value bucket and an object store.
const BUCKET_PREFIXES: [&str; 2] = ["KV_", "OBJ_"];

/// A connection to one NATS server (or cluster): the client on a runtime of its own. Its calls
/// block the caller (the plugin is not async).
pub struct Nats {
    /// The servers, as given, for the words of an error.
    address: String,
    /// The password or token, kept only to blank it out of any error text.
    secret: Option<String>,
    jetstream: Context,
    runtime: Owned,
}

/// The client's runtime, shut down within [`SHUTDOWN_WITHIN`] however it is let go, a connection
/// that failed half way included: a runtime dropped as it is waits for its blocking work, and a
/// name lookup may take the system long.
struct Owned(Option<tokio::runtime::Runtime>);

impl Drop for Owned {
    fn drop(&mut self) {
        if let Some(runtime) = self.0.take() {
            runtime.shutdown_timeout(SHUTDOWN_WITHIN);
        }
    }
}

impl Nats {
    pub fn connect(target: &Target, until: Instant) -> Result<Self> {
        let address = target.address.trim().to_owned();
        let servers = servers(&address)?;
        let owned = Owned(Some(
            tokio::runtime::Builder::new_multi_thread()
                .worker_threads(WORKERS)
                .thread_name("ut-queues-nats")
                .enable_all()
                .build()
                .map_err(|error| anyhow!("could not start the NATS client: {error}"))?,
        ));
        let Some(runtime) = owned.0.as_ref() else {
            bail!("the NATS connection is closed");
        };
        // The client's TLS asks rustls for the process's provider; with another engine's TLS
        // built in too (aws-lc-rs) rustls cannot choose one and panics. Ring is this client's
        // (an error only says one is already chosen).
        let _ = rustls::crypto::ring::default_provider().install_default();
        let secret = target.password.clone().filter(|secret| !secret.is_empty());
        let options = options(target)?;
        let creds = target.creds.trim().to_owned();
        let connected = within(runtime, until, async move {
            let options = if creds.is_empty() {
                options
            } else {
                options
                    .credentials_file(&creds)
                    .await
                    .with_context(|| format!("the creds file {creds} cannot be read"))?
            };
            options.connect(servers).await.map_err(anyhow::Error::from)
        });
        let client = settle(connected, &address, secret.as_deref())?;
        // The JetStream context starts a task of its own (its acknowledgements): on this runtime.
        let jetstream = {
            let _inside = runtime.enter();
            jetstream::new(client)
        };
        let nats = Self {
            address,
            secret,
            jetstream,
            runtime: owned,
        };
        // JetStream may be off on this server, or for this account: say so now.
        let jetstream = nats.jetstream.clone();
        let account = nats.run(until, async move {
            jetstream
                .query_account()
                .await
                .map_err(|error| anyhow!("JetStream is not on for this account ({error})"))
        });
        account?;
        Ok(nats)
    }

    /// Runs `future` on the client's runtime within `until`; says why it failed in words.
    fn run<T>(&self, until: Instant, future: impl Future<Output = Result<T>>) -> Result<T> {
        let Some(runtime) = self.runtime.0.as_ref() else {
            bail!("the NATS connection is closed");
        };
        settle(
            within(runtime, until, future),
            &self.address,
            self.secret.as_deref(),
        )
    }
}

impl Client for Nats {
    fn read(&mut self, until: Instant) -> Result<Read> {
        let jetstream = self.jetstream.clone();
        self.run(until, read(jetstream))
    }

    fn peek(&mut self, peek: &Peek, until: Instant) -> Result<Vec<Message>> {
        let jetstream = self.jetstream.clone();
        let name = peek.topic.clone();
        let count = u64::try_from(peek.count.clamp(1, PEEK_MOST)).unwrap_or(1);
        self.run(until, async move {
            let mut stream = jetstream
                .get_stream(&name)
                .await
                .map_err(|error| anyhow!("no stream {name} ({error})"))?;
            let state = stream.info().await?.state.clone();
            last_messages(&stream, state.first_sequence, state.last_sequence, count).await
        })
    }
}

/// The servers in `address`: `nats://host:4222`, `tls://host:4222` or `host:4222`, split by
/// commas.
fn servers(address: &str) -> Result<Vec<ServerAddr>> {
    let servers: Vec<ServerAddr> = address
        .split(',')
        .map(str::trim)
        .filter(|one| !one.is_empty())
        .map(|one| {
            one.parse::<ServerAddr>()
                .map_err(|_| anyhow!("not a NATS address: {one}"))
        })
        .collect::<Result<_>>()?;
    if servers.is_empty() {
        bail!("no NATS address");
    }
    Ok(servers)
}

/// The client's options for `target`: who it is, TLS, how long it waits.
fn options(target: &Target) -> Result<ConnectOptions> {
    let mut options = ConnectOptions::new()
        .name("unifyterm")
        .connection_timeout(REQUEST_WITHIN)
        .request_timeout(Some(REQUEST_WITHIN));
    let password = target.password.clone().unwrap_or_default();
    if !target.user.is_empty() {
        options = options.user_and_password(target.user.clone(), password);
    } else if !password.is_empty() {
        options = options.token(password);
    }
    match target.tls {
        Tls::Off => {}
        Tls::On => options = options.require_tls(true),
        Tls::Insecure => {
            options = options.require_tls(true).tls_client_config(insecure_tls()?);
        }
    }
    Ok(options)
}

/// TLS that takes any certificate (a test server's own); the signatures are still checked.
fn insecure_tls() -> Result<rustls::ClientConfig> {
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    Ok(
        rustls::ClientConfig::builder_with_provider(Arc::clone(&provider))
            .with_safe_default_protocol_versions()
            .map_err(|error| anyhow!("TLS: {error}"))?
            .dangerous()
            .with_custom_certificate_verifier(Arc::new(AnyCertificate(provider)))
            .with_no_client_auth(),
    )
}

#[derive(Debug)]
struct AnyCertificate(Arc<rustls::crypto::CryptoProvider>);

impl rustls::client::danger::ServerCertVerifier for AnyCertificate {
    fn verify_server_cert(
        &self,
        _end_entity: &rustls::pki_types::CertificateDer<'_>,
        _intermediates: &[rustls::pki_types::CertificateDer<'_>],
        _server_name: &rustls::pki_types::ServerName<'_>,
        _ocsp_response: &[u8],
        _now: rustls::pki_types::UnixTime,
    ) -> Result<rustls::client::danger::ServerCertVerified, rustls::Error> {
        Ok(rustls::client::danger::ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &rustls::pki_types::CertificateDer<'_>,
        dss: &rustls::DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls12_signature(
            message,
            cert,
            dss,
            &self.0.signature_verification_algorithms,
        )
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &rustls::pki_types::CertificateDer<'_>,
        dss: &rustls::DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(
            message,
            cert,
            dss,
            &self.0.signature_verification_algorithms,
        )
    }

    fn supported_verify_schemes(&self) -> Vec<rustls::SignatureScheme> {
        self.0.signature_verification_algorithms.supported_schemes()
    }
}

/// `future` on `runtime`, given until `until` (at least a millisecond); none when it ran out.
fn within<T>(
    runtime: &tokio::runtime::Runtime,
    until: Instant,
    future: impl Future<Output = Result<T>>,
) -> Option<Result<T>> {
    let time = until
        .saturating_duration_since(Instant::now())
        .max(Duration::from_millis(1));
    runtime
        .block_on(async move { tokio::time::timeout(time, future).await })
        .ok()
}

/// What the client said, as one line a person reads: never a stack, never the secret.
fn settle<T>(answer: Option<Result<T>>, address: &str, secret: Option<&str>) -> Result<T> {
    match answer {
        Some(Ok(value)) => Ok(value),
        Some(Err(error)) => {
            let mut text = once_each(&ut_plugin_kit::text::one_line(&format!("{error:#}")));
            if let Some(secret) = secret {
                text = text.replace(secret, "***");
            }
            // The client's own kind of failure; the text (the system's words, in its language)
            // only for a refusal that comes later, on a JetStream request.
            let kind = error
                .downcast_ref::<async_nats::ConnectError>()
                .map(async_nats::ConnectError::kind);
            let refused = matches!(
                kind,
                Some(ConnectErrorKind::Authentication | ConnectErrorKind::AuthorizationViolation)
            ) || text.to_lowercase().contains("authorization violation");
            if refused {
                bail!("NATS at {address} refused the user, password, token or creds ({text})");
            }
            // rustls's own words (not the system's), carried as an IO error by the client.
            if matches!(kind, Some(ConnectErrorKind::Tls))
                || text.contains("invalid peer certificate")
            {
                bail!(
                    "NATS at {address}: its TLS certificate is not trusted here ({text}); TLS \
                     insecure takes any certificate (a test server's own)"
                );
            }
            if matches!(
                kind,
                Some(ConnectErrorKind::Io | ConnectErrorKind::TimedOut | ConnectErrorKind::Dns)
            ) {
                bail!("NATS at {address} did not answer ({text})");
            }
            bail!("NATS at {address}: {text}")
        }
        None => bail!("NATS at {address} did not answer in time"),
    }
}

/// An error's chain said once: the client repeats its cause (`authorization violation: nats:
/// authorization violation`); each part is kept once, in order, without the bare `nats`.
fn once_each(text: &str) -> String {
    let mut kept: Vec<&str> = Vec::new();
    for part in text.split(": ").map(str::trim) {
        if !part.is_empty() && !part.eq_ignore_ascii_case("nats") && !kept.contains(&part) {
            kept.push(part);
        }
    }
    kept.join(": ")
}

/// The account's streams and their consumers, at most [`TOPICS_MOST`] and [`GROUPS_MOST`].
async fn read(jetstream: Context) -> Result<Read> {
    // The server lists in no set order: all of them, by name, then the first so many, so the
    // same rows stay, in the same place, from read to read.
    let mut infos: Vec<stream::Info> = jetstream.streams().try_collect().await?;
    infos.sort_by(|a, b| a.config.name.cmp(&b.config.name));
    let mut cut = infos.len() > TOPICS_MOST;
    infos.truncate(TOPICS_MOST);
    let consumers: Vec<Result<Option<Vec<consumer::Info>>>> = each::iter(infos.iter())
        .map(|info| consumers_of(&jetstream, info.config.name.clone()))
        .buffered(IN_FLIGHT)
        .collect()
        .await;
    let mut read = Read::default();
    for (info, consumers) in infos.iter().zip(consumers) {
        // Deleted since it was listed: left out, as if listed a moment later.
        let Some(mut consumers) = consumers? else {
            continue;
        };
        let room = GROUPS_MOST.saturating_sub(read.groups.len());
        if consumers.len() > room {
            consumers.truncate(room);
            cut = true;
        }
        read.topics.push(topic_of(info, &consumers));
        read.groups.extend(consumers.iter().map(group_of));
    }
    read.cut = cut;
    Ok(read)
}

/// A stream's consumers; none when the stream was deleted since it was listed.
async fn consumers_of(jetstream: &Context, name: String) -> Result<Option<Vec<consumer::Info>>> {
    let stream = jetstream
        .get_stream_no_info(&name)
        .await
        .map_err(|error| anyhow!("stream {name}: {error}"))?;
    let mut consumers = Vec::new();
    let mut listed = stream.consumers();
    loop {
        match listed.try_next().await {
            Ok(Some(info)) => consumers.push(info),
            Ok(None) => break,
            Err(error) if no_stream(&error) => return Ok(None),
            Err(error) => return Err(anyhow!("stream {name}: {error}")),
        }
    }
    // As the streams: all, by name; the caller keeps the first so many.
    consumers.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(Some(consumers))
}

/// The server said "stream not found" (JetStream's error code 10059), anywhere in the chain.
fn no_stream(error: &(dyn std::error::Error + 'static)) -> bool {
    let mut cause: Option<&(dyn std::error::Error + 'static)> = Some(error);
    while let Some(one) = cause {
        if one
            .downcast_ref::<jetstream::Error>()
            .is_some_and(|said| said.error_code() == jetstream::ErrorCode::STREAM_NOT_FOUND)
        {
            return true;
        }
        cause = one.source();
    }
    false
}

/// A stream as the window's topic.
fn topic_of(info: &stream::Info, consumers: &[consumer::Info]) -> Topic {
    let config = &info.config;
    let state = &info.state;
    let backlog = consumers
        .iter()
        .map(|consumer| consumer.num_pending)
        .max()
        .unwrap_or(state.messages);
    let delivered = consumers
        .iter()
        .map(|consumer| consumer.delivered.stream_sequence)
        .max();
    Topic {
        name: config.name.clone(),
        internal: BUCKET_PREFIXES
            .iter()
            .any(|prefix| config.name.starts_with(prefix)),
        backlog: Some(backlog),
        published: Some(state.last_sequence),
        delivered,
        consumers: Some(u64::try_from(state.consumer_count).unwrap_or(u64::MAX)),
        state: stream_state(info),
        facts: stream_facts(info),
        ..Topic::default()
    }
}

/// Sealed, a mirror or sourced, and how full it is when near a limit; empty when none holds.
fn stream_state(info: &stream::Info) -> String {
    let config = &info.config;
    let mut words = Vec::new();
    if config.sealed {
        words.push("sealed".to_owned());
    }
    if let Some(mirror) = &config.mirror {
        words.push(format!("mirror of {}", mirror.name));
    }
    if config
        .sources
        .as_ref()
        .is_some_and(|sources| !sources.is_empty())
    {
        words.push("sourced".to_owned());
    }
    let full = [
        percent(info.state.messages, config.max_messages),
        percent(info.state.bytes, config.max_bytes),
    ]
    .into_iter()
    .flatten()
    .max();
    if let Some(full) = full.filter(|full| *full >= FULL_PERCENT) {
        words.push(format!("{full}% full"));
    }
    words.join(", ")
}

/// How much of `limit` `used` takes, in whole percent; none with no limit (`-1` or `0`).
fn percent(used: u64, limit: i64) -> Option<u64> {
    let limit = u64::try_from(limit).ok().filter(|limit| *limit > 0)?;
    Some(used.saturating_mul(100) / limit)
}

fn stream_facts(info: &stream::Info) -> Vec<(String, String)> {
    let config = &info.config;
    let state = &info.state;
    let mut facts = vec![
        ("subjects".to_owned(), config.subjects.join(", ")),
        ("storage".to_owned(), storage(config.storage).to_owned()),
        (
            "retention".to_owned(),
            retention(config.retention).to_owned(),
        ),
        ("replicas".to_owned(), config.num_replicas.to_string()),
    ];
    if let Some(cluster) = &info.cluster {
        if let Some(leader) = &cluster.leader {
            facts.push(("leader".to_owned(), leader.clone()));
        }
        if !cluster.replicas.is_empty() {
            let peers: Vec<String> = cluster
                .replicas
                .iter()
                .map(|peer| {
                    let how = if peer.offline {
                        "offline"
                    } else if peer.current {
                        "current"
                    } else {
                        "behind"
                    };
                    format!("{} {how}", peer.name)
                })
                .collect();
            facts.push(("peers".to_owned(), peers.join(", ")));
        }
    }
    facts.push(("messages".to_owned(), state.messages.to_string()));
    facts.push(("bytes".to_owned(), state.bytes.to_string()));
    facts.push((
        "max messages".to_owned(),
        limit(
            config.max_messages,
            percent(state.messages, config.max_messages),
        ),
    ));
    facts.push((
        "max bytes".to_owned(),
        limit(config.max_bytes, percent(state.bytes, config.max_bytes)),
    ));
    facts.push((
        "max age".to_owned(),
        if config.max_age.is_zero() {
            "none".to_owned()
        } else {
            seconds(config.max_age)
        },
    ));
    facts.push(("discard".to_owned(), discard(config.discard).to_owned()));
    facts.push((
        "duplicates window".to_owned(),
        seconds(config.duplicate_window),
    ));
    facts.push((
        "sequences".to_owned(),
        format!("{}..{}", state.first_sequence, state.last_sequence),
    ));
    if state.messages > 0 {
        facts.push(("first".to_owned(), time(state.first_timestamp)));
        facts.push(("last".to_owned(), time(state.last_timestamp)));
    }
    if let Some(deleted) = state.deleted_count.filter(|deleted| *deleted > 0) {
        facts.push(("deleted".to_owned(), deleted.to_string()));
    }
    if let Some(description) = config.description.as_ref().filter(|text| !text.is_empty()) {
        facts.push(("description".to_owned(), description.clone()));
    }
    facts
}

/// A limit and how much of it is used; `none` with no limit.
fn limit(limit: i64, used: Option<u64>) -> String {
    match used {
        Some(used) => format!("{limit} ({used}% used)"),
        None => "none".to_owned(),
    }
}

fn seconds(duration: Duration) -> String {
    format!("{} s", duration.as_secs())
}

fn time(time: chrono::DateTime<chrono::Utc>) -> String {
    time.format("%Y-%m-%d %H:%M:%S UTC").to_string()
}

fn storage(storage: StorageType) -> &'static str {
    match storage {
        StorageType::File => "file",
        StorageType::Memory => "memory",
    }
}

fn retention(retention: RetentionPolicy) -> &'static str {
    match retention {
        RetentionPolicy::Limits => "limits",
        RetentionPolicy::Interest => "interest",
        RetentionPolicy::WorkQueue => "work queue",
    }
}

fn discard(discard: DiscardPolicy) -> &'static str {
    match discard {
        DiscardPolicy::Old => "old",
        DiscardPolicy::New => "new",
    }
}

/// A consumer as the window's group.
fn group_of(info: &consumer::Info) -> Group {
    let config = &info.config;
    let push = config.deliver_subject.is_some();
    let mut state = vec![if push { "push" } else { "pull" }];
    if config.durable_name.is_none() {
        state.push("ephemeral");
    }
    if info.paused {
        state.push("paused");
    }
    // Who reads it now: a push consumer's bound deliverer, a pull consumer's waiting requests.
    let members = if push {
        if info.push_bound {
            vec![Member {
                client: config
                    .deliver_group
                    .clone()
                    .unwrap_or_else(|| "bound".to_owned()),
                host: String::new(),
            }]
        } else {
            Vec::new()
        }
    } else if info.num_waiting > 0 {
        vec![Member {
            client: format!("{} pull requests waiting", info.num_waiting),
            host: String::new(),
        }]
    } else {
        Vec::new()
    };
    let at = i64::try_from(info.delivered.stream_sequence).unwrap_or(i64::MAX);
    let pending = i64::try_from(info.num_pending).unwrap_or(i64::MAX);
    Group {
        name: info.name.clone(),
        state: state.join(", "),
        members,
        offsets: vec![Committed {
            topic: info.stream_name.clone(),
            partition: String::new(),
            offset: at,
            end: Some(at.saturating_add(pending)),
            member: String::new(),
        }],
        facts: consumer_facts(info),
        scope: info.stream_name.clone(),
        ..Group::default()
    }
}

fn consumer_facts(info: &consumer::Info) -> Vec<(String, String)> {
    let config = &info.config;
    let mut facts = vec![
        ("pending".to_owned(), info.num_pending.to_string()),
        ("ack pending".to_owned(), info.num_ack_pending.to_string()),
        ("redelivered".to_owned(), info.num_redelivered.to_string()),
        ("waiting pulls".to_owned(), info.num_waiting.to_string()),
        (
            "delivered".to_owned(),
            format!("stream {}", info.delivered.stream_sequence),
        ),
        (
            "acknowledged".to_owned(),
            format!("stream {}", info.ack_floor.stream_sequence),
        ),
    ];
    if let Some(active) = info.delivered.last_active {
        facts.push(("last active".to_owned(), time(active)));
    }
    let filters: Vec<&str> = std::iter::once(config.filter_subject.as_str())
        .chain(config.filter_subjects.iter().map(String::as_str))
        .filter(|filter| !filter.is_empty())
        .collect();
    if !filters.is_empty() {
        facts.push(("filter".to_owned(), filters.join(", ")));
    }
    facts.push(("deliver".to_owned(), deliver(&config.deliver_policy)));
    facts.push(("ack".to_owned(), ack(config.ack_policy).to_owned()));
    facts.push(("ack wait".to_owned(), seconds(config.ack_wait)));
    facts.push((
        "max deliver".to_owned(),
        if config.max_deliver > 0 {
            config.max_deliver.to_string()
        } else {
            "none".to_owned()
        },
    ));
    facts.push((
        "max ack pending".to_owned(),
        if config.max_ack_pending > 0 {
            config.max_ack_pending.to_string()
        } else {
            "none".to_owned()
        },
    ));
    if let Some(group) = config.deliver_group.as_ref() {
        facts.push(("deliver group".to_owned(), group.clone()));
    }
    facts
}

fn deliver(policy: &DeliverPolicy) -> String {
    match policy {
        DeliverPolicy::All => "all".to_owned(),
        DeliverPolicy::Last => "last".to_owned(),
        DeliverPolicy::New => "new".to_owned(),
        DeliverPolicy::LastPerSubject => "last per subject".to_owned(),
        DeliverPolicy::ByStartSequence { start_sequence } => {
            format!("from sequence {start_sequence}")
        }
        DeliverPolicy::ByStartTime { start_time } => format!("from {}", time(*start_time)),
    }
}

fn ack(policy: AckPolicy) -> &'static str {
    match policy {
        AckPolicy::Explicit => "explicit",
        AckPolicy::None => "none",
        AckPolicy::All => "all",
    }
}

/// The last `count` messages of a stream, oldest first by sequence, skipping deleted ones: at
/// most [`GAPS_MOST`] sequences more are tried.
async fn last_messages(
    stream: &stream::Stream,
    first: u64,
    last: u64,
    count: u64,
) -> Result<Vec<Message>> {
    let mut found: Vec<Message> = Vec::new();
    let mut next = last;
    let mut tried = 0_u64;
    while found.len() < usize::try_from(count).unwrap_or(usize::MAX)
        && next >= first.max(1)
        && tried < count.saturating_add(GAPS_MOST)
    {
        let want = count - u64::try_from(found.len()).unwrap_or(0);
        let lowest = next.saturating_sub(want - 1).max(first.max(1));
        let sequences: Vec<u64> = (lowest..=next).rev().collect();
        tried = tried.saturating_add(u64::try_from(sequences.len()).unwrap_or(0));
        let answers: Vec<_> = each::iter(sequences)
            .map(|sequence| stream.get_raw_message(sequence))
            .buffered(IN_FLIGHT)
            .collect()
            .await;
        for answer in answers {
            match answer {
                Ok(message) => found.push(message_of(&message)),
                Err(error)
                    if error.kind()
                        == async_nats::jetstream::stream::LastRawMessageErrorKind::NoMessageFound => {}
                Err(error) => return Err(anyhow!("could not get a message: {error}")),
            }
        }
        if lowest <= first.max(1) {
            break;
        }
        next = lowest - 1;
    }
    found.truncate(usize::try_from(count).unwrap_or(usize::MAX));
    // Gathered newest first; shown oldest first, as every engine shows them.
    found.reverse();
    Ok(found)
}

/// A stored message as the window's: its subject as its key.
fn message_of(message: &async_nats::jetstream::message::StreamMessage) -> Message {
    let (value, size) = kept_bytes(&message.payload);
    let (key, _) = kept_bytes(message.subject.as_bytes());
    let mut headers: Vec<(String, String)> = message
        .headers
        .iter()
        .flat_map(|(name, values)| {
            values
                .iter()
                .map(move |value| (name.to_string(), value.to_string()))
        })
        .collect();
    headers.sort();
    Message {
        partition: String::new(),
        offset: i64::try_from(message.sequence).unwrap_or(i64::MAX),
        time: Some(message.time.timestamp_millis()),
        key,
        headers,
        value,
        size,
        redelivered: false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// A stream's info as `nats-server` 2.12 answers `STREAM.INFO`.
    fn stream_info(name: &str, messages: u64, extra: &serde_json::Value) -> stream::Info {
        let mut config = json!({
            "name": name, "subjects": [format!("{name}.>")], "retention": "limits",
            "max_consumers": -1, "max_msgs": -1, "max_bytes": -1, "max_age": 0,
            "max_msgs_per_subject": -1, "max_msg_size": -1, "discard": "old", "storage": "file",
            "num_replicas": 1, "duplicate_window": 120_000_000_000_u64, "sealed": false,
            "deny_delete": false, "deny_purge": false, "allow_rollup_hdrs": false,
            "allow_direct": true, "mirror_direct": false
        });
        if let (Some(config), Some(extra)) = (config.as_object_mut(), extra.as_object()) {
            for (key, value) in extra {
                config.insert(key.clone(), value.clone());
            }
        }
        serde_json::from_value(json!({
            "config": config,
            "created": "2026-12-11T08:00:00Z",
            "state": {
                "messages": messages, "bytes": messages * 100, "first_seq": 1,
                "first_ts": "2026-12-11T08:00:01Z", "last_seq": messages,
                "last_ts": "2026-12-11T08:05:00Z", "consumer_count": 1, "num_subjects": 1
            },
            "ts": "2026-12-11T08:06:00Z"
        }))
        .expect("it holds")
    }

    /// A consumer's info as `CONSUMER.INFO` answers.
    fn consumer_info(
        name: &str,
        delivered: u64,
        pending: u64,
        extra: &serde_json::Value,
    ) -> consumer::Info {
        let mut config = json!({
            "durable_name": name, "name": name, "deliver_policy": "all", "ack_policy": "explicit",
            "ack_wait": 30_000_000_000_u64, "max_deliver": -1, "filter_subject": "orders.new",
            "replay_policy": "instant", "max_waiting": 512, "max_ack_pending": 1000,
            "num_replicas": 0
        });
        if let (Some(config), Some(extra)) = (config.as_object_mut(), extra.as_object()) {
            for (key, value) in extra {
                config.insert(key.clone(), value.clone());
            }
        }
        serde_json::from_value(json!({
            "stream_name": "orders", "name": name, "created": "2026-12-11T08:00:00Z",
            "config": config,
            "delivered": {"consumer_seq": delivered, "stream_seq": delivered,
                          "last_active": "2026-12-11T08:04:00Z"},
            "ack_floor": {"consumer_seq": delivered.saturating_sub(2), "stream_seq": delivered.saturating_sub(2)},
            "num_ack_pending": 2, "num_redelivered": 1, "num_waiting": 0,
            "num_pending": pending, "ts": "2026-12-11T08:06:00Z"
        }))
        .expect("it holds")
    }

    #[test]
    fn a_consumer_lags_by_its_pending_and_the_stream_by_its_slowest_consumer() {
        let stream = stream_info("orders", 50, &json!({}));
        let fast = consumer_info("fast", 45, 5, &json!({}));
        let slow = consumer_info("slow", 20, 30, &json!({}));
        let read = Read {
            topics: vec![topic_of(&stream, &[fast.clone(), slow.clone()])],
            groups: vec![group_of(&fast), group_of(&slow)],
            cut: false,
        };
        assert_eq!(read.topics[0].backlog, Some(30));
        assert_eq!(read.topics[0].published, Some(50));
        assert_eq!(read.topics[0].delivered, Some(45));
        assert_eq!(
            read.topics[0].partitions.len(),
            0,
            "a stream has no partitions"
        );
        assert_eq!(crate::model::group_lag(&read.groups[0], &read), 5);
        assert_eq!(crate::model::group_lag(&read.groups[1], &read), 30);
        assert_eq!(
            crate::model::readers(&read.topics[0], &read).len(),
            2,
            "both consumers read orders"
        );
        assert_eq!(read.groups[1].state, "pull");
        assert!(
            read.groups[1].members.is_empty(),
            "no pull waits: nothing reads it now"
        );
        assert!(crate::model::empty_group(&read.groups[1]));
    }

    #[test]
    fn a_stream_with_no_consumer_holds_its_messages_as_its_backlog() {
        let topic = topic_of(&stream_info("audit", 7, &json!({})), &[]);
        assert_eq!(topic.backlog, Some(7));
        assert_eq!(topic.delivered, None);
        assert!(!topic.internal);
        assert_eq!(topic.state, "");
    }

    #[test]
    fn a_stream_says_sealed_a_mirror_and_near_its_limits() {
        let full = stream_info(
            "orders",
            95,
            &json!({"max_msgs": 100, "sealed": true, "mirror": {"name": "upstream"}}),
        );
        assert_eq!(stream_state(&full), "sealed, mirror of upstream, 95% full");
        let facts = stream_facts(&full);
        let fact = |label: &str| {
            facts
                .iter()
                .find(|(name, _)| name == label)
                .map(|(_, value)| value.clone())
        };
        assert_eq!(fact("max messages").as_deref(), Some("100 (95% used)"));
        assert_eq!(fact("max bytes").as_deref(), Some("none"));
        assert_eq!(fact("max age").as_deref(), Some("none"));
        assert_eq!(fact("subjects").as_deref(), Some("orders.>"));
        assert_eq!(fact("sequences").as_deref(), Some("1..95"));
        assert_eq!(fact("duplicates window").as_deref(), Some("120 s"));
        let roomy = stream_info("orders", 89, &json!({"max_msgs": 100}));
        assert_eq!(stream_state(&roomy), "");
    }

    #[test]
    fn key_value_and_object_buckets_are_the_engine_s_own() {
        assert!(topic_of(&stream_info("KV_config", 1, &json!({})), &[]).internal);
        assert!(topic_of(&stream_info("OBJ_files", 1, &json!({})), &[]).internal);
        assert!(!topic_of(&stream_info("KVX", 1, &json!({})), &[]).internal);
    }

    #[test]
    fn a_consumer_says_how_it_is_read_and_its_config() {
        let push = consumer_info(
            "mailer",
            10,
            0,
            &json!({"deliver_subject": "deliver.mailer", "deliver_group": "mailers",
                   "durable_name": null}),
        );
        let mut bound = push.clone();
        bound.push_bound = true;
        let group = group_of(&bound);
        assert_eq!(group.state, "push, ephemeral");
        assert_eq!(group.members.len(), 1);
        assert_eq!(group.members[0].client, "mailers");
        assert!(group_of(&push).members.is_empty(), "nothing bound");
        let mut waiting = consumer_info("worker", 3, 4, &json!({}));
        waiting.num_waiting = 2;
        let group = group_of(&waiting);
        assert_eq!(group.members[0].client, "2 pull requests waiting");
        let fact = |label: &str| {
            group
                .facts
                .iter()
                .find(|(name, _)| name == label)
                .map(|(_, value)| value.clone())
        };
        assert_eq!(fact("ack pending").as_deref(), Some("2"));
        assert_eq!(fact("redelivered").as_deref(), Some("1"));
        assert_eq!(fact("filter").as_deref(), Some("orders.new"));
        assert_eq!(fact("ack").as_deref(), Some("explicit"));
        assert_eq!(fact("ack wait").as_deref(), Some("30 s"));
        assert_eq!(fact("max deliver").as_deref(), Some("none"));
        assert_eq!(fact("acknowledged").as_deref(), Some("stream 1"));
        assert_eq!(group.offsets[0].offset, 3);
        assert_eq!(group.offsets[0].end, Some(7));
    }

    /// A server that never answers (TEST-NET-1, routed nowhere): the connection fails at its
    /// time, and what it started is let go in a bounded time after.
    #[test]
    fn a_connection_that_fails_half_way_is_let_go_in_time() {
        let target = Target {
            engine: super::super::Engine::Nats,
            address: "nats://192.0.2.1:4222".to_owned(),
            user: String::new(),
            password: None,
            tls: Tls::Off,
            mechanism: super::super::Mechanism::None,
            vhost: String::new(),
            creds: String::new(),
        };
        let started = Instant::now();
        let failed = Nats::connect(&target, started + Duration::from_secs(1));
        let took = started.elapsed();
        assert!(failed.is_err());
        assert!(
            took < Duration::from_secs(1) + SHUTDOWN_WITHIN + Duration::from_millis(500),
            "{took:?}"
        );
    }

    #[test]
    fn addresses_take_schemes_and_commas_and_refuse_nonsense() {
        assert_eq!(
            servers("nats://a:4222, tls://b:4223,c")
                .expect("it holds")
                .len(),
            3
        );
        assert!(servers(" , ").is_err());
        assert!(servers("http://a:4222").is_err());
    }

    #[test]
    fn errors_never_hold_the_secret() {
        let error = settle::<()>(
            Some(Err(anyhow!("authorization violation for made-up-token"))),
            "nats://a:4222",
            Some("made-up-token"),
        )
        .expect_err("it fails")
        .to_string();
        assert!(!error.contains("made-up-token"), "{error}");
        assert!(error.contains("refused"), "{error}");
        assert_eq!(
            once_each(
                "authorization violation: nats: authorization violation: nats: authorization violation"
            ),
            "authorization violation"
        );
        let late = settle::<()>(None, "nats://a:4222", None)
            .expect_err("it fails")
            .to_string();
        assert_eq!(late, "NATS at nats://a:4222 did not answer in time");
    }

    /// A real server: `QUEUES_TEST_NATS` (with JetStream), and its user and password in
    /// `QUEUES_TEST_NATS_USER` / `QUEUES_TEST_NATS_PASSWORD` when it asks for them. The test makes the stream
    /// `ut_test_orders` with 5 messages and the consumer `ut_test_reader` that read none, reads,
    /// peeks, then deletes the stream.
    #[test]
    #[ignore = "needs QUEUES_TEST_NATS"]
    fn a_real_server_s_stream_is_listed_and_peeked() {
        let Ok(address) = std::env::var("QUEUES_TEST_NATS") else {
            return;
        };
        let target = Target {
            engine: super::super::Engine::Nats,
            address,
            user: std::env::var("QUEUES_TEST_NATS_USER").unwrap_or_default(),
            password: std::env::var("QUEUES_TEST_NATS_PASSWORD").ok(),
            tls: Tls::Off,
            mechanism: super::super::Mechanism::None,
            vhost: String::new(),
            creds: String::new(),
        };
        let until = || Instant::now() + Duration::from_secs(30);
        let mut nats = Nats::connect(&target, until()).expect("it holds");
        let jetstream = nats.jetstream.clone();
        nats.run(until(), async move {
            let _ = jetstream.delete_stream("ut_test_orders").await;
            let stream = jetstream
                .create_stream(stream::Config {
                    name: "ut_test_orders".into(),
                    subjects: vec!["ut_test.orders.>".into()],
                    ..stream::Config::default()
                })
                .await?;
            for number in 1..=5 {
                jetstream
                    .publish(
                        format!("ut_test.orders.{number}"),
                        format!("order {number}").into(),
                    )
                    .await?
                    .await?;
            }
            stream
                .create_consumer(consumer::pull::Config {
                    durable_name: Some("ut_test_reader".into()),
                    ..consumer::pull::Config::default()
                })
                .await?;
            Ok(())
        })
        .expect("it holds");
        let read = nats.read(until()).expect("it holds");
        let topic = read
            .topics
            .iter()
            .find(|topic| topic.name == "ut_test_orders")
            .expect("it holds");
        assert_eq!(topic.backlog, Some(5));
        let group = read
            .groups
            .iter()
            .find(|group| group.name == "ut_test_reader")
            .expect("it holds");
        assert_eq!(crate::model::group_lag(group, &read), 5);
        let peek = Peek {
            topic: "ut_test_orders".into(),
            vhost: String::new(),
            partition: None,
            count: 3,
        };
        let messages = nats.peek(&peek, until()).expect("it holds");
        let shown: Vec<String> = messages
            .iter()
            .map(|message| String::from_utf8_lossy(&message.value).into_owned())
            .collect();
        assert_eq!(shown, ["order 3", "order 4", "order 5"]);
        assert_eq!(messages[2].key, b"ut_test.orders.5");
        assert_eq!(
            messages
                .iter()
                .map(|message| message.offset)
                .collect::<Vec<_>>(),
            [3, 4, 5]
        );
        let again = nats.read(until()).expect("it holds");
        let group = again
            .groups
            .iter()
            .find(|group| group.name == "ut_test_reader")
            .expect("it holds");
        assert_eq!(
            crate::model::group_lag(group, &again),
            5,
            "peeking moved nothing"
        );
        let jetstream = nats.jetstream.clone();
        nats.run(until(), async move {
            jetstream.delete_stream("ut_test_orders").await?;
            Ok(())
        })
        .expect("it holds");
        println!("SHOWN {} messages of ut_test_orders", messages.len());
    }

    /// The words of a failure, against real servers: `QUEUES_TEST_NATS` asked with a made-up
    /// wrong password; `QUEUES_TEST_NATS_PLAIN`, a server without JetStream, when set.
    #[test]
    #[ignore = "needs QUEUES_TEST_NATS"]
    fn a_real_server_says_why_it_refuses() {
        let Ok(address) = std::env::var("QUEUES_TEST_NATS") else {
            return;
        };
        let target = |address: String, password: &str| Target {
            engine: super::super::Engine::Nats,
            address,
            user: std::env::var("QUEUES_TEST_NATS_USER").unwrap_or_default(),
            password: Some(password.to_owned()),
            tls: Tls::Off,
            mechanism: super::super::Mechanism::None,
            vhost: String::new(),
            creds: String::new(),
        };
        let until = || Instant::now() + Duration::from_secs(15);
        let wrong = Nats::connect(&target(address, "made-up-wrong"), until())
            .err()
            .expect("refused")
            .to_string();
        assert!(
            wrong.contains("refused the user, password, token or creds"),
            "{wrong}"
        );
        assert!(!wrong.contains("made-up-wrong"), "{wrong}");
        println!("WRONG {wrong}");
        if let Ok(plain) = std::env::var("QUEUES_TEST_NATS_PLAIN") {
            let off = Nats::connect(&target(plain, ""), until())
                .err()
                .expect("no JetStream")
                .to_string();
            assert!(off.contains("JetStream is not on"), "{off}");
            println!("OFF {off}");
        }
        let nowhere = Nats::connect(&target("nats://127.0.0.1:9".into(), ""), until())
            .err()
            .expect("nothing there")
            .to_string();
        assert!(nowhere.contains("did not answer"), "{nowhere}");
        println!("NOWHERE {nowhere}");
    }

    /// The streams of [`a_real_server_s_changes_show_in_the_next_read`]: work (5 messages, a pull
    /// consumer that read none), full (at its limit of 4), and a key-value bucket's.
    async fn made(jetstream: Context, names: [&'static str; 3]) -> Result<()> {
        for name in names {
            let _ = jetstream.delete_stream(name).await;
        }
        let work = jetstream
            .create_stream(stream::Config {
                name: "ut_test_work".into(),
                subjects: vec!["ut_test.work".into()],
                ..stream::Config::default()
            })
            .await?;
        for number in 1..=5 {
            jetstream
                .publish("ut_test.work", format!("job {number}").into())
                .await?
                .await?;
        }
        work.create_consumer(consumer::pull::Config {
            durable_name: Some("ut_test_worker".into()),
            ..consumer::pull::Config::default()
        })
        .await?;
        jetstream
            .create_stream(stream::Config {
                name: "ut_test_full".into(),
                subjects: vec!["ut_test.full".into()],
                max_messages: 4,
                ..stream::Config::default()
            })
            .await?;
        for _ in 0..4 {
            jetstream.publish("ut_test.full", "x".into()).await?.await?;
        }
        jetstream
            .create_stream(stream::Config {
                name: "KV_ut_test_config".into(),
                subjects: vec!["$KV.ut_test_config.>".into()],
                ..stream::Config::default()
            })
            .await?;
        Ok(())
    }

    /// Two of work's messages consumed and acknowledged; full sealed.
    async fn consume_two_and_seal(jetstream: Context) -> Result<()> {
        let work = jetstream.get_stream("ut_test_work").await?;
        let worker: consumer::PullConsumer = work
            .get_consumer("ut_test_worker")
            .await
            .map_err(|error| anyhow!("{error}"))?;
        let mut batch = worker
            .fetch()
            .max_messages(2)
            .messages()
            .await
            .map_err(|error| anyhow!("{error}"))?;
        while let Some(message) = batch.next().await {
            message
                .map_err(|error| anyhow!("{error}"))?
                .ack()
                .await
                .map_err(|error| anyhow!("{error}"))?;
        }
        let mut full = jetstream.get_stream("ut_test_full").await?;
        let mut config = full.info().await?.config.clone();
        config.sealed = true;
        jetstream.update_stream(config).await?;
        Ok(())
    }

    /// What a read shows follows the server: `QUEUES_TEST_NATS` (with JetStream; user and
    /// password as above). Two messages consumed and acknowledged: the lag falls by two. A stream
    /// at its message limit says how full; sealed, it says so. A key-value bucket's stream is
    /// internal. Everything made is deleted after.
    #[test]
    #[ignore = "needs QUEUES_TEST_NATS"]
    fn a_real_server_s_changes_show_in_the_next_read() {
        let Ok(address) = std::env::var("QUEUES_TEST_NATS") else {
            return;
        };
        let target = Target {
            engine: super::super::Engine::Nats,
            address,
            user: std::env::var("QUEUES_TEST_NATS_USER").unwrap_or_default(),
            password: std::env::var("QUEUES_TEST_NATS_PASSWORD").ok(),
            tls: Tls::Off,
            mechanism: super::super::Mechanism::None,
            vhost: String::new(),
            creds: String::new(),
        };
        let until = || Instant::now() + Duration::from_secs(30);
        let mut nats = Nats::connect(&target, until()).expect("connected");
        let names = ["ut_test_work", "ut_test_full", "KV_ut_test_config"];
        nats.run(until(), made(nats.jetstream.clone(), names))
            .expect("made");
        let lag_of = |read: &Read| {
            let group = read
                .groups
                .iter()
                .find(|group| group.name == "ut_test_worker")
                .expect("the worker");
            crate::model::group_lag(group, read)
        };
        let before = nats.read(until()).expect("read");
        assert_eq!(lag_of(&before), 5);
        let topic = |read: &Read, name: &str| {
            read.topics
                .iter()
                .find(|topic| topic.name == name)
                .cloned()
                .expect(name)
        };
        assert_eq!(topic(&before, "ut_test_full").state, "100% full");
        assert!(topic(&before, "KV_ut_test_config").internal);
        assert!(!topic(&before, "ut_test_work").internal);
        nats.run(until(), consume_two_and_seal(nats.jetstream.clone()))
            .expect("consumed and sealed");
        let after = nats.read(until()).expect("read");
        assert_eq!(lag_of(&after), 3, "two consumed");
        assert_eq!(topic(&after, "ut_test_work").backlog, Some(3));
        assert_eq!(topic(&after, "ut_test_work").delivered, Some(2));
        assert_eq!(topic(&after, "ut_test_full").state, "sealed, 100% full");
        let jetstream = nats.jetstream.clone();
        nats.run(until(), async move {
            for name in names {
                jetstream.delete_stream(name).await?;
            }
            Ok(())
        })
        .expect("deleted");
        println!(
            "LAG {} then {}; FULL {:?}",
            lag_of(&before),
            lag_of(&after),
            topic(&after, "ut_test_full").state
        );
    }

    /// A creds file that is not there is said, before any server is asked.
    #[test]
    fn a_missing_creds_file_is_said() {
        let target = Target {
            engine: super::super::Engine::Nats,
            address: "nats://127.0.0.1:9".into(),
            user: String::new(),
            password: None,
            tls: Tls::Off,
            mechanism: super::super::Mechanism::None,
            vhost: String::new(),
            creds: "made-up-missing.creds".into(),
        };
        let error = Nats::connect(&target, Instant::now() + Duration::from_secs(5))
            .err()
            .expect("no creds")
            .to_string();
        assert!(
            error.contains("the creds file made-up-missing.creds cannot be read"),
            "{error}"
        );
    }

    #[test]
    fn a_stream_gone_since_it_was_listed_is_told_apart() {
        #[derive(Debug)]
        struct Around(jetstream::Error);
        impl std::fmt::Display for Around {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                write!(f, "request failed")
            }
        }
        impl std::error::Error for Around {
            fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
                Some(&self.0)
            }
        }
        let said = |code: u64| -> jetstream::Error {
            serde_json::from_value(
                json!({"code": 404, "err_code": code, "description": "stream not found"}),
            )
            .expect("JetStream's error")
        };
        assert!(no_stream(&said(10059)));
        assert!(no_stream(&Around(said(10059))), "found down the chain");
        assert!(
            !no_stream(&Around(said(10014))),
            "consumer not found is another thing"
        );
    }

    /// TLS against `QUEUES_TEST_NATS_TLS` (a server on a self-signed certificate, the token in
    /// `QUEUES_TEST_NATS_TLS_TOKEN`): insecure connects and reads; on refuses the certificate;
    /// off is told the server wants TLS.
    #[test]
    #[ignore = "needs QUEUES_TEST_NATS_TLS"]
    fn a_real_tls_server_takes_insecure_and_refuses_an_unknown_certificate() {
        let Ok(address) = std::env::var("QUEUES_TEST_NATS_TLS") else {
            return;
        };
        let target = |tls: Tls| Target {
            engine: super::super::Engine::Nats,
            address: address.clone(),
            user: String::new(),
            password: std::env::var("QUEUES_TEST_NATS_TLS_TOKEN").ok(),
            tls,
            mechanism: super::super::Mechanism::None,
            vhost: String::new(),
            creds: String::new(),
        };
        let until = || Instant::now() + Duration::from_secs(15);
        let mut insecure = Nats::connect(&target(Tls::Insecure), until()).expect("insecure");
        insecure.read(until()).expect("a read over TLS");
        let on = Nats::connect(&target(Tls::On), until())
            .err()
            .expect("an unknown certificate")
            .to_string();
        println!("ON {on}");
        assert!(
            on.contains("its TLS certificate is not trusted here"),
            "{on}"
        );
        let off = Nats::connect(&target(Tls::Off), until());
        println!("OFF {:?}", off.as_ref().err().map(ToString::to_string));
    }

    /// The streams of [`a_real_server_s_odd_streams_are_read_and_peeked`]: `ut_test_gaps` (10
    /// messages, 8 and 9 deleted), `ut_test_big` (one of 100,000 bytes), `ut_test_empty` (none),
    /// `ut_test_purged` (2, purged), all in memory.
    async fn odd(jetstream: Context) -> Result<()> {
        let make = |name: &str| stream::Config {
            name: name.into(),
            subjects: vec![format!("{name}.>")],
            storage: StorageType::Memory,
            ..stream::Config::default()
        };
        for name in ODD {
            let _ = jetstream.delete_stream(name).await;
        }
        let gaps = jetstream.create_stream(make("ut_test_gaps")).await?;
        for number in 1..=10 {
            jetstream
                .publish("ut_test_gaps.m", format!("m{number}").into())
                .await?
                .await?;
        }
        for sequence in [8, 9] {
            gaps.delete_message(sequence)
                .await
                .map_err(|error| anyhow!("{error}"))?;
        }
        jetstream.create_stream(make("ut_test_big")).await?;
        jetstream
            .publish("ut_test_big.m", vec![b'x'; 100_000].into())
            .await?
            .await?;
        jetstream.create_stream(make("ut_test_empty")).await?;
        let purged = jetstream.create_stream(make("ut_test_purged")).await?;
        for _ in 0..2 {
            jetstream
                .publish("ut_test_purged.m", "x".into())
                .await?
                .await?;
        }
        purged.purge().await.map_err(|error| anyhow!("{error}"))?;
        Ok(())
    }

    const ODD: [&str; 4] = [
        "ut_test_gaps",
        "ut_test_big",
        "ut_test_empty",
        "ut_test_purged",
    ];

    /// Odd streams against `QUEUES_TEST_NATS`: a peek skips deleted messages, asks no further
    /// than the first, keeps 64 KiB of a body, and finds nothing in an empty or purged stream.
    #[test]
    #[ignore = "needs QUEUES_TEST_NATS"]
    fn a_real_server_s_odd_streams_are_read_and_peeked() {
        let Ok(address) = std::env::var("QUEUES_TEST_NATS") else {
            return;
        };
        let target = Target {
            engine: super::super::Engine::Nats,
            address,
            user: std::env::var("QUEUES_TEST_NATS_USER").unwrap_or_default(),
            password: std::env::var("QUEUES_TEST_NATS_PASSWORD").ok(),
            tls: Tls::Off,
            mechanism: super::super::Mechanism::None,
            vhost: String::new(),
            creds: String::new(),
        };
        let until = || Instant::now() + Duration::from_secs(30);
        let mut nats = Nats::connect(&target, until()).expect("connected");
        nats.run(until(), odd(nats.jetstream.clone()))
            .expect("made");
        let mut peek = |topic: &str, count: usize| {
            let peek = Peek {
                topic: topic.into(),
                vhost: String::new(),
                partition: None,
                count,
            };
            nats.peek(&peek, until()).expect("peeked")
        };
        let sequences = |messages: &[Message]| -> Vec<i64> {
            messages.iter().map(|message| message.offset).collect()
        };
        assert_eq!(sequences(&peek("ut_test_gaps", 3)), [6, 7, 10]);
        assert_eq!(
            sequences(&peek("ut_test_gaps", 20)),
            [1, 2, 3, 4, 5, 6, 7, 10],
            "no further than the first"
        );
        let big = peek("ut_test_big", 1);
        assert_eq!((big[0].value.len(), big[0].size), (64 * 1024, 100_000));
        assert_eq!(peek("ut_test_empty", 5).len(), 0);
        assert_eq!(peek("ut_test_purged", 5).len(), 0);
        let read = nats.read(until()).expect("read");
        let purged = read
            .topics
            .iter()
            .find(|topic| topic.name == "ut_test_purged")
            .expect("purged");
        assert_eq!((purged.backlog, purged.published), (Some(0), Some(2)));
        let jetstream = nats.jetstream.clone();
        nats.run(until(), async move {
            for name in ODD {
                jetstream.delete_stream(name).await?;
            }
            Ok(())
        })
        .expect("deleted");
        println!("ODD gaps, big, empty, purged: as expected");
    }

    /// Past [`TOPICS_MOST`] against `QUEUES_TEST_NATS_MANY` (a server of its own, its token in
    /// `QUEUES_TEST_NATS_MANY_TOKEN`: while it holds 2,001 streams, the other tests' streams
    /// would be cut): a read of 2,000, cut and said so, the first by name. Deleted after.
    #[test]
    #[ignore = "needs QUEUES_TEST_NATS_MANY"]
    fn a_real_server_past_the_most_streams_is_cut() {
        let Ok(address) = std::env::var("QUEUES_TEST_NATS_MANY") else {
            return;
        };
        let target = Target {
            engine: super::super::Engine::Nats,
            address,
            user: String::new(),
            password: std::env::var("QUEUES_TEST_NATS_MANY_TOKEN").ok(),
            tls: Tls::Off,
            mechanism: super::super::Mechanism::None,
            vhost: String::new(),
            creds: String::new(),
        };
        let until = || Instant::now() + Duration::from_secs(120);
        let mut nats = Nats::connect(&target, until()).expect("connected");
        let names: Vec<String> = (0..=TOPICS_MOST)
            .map(|number| format!("ut_test_many_{number:04}"))
            .collect();
        let each_stream = |jetstream: Context, names: Vec<String>, make: bool| async move {
            each::iter(names)
                .map(|name| {
                    let jetstream = jetstream.clone();
                    async move {
                        if make {
                            jetstream
                                .create_stream(stream::Config {
                                    subjects: vec![format!("{name}.>")],
                                    name,
                                    storage: StorageType::Memory,
                                    ..stream::Config::default()
                                })
                                .await
                                .map(|_| ())
                                .map_err(|error| anyhow!("{error}"))
                        } else {
                            jetstream
                                .delete_stream(&name)
                                .await
                                .map(|_| ())
                                .map_err(|error| anyhow!("{error}"))
                        }
                    }
                })
                .buffer_unordered(64)
                .collect::<Vec<Result<()>>>()
                .await
                .into_iter()
                .collect::<Result<()>>()
        };
        let made = Instant::now();
        nats.run(
            until(),
            each_stream(nats.jetstream.clone(), names.clone(), true),
        )
        .expect("made");
        let made = made.elapsed();
        let started = Instant::now();
        let read = nats.read(until()).expect("read");
        let took = started.elapsed();
        let jetstream = nats.jetstream.clone();
        let mut all: Vec<String> = nats
            .run(until(), async move {
                jetstream
                    .stream_names()
                    .try_collect::<Vec<String>>()
                    .await
                    .map_err(|error| anyhow!("{error}"))
            })
            .expect("names");
        all.sort();
        nats.run(until(), each_stream(nats.jetstream.clone(), names, false))
            .expect("deleted");
        assert!(read.cut);
        assert_eq!(read.topics.len(), TOPICS_MOST);
        assert!(
            read.topics
                .windows(2)
                .all(|pair| pair[0].name < pair[1].name),
            "name order"
        );
        // The first 2,000 by name are kept, whatever order the server lists in.
        let kept: Vec<&str> = read
            .topics
            .iter()
            .map(|topic| topic.name.as_str())
            .collect();
        let first: Vec<&str> = all.iter().take(TOPICS_MOST).map(String::as_str).collect();
        assert_eq!(kept, first);
        println!(
            "CUT {} streams read of {}; made in {made:?}, read in {took:?}",
            read.topics.len(),
            TOPICS_MOST + 1
        );
    }

    /// What a process holds on Linux: its threads and its open files.
    #[cfg(target_os = "linux")]
    fn held() -> (usize, usize) {
        let status = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
        let threads = status
            .lines()
            .find_map(|line| line.strip_prefix("Threads:"))
            .and_then(|count| count.trim().parse().ok())
            .unwrap_or(0);
        let files = std::fs::read_dir("/proc/self/fd").map_or(0, Iterator::count);
        (threads, files)
    }

    /// Against `QUEUES_TEST_NATS` on Linux: 30 connections made, read and dropped leave no thread
    /// and no socket behind (the runtime and its connection go with the client).
    #[cfg(target_os = "linux")]
    #[test]
    #[ignore = "needs QUEUES_TEST_NATS"]
    fn a_dropped_client_leaves_nothing_behind() {
        let Ok(address) = std::env::var("QUEUES_TEST_NATS") else {
            return;
        };
        let target = Target {
            engine: super::super::Engine::Nats,
            address,
            user: std::env::var("QUEUES_TEST_NATS_USER").unwrap_or_default(),
            password: std::env::var("QUEUES_TEST_NATS_PASSWORD").ok(),
            tls: Tls::Off,
            mechanism: super::super::Mechanism::None,
            vhost: String::new(),
            creds: String::new(),
        };
        let until = || Instant::now() + Duration::from_secs(20);
        let one = || {
            let mut nats = Nats::connect(&target, until()).expect("connected");
            nats.read(until()).expect("read");
        };
        one();
        let before = held();
        for _ in 0..30 {
            one();
        }
        let after = held();
        println!("HELD threads and files: {before:?} before, {after:?} after 30");
        assert!(after.0 <= before.0 + 1, "threads {before:?} then {after:?}");
        assert!(after.1 <= before.1 + 1, "files {before:?} then {after:?}");
    }
}
