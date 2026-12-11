//! RocketMQ through rocketmq-rust's admin client (`DefaultMQAdminExt`): the name server for the
//! cluster, each master broker for its topics, offsets, groups and their progress. Peeking pulls
//! by offset as the `TOOLS_CONSUMER` group with no offset commit, as `mqadmin` does: nothing a
//! consumer group holds changes.
//!
//! Design: `docs/design-queues.md` §6.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::future::Future;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use anyhow::{Result, anyhow, bail};
use futures::{StreamExt, stream};
use rocketmq_client_rust::{
    AclClientRPCHook, ClientError, ClientRuntime, ClientRuntimeConfig, ConsumerAdmin,
    DefaultMQAdminExt, MQAdminReadExt, OffsetAdmin, PullStatus, RouteAdmin, SessionCredentials,
    TelemetryHandle, TopicAdmin,
};
use rocketmq_model::common::constant::PermName;
use rocketmq_model::common::message::STRING_HASH_SET;
use rocketmq_model::common::message::message_queue::MessageQueue;
use rocketmq_model::common::mix_all;
use rocketmq_model::common::topic::TopicValidator;
use rocketmq_runtime::{RuntimeConfig, RuntimeOwner};

use super::{
    Client, Committed, GROUPS_MOST, Group, Member, Message, PEEK_MOST, Partition, Peek,
    REQUEST_WITHIN, Read, TOPICS_MOST, Target, Tls, Topic, kept_bytes, left,
};

/// The client's own worker threads: its calls wait on the network, not on the CPU.
const WORKERS: usize = 2;
/// Asking a consumer which queues it holds goes through the broker to the client; a slow client
/// must not hold up the whole read.
const RUNNING_INFO_WITHIN: Duration = Duration::from_secs(3);
/// Closing the admin and the runtime when the connection is dropped.
const SHUTDOWN_WITHIN: Duration = Duration::from_secs(3);
/// Offset questions on the way at once: a cluster has thousands of queues, each asked alone.
const IN_FLIGHT: usize = 32;
/// So many messages one pull asks for (a broker gives at most 32 by default).
const PULL_MOST: i64 = 32;
/// The broker's answer "no consumer of this group is online".
const CONSUMER_NOT_ONLINE: i32 = 206;
/// The broker's answer "no permission".
const NO_PERMISSION: i32 = 16;
/// The broker's answer "no such topic".
const TOPIC_NOT_EXIST: i32 = 17;
/// The message property RocketMQ keeps a message's keys in, and its tags.
const KEYS: &str = "KEYS";
const TAGS: &str = "TAGS";

/// Each connection's admin gets its own instance name (the process id and a count).
static CONNECTIONS: AtomicU64 = AtomicU64::new(0);

/// A connection to one RocketMQ cluster: the admin client on a runtime of its own. Its calls
/// block the caller (the plugin is not async).
pub struct Rocketmq {
    /// The name servers, `host:9876;host:9876`, for the words of an error.
    address: String,
    /// The secret key, kept only to blank it out of any error text.
    secret: Option<String>,
    admin: DefaultMQAdminExt,
    client_runtime: Arc<ClientRuntime>,
    /// The tokio runtime the client runs on.
    owner: Owned,
}

/// The client's runtime, let go without waiting however the client is (a connection that failed
/// half way included): a runtime dropped as it is waits for its blocking work.
struct Owned(Option<RuntimeOwner>);

impl Drop for Owned {
    fn drop(&mut self) {
        if let Some(owner) = self.0.take() {
            let _ = owner.shutdown_background();
        }
    }
}

impl Rocketmq {
    pub fn connect(target: &Target, until: Instant) -> Result<Self> {
        if target.tls != Tls::Off {
            bail!(
                "TLS to RocketMQ is not supported yet (the RocketMQ client here is built without \
                 it): connect without TLS"
            );
        }
        let address = name_servers(&target.address)?;
        let held = Owned(Some(
            RuntimeOwner::plan(RuntimeConfig::for_parallelism(
                "ut-queues-rocketmq",
                WORKERS,
            ))
            .map_err(|error| anyhow!("could not start the RocketMQ client: {error}"))?
            .build()
            .map_err(|error| anyhow!("could not start the RocketMQ client: {error}"))?,
        ));
        let Some(owner) = held.0.as_ref() else {
            bail!("the RocketMQ connection is closed");
        };
        let client_runtime = ClientRuntime::try_new(
            owner.root_context().component("client"),
            ClientRuntimeConfig::default(),
            TelemetryHandle::noop(),
        )
        .map_err(|error| anyhow!("could not start the RocketMQ client: {error}"))?;
        let count = CONNECTIONS.fetch_add(1, Ordering::Relaxed);
        let group = format!("ut_queues_admin_{count}");
        let mut admin = if target.user.is_empty() {
            DefaultMQAdminExt::with_admin_ext_group_and_timeout(
                Arc::clone(&client_runtime),
                group,
                REQUEST_WITHIN,
            )
        } else {
            let credentials = SessionCredentials::with_keys(
                target.user.as_str(),
                target.password.clone().unwrap_or_default(),
            );
            DefaultMQAdminExt::with_admin_ext_group_rpc_hook_and_timeout(
                Arc::clone(&client_runtime),
                group,
                Arc::new(AclClientRPCHook::new(credentials)),
                REQUEST_WITHIN,
            )
        };
        admin.set_namesrv_addr(address.as_str());
        let config = admin.client_config_mut();
        config.set_instance_name(format!("ut-queues-{}-{count}", std::process::id()).into());
        config.vip_channel_enabled = false;
        config.set_mq_client_api_timeout(millis(REQUEST_WITHIN));
        let secret = target.password.clone().filter(|secret| !secret.is_empty());
        let within = left(until);
        let started = bounded(owner, within, admin.start());
        settle(started, within, &address, secret.as_deref())?;
        let rocketmq = Self {
            address,
            secret,
            admin,
            client_runtime,
            owner: held,
        };
        // The admin starts without a word to anyone: ask the name server once, so a wrong address
        // or key is said now.
        rocketmq.call(until, RouteAdmin::examine_broker_cluster_info)?;
        Ok(rocketmq)
    }

    /// Runs one call of the admin on its runtime, within `until` (at most a request's time).
    fn call<'a, T, F>(
        &'a self,
        until: Instant,
        call: impl FnOnce(&'a DefaultMQAdminExt) -> F,
    ) -> Result<T>
    where
        F: Future<Output = Result<T, ClientError>> + 'a,
    {
        self.within(left(until), call(&self.admin))
    }

    fn within<T>(
        &self,
        within: Duration,
        future: impl Future<Output = Result<T, ClientError>>,
    ) -> Result<T> {
        let Some(owner) = self.owner.0.as_ref() else {
            bail!("the RocketMQ connection is closed");
        };
        let answer = bounded(owner, within, future);
        settle(answer, within, &self.address, self.secret.as_deref())
    }

    /// The cluster's master brokers (name and address) and the names RocketMQ makes topics of:
    /// the cluster and broker names and each cluster's reply topic.
    fn brokers(&self, until: Instant) -> Result<(Vec<Broker>, HashSet<String>)> {
        let cluster = self.call(until, RouteAdmin::examine_broker_cluster_info)?;
        let mut brokers = Vec::new();
        let mut names = HashSet::new();
        for (name, data) in cluster.broker_addr_table.iter().flatten() {
            names.insert(name.to_string());
            if let Some(address) = data.broker_addrs().get(&mix_all::MASTER_ID) {
                brokers.push(Broker {
                    name: name.to_string(),
                    address: address.to_string(),
                });
            }
        }
        for cluster_name in cluster.cluster_addr_table.iter().flat_map(HashMap::keys) {
            names.insert(cluster_name.to_string());
            names.insert(mix_all::get_reply_topic(cluster_name));
        }
        brokers.sort_by(|a, b| a.name.cmp(&b.name));
        Ok((brokers, names))
    }

    fn topics(
        &self,
        brokers: &[Broker],
        special: &HashSet<String>,
        until: Instant,
    ) -> Result<(Vec<Topic>, bool)> {
        // Each topic's config on each broker that has it.
        let mut held: BTreeMap<String, Held> = BTreeMap::new();
        for broker in brokers {
            let configs = self.call(until, |admin| {
                TopicAdmin::get_all_topic_config(
                    admin,
                    broker.address.as_str().into(),
                    millis(left(until)),
                )
            })?;
            for (name, config) in configs.topic_config_table().into_iter().flatten() {
                let message_type = config
                    .attributes
                    .iter()
                    .find(|(key, _)| key.trim_start_matches(['+', '-']) == "message.type")
                    .map(|(_, value)| value.to_string());
                held.entry(name.to_string()).or_default().push((
                    broker,
                    TopicFacts {
                        perm: config.perm,
                        read_queues: config.read_queue_nums,
                        write_queues: config.write_queue_nums,
                        order: config.order,
                        message_type,
                    },
                ));
            }
        }
        // Past the most, the engine's own go first.
        let mut names: Vec<(bool, String)> = held
            .keys()
            .map(|name| (is_internal(name, special), name.clone()))
            .collect();
        names.sort();
        let cut = names.len() > TOPICS_MOST;
        names.truncate(TOPICS_MOST);
        names.sort_by(|a, b| a.1.cmp(&b.1));

        // Every queue of every topic kept, asked all together.
        let kept: Vec<(bool, String, Held)> = names
            .into_iter()
            .map(|(internal, name)| {
                let on = held.remove(&name).unwrap_or_default();
                (internal, name, on)
            })
            .collect();
        let mut queues = Vec::new();
        let mut owners = Vec::new();
        for (index, (_, name, on)) in kept.iter().enumerate() {
            for (broker, facts) in on {
                for number in 0..facts.read_queues.max(facts.write_queues) {
                    let number = i32::try_from(number).unwrap_or(i32::MAX);
                    queues.push((
                        *broker,
                        MessageQueue::from_parts(name.as_str(), broker.name.as_str(), number),
                    ));
                    owners.push(index);
                }
            }
        }
        let ranges = self.offsets(&queues, until)?;
        let mut partitions: Vec<Vec<Partition>> = vec![Vec::new(); kept.len()];
        // Topics deleted since they were listed: left out, as if listed a moment later.
        let mut gone = vec![false; kept.len()];
        for ((index, (broker, queue)), range) in owners.into_iter().zip(&queues).zip(ranges) {
            let (internal, name, _) = &kept[index];
            let (start, end) = match range {
                Ok(range) => range,
                // A system queue the broker will not say: left out.
                Err(_) if *internal => continue,
                Err(error) if said_code(&error) == Some(TOPIC_NOT_EXIST) => {
                    gone[index] = true;
                    continue;
                }
                Err(error) => return Err(error.context(format!("reading topic {name}"))),
            };
            partitions[index].push(Partition {
                id: queue_id(queue.broker_name(), queue.queue_id()),
                start,
                end,
                leader: broker.address.clone(),
                replicas: String::new(),
            });
        }

        let mut topics = Vec::with_capacity(kept.len());
        for (((internal, name, on), partitions), gone) in kept.into_iter().zip(partitions).zip(gone)
        {
            if gone {
                continue;
            }
            topics.push(Topic {
                facts: topic_facts(&on),
                name,
                internal,
                partitions,
                ..Topic::default()
            });
        }
        Ok((topics, cut))
    }

    fn groups(&self, brokers: &[Broker], until: Instant) -> Result<(Vec<Group>, bool)> {
        // Each group's brokers; RocketMQ's own groups (TOOLS_CONSUMER, CID_RMQ_SYS_*, …) left out.
        let mut held: BTreeMap<String, Vec<&Broker>> = BTreeMap::new();
        for broker in brokers {
            let wrapper = self.call(until, |admin| {
                ConsumerAdmin::get_all_subscription_group(
                    admin,
                    broker.address.as_str().into(),
                    millis(left(until)),
                )
            })?;
            for name in wrapper.subscription_group_table.keys() {
                if !mix_all::is_sys_consumer_group_for_no_cold_read_limit(name) {
                    held.entry(name.to_string()).or_default().push(broker);
                }
            }
        }
        let cut = held.len() > GROUPS_MOST;
        let mut groups = Vec::new();
        for (name, on) in held.into_iter().take(GROUPS_MOST) {
            groups.push(self.group(name, &on, until)?);
        }
        Ok((groups, cut))
    }

    fn group(&self, name: String, on: &[&Broker], until: Instant) -> Result<Group> {
        let mut offsets = Vec::new();
        let mut clients: BTreeMap<String, String> = BTreeMap::new();
        let mut kind = None;
        for broker in on {
            let stats = self.call(until, |admin| {
                ConsumerAdmin::examine_consume_stats(
                    admin,
                    name.as_str().into(),
                    None,
                    None,
                    Some(broker.address.as_str().into()),
                    Some(millis(left(until))),
                )
            })?;
            offsets.extend(stats.offset_table.iter().map(|(queue, offset)| {
                (
                    queue.clone(),
                    offset.get_consumer_offset(),
                    offset.get_broker_offset(),
                )
            }));
            let connection = self.call(until, |admin| {
                MQAdminReadExt::observe_consumer_connection_at(
                    admin,
                    name.as_str().into(),
                    broker.address.as_str().into(),
                )
            });
            let connection = match connection {
                Ok(connection) => connection,
                Err(error) if said_code(&error) == Some(CONSUMER_NOT_ONLINE) => continue,
                Err(error) => return Err(error.context(format!("reading group {name}"))),
            };
            for client in connection.get_connection_set() {
                clients.insert(
                    client.get_client_id().to_string(),
                    client.get_client_addr().to_string(),
                );
            }
            if !connection.get_connection_set().is_empty() && kind.is_none() {
                kind = Some((
                    serde_json::to_value(connection.get_consume_type()).ok(),
                    serde_json::to_value(connection.get_message_model()).ok(),
                ));
            }
        }
        let state = match &kind {
            Some((consume_type, model)) => state_of(
                consume_type.as_ref().and_then(serde_json::Value::as_str),
                model.as_ref().and_then(serde_json::Value::as_str),
            ),
            None => "Empty".to_owned(),
        };
        let holders = self.holders(&name, clients.keys(), until);
        let mut committed: Vec<Committed> = offsets
            .into_iter()
            .map(|(queue, offset, end)| Committed {
                member: holders
                    .get(&(
                        queue.topic().to_string(),
                        queue.broker_name().to_string(),
                        queue.queue_id(),
                    ))
                    .cloned()
                    .unwrap_or_default(),
                topic: queue.topic().to_string(),
                partition: queue_id(queue.broker_name(), queue.queue_id()),
                offset,
                end: Some(end),
            })
            .collect();
        committed.sort_by(|a, b| {
            (a.topic.as_str(), queue_order(&a.partition))
                .cmp(&(b.topic.as_str(), queue_order(&b.partition)))
        });
        Ok(Group {
            name,
            vhost: String::new(),
            state,
            members: clients
                .into_iter()
                .map(|(client, host)| Member { client, host })
                .collect(),
            offsets: committed,
            topics: Vec::new(),
            facts: Vec::new(),
            scope: String::new(),
        })
    }

    /// Which client holds each queue (topic, broker, queue id), as the clients themselves say. A
    /// client that does not answer in time is left out: its queues show no member. (So is the
    /// answer of a Java client 5.3: rocketmq-protocol 1.1 wants `cachedMsgSizeInMib`, Java sends
    /// `cachedMsgSizeInMiB`.)
    fn holders<'a>(
        &self,
        group: &str,
        clients: impl Iterator<Item = &'a String>,
        until: Instant,
    ) -> HashMap<(String, String, i32), String> {
        let mut holders = HashMap::new();
        for client in clients {
            let info = self.within(left(until).min(RUNNING_INFO_WITHIN), async {
                ConsumerAdmin::get_consumer_running_info(
                    &self.admin,
                    group.into(),
                    client.as_str().into(),
                    false,
                    None,
                )
                .await
            });
            let Ok(info) = info else { continue };
            for queue in info.mq_table.keys() {
                holders.insert(
                    (
                        queue.topic().to_string(),
                        queue.broker_name().to_string(),
                        queue.queue_id(),
                    ),
                    client.clone(),
                );
            }
        }
        holders
    }

    /// Each queue's first offset still there and the next to be written, asked
    /// `IN_FLIGHT` at a time; one answer per queue, in order. (Asked queue by queue:
    /// rocketmq-protocol 1.1 cannot read a broker's topic stats, whose answer lacks a
    /// `topicPutTps` the crate requires.)
    fn offsets(
        &self,
        queues: &[(&Broker, MessageQueue)],
        until: Instant,
    ) -> Result<Vec<Result<(i64, i64)>>> {
        let within = left(until);
        let answers = self.within(within, async {
            let asked = stream::iter(queues).map(|(broker, queue)| async move {
                let address = broker.address.as_str();
                let start = OffsetAdmin::min_offset(
                    &self.admin,
                    address.into(),
                    queue.clone(),
                    millis(left(until)),
                );
                let end = OffsetAdmin::max_offset(
                    &self.admin,
                    address.into(),
                    queue.clone(),
                    millis(left(until)),
                );
                futures::try_join!(start, end)
            });
            Ok::<_, ClientError>(asked.buffered(IN_FLIGHT).collect::<Vec<_>>().await)
        })?;
        Ok(answers
            .into_iter()
            .map(|answer| settle(Ok(answer), within, &self.address, self.secret.as_deref()))
            .collect())
    }

    /// The last messages of one queue: pulled from `max - count` (not below the first still
    /// there) up to the end, with no offset committed.
    fn pull(
        &self,
        broker: &Broker,
        queue: &MessageQueue,
        (min, max): (i64, i64),
        count: usize,
        until: Instant,
    ) -> Result<Vec<Message>> {
        let wanted = i64::try_from(count).unwrap_or(i64::MAX);
        let mut offset = max.saturating_sub(wanted).max(min);
        let mut messages = Vec::new();
        while offset < max && messages.len() < count {
            let asked = i32::try_from((max - offset).min(PULL_MOST)).unwrap_or(1);
            let result = self.call(until, |admin| {
                admin.pull_message_from_queue(
                    broker.address.as_str(),
                    queue,
                    "*",
                    offset,
                    asked,
                    millis(left(until)),
                )
            })?;
            if *result.pull_status() != PullStatus::Found {
                break;
            }
            let id = queue_id(queue.broker_name(), queue.queue_id());
            for found in result.msg_found_list().unwrap_or_default() {
                if found.queue_offset() < max && messages.len() < count {
                    messages.push(message_of(&id, found));
                }
            }
            let next = i64::try_from(result.next_begin_offset()).unwrap_or(i64::MAX);
            if next <= offset {
                break;
            }
            offset = next;
        }
        Ok(messages)
    }
}

impl Client for Rocketmq {
    fn read(&mut self, until: Instant) -> Result<Read> {
        let (brokers, special) = self.brokers(until)?;
        let (topics, topics_cut) = self.topics(&brokers, &special, until)?;
        let (groups, groups_cut) = self.groups(&brokers, until)?;
        Ok(Read {
            topics,
            groups,
            cut: topics_cut || groups_cut,
        })
    }

    fn peek(&mut self, peek: &Peek, until: Instant) -> Result<Vec<Message>> {
        let count = peek.count.clamp(1, PEEK_MOST);
        let route = self.call(until, |admin| {
            TopicAdmin::examine_topic_route_info(admin, peek.topic.as_str().into())
        });
        let route = match route {
            Ok(Some(route)) => route,
            Ok(None) => bail!("there is no topic {}", peek.topic),
            Err(error) if said_code(&error) == Some(TOPIC_NOT_EXIST) => {
                bail!("there is no topic {}", peek.topic)
            }
            Err(error) => return Err(error),
        };
        let masters: HashMap<String, String> = route
            .broker_datas
            .iter()
            .filter_map(|data| {
                let address = data.broker_addrs().get(&mix_all::MASTER_ID)?;
                Some((data.broker_name().to_string(), address.to_string()))
            })
            .collect();
        // Each broker's queues, broker by broker and queue by queue.
        let mut queues = Vec::new();
        for data in &route.queue_datas {
            let Some(address) = masters.get(data.broker_name().as_str()) else {
                continue;
            };
            let broker = Broker {
                name: data.broker_name().to_string(),
                address: address.clone(),
            };
            for number in 0..data.read_queue_nums().max(data.write_queue_nums()) {
                let number = i32::try_from(number).unwrap_or(i32::MAX);
                if peek
                    .partition
                    .as_ref()
                    .is_none_or(|wanted| *wanted == queue_id(&broker.name, number))
                {
                    queues.push((broker.clone(), number));
                }
            }
        }
        if let Some(wanted) = &peek.partition
            && queues.is_empty()
        {
            bail!("topic {} has no queue {wanted}", peek.topic);
        }
        queues.sort_by(|a, b| (a.0.name.as_str(), a.1).cmp(&(b.0.name.as_str(), b.1)));
        let queues: Vec<(&Broker, MessageQueue)> = queues
            .iter()
            .map(|(broker, number)| {
                (
                    broker,
                    MessageQueue::from_parts(peek.topic.as_str(), broker.name.as_str(), *number),
                )
            })
            .collect();
        let ranges = self.offsets(&queues, until)?;
        let mut messages = Vec::new();
        for ((broker, queue), range) in queues.iter().zip(ranges) {
            messages.extend(self.pull(broker, queue, range?, count, until)?);
        }
        Ok(messages)
    }
}

impl Drop for Rocketmq {
    fn drop(&mut self) {
        // The admin and the client said goodbye first; the runtime goes after, with `owner`.
        let Some(owner) = self.owner.0.as_ref() else {
            return;
        };
        let admin = &mut self.admin;
        let client_runtime = &self.client_runtime;
        // Nothing to tell anyone if closing takes too long: the process goes on.
        let _ = bounded(owner, SHUTDOWN_WITHIN, async {
            admin.shutdown().await;
            client_runtime.shutdown().await;
        });
    }
}

/// Runs `future` on the client's runtime for at most `within`. The timer is made inside the
/// runtime: tokio's timers need its context.
fn bounded<F: Future>(
    owner: &RuntimeOwner,
    within: Duration,
    future: F,
) -> Result<F::Output, tokio::time::error::Elapsed> {
    owner.block_on(async move { tokio::time::timeout(within, future).await })
}

#[derive(Debug, Clone)]
struct Broker {
    name: String,
    address: String,
}

/// A topic's brokers, each with what its config says of the topic.
type Held<'a> = Vec<(&'a Broker, TopicFacts)>;

/// What one broker's config says of a topic.
struct TopicFacts {
    perm: u32,
    read_queues: u32,
    write_queues: u32,
    order: bool,
    message_type: Option<String>,
}

/// The details' facts of a topic: permission, queue counts (summed over its brokers), type.
fn topic_facts(on: &[(&Broker, TopicFacts)]) -> Vec<(String, String)> {
    let mut facts = Vec::new();
    let perms: BTreeSet<String> = on.iter().map(|(_, facts)| permission(facts.perm)).collect();
    if perms.len() == 1 {
        facts.push(("permission".to_owned(), perms.into_iter().collect()));
    } else {
        let each: Vec<String> = on
            .iter()
            .map(|(broker, facts)| format!("{}: {}", broker.name, permission(facts.perm)))
            .collect();
        facts.push(("permission".to_owned(), each.join("; ")));
    }
    let read: u32 = on.iter().map(|(_, facts)| facts.read_queues).sum();
    let write: u32 = on.iter().map(|(_, facts)| facts.write_queues).sum();
    facts.push(("read queues".to_owned(), read.to_string()));
    facts.push(("write queues".to_owned(), write.to_string()));
    if let Some(kind) = on
        .iter()
        .find_map(|(_, facts)| facts.message_type.clone())
        .filter(|kind| !kind.eq_ignore_ascii_case("UNSPECIFIED"))
    {
        facts.push(("type".to_owned(), kind.to_lowercase()));
    }
    if on.iter().any(|(_, facts)| facts.order) {
        facts.push(("order".to_owned(), "ordered".to_owned()));
    }
    if on.len() > 1 {
        let names: Vec<&str> = on.iter().map(|(broker, _)| broker.name.as_str()).collect();
        facts.push(("brokers".to_owned(), names.join(", ")));
    }
    facts
}

/// `read, write`, `read`, `write` or `none`.
fn permission(perm: u32) -> String {
    match (
        perm & PermName::PERM_READ != 0,
        perm & PermName::PERM_WRITE != 0,
    ) {
        (true, true) => "read, write",
        (true, false) => "read",
        (false, true) => "write",
        (false, false) => "none",
    }
    .to_owned()
}

/// A message as the plugin shows it: keys, tags and user properties, the body cut.
fn message_of(
    partition: &str,
    found: &rocketmq_model::common::message::message_ext::MessageExt,
) -> Message {
    let properties = found.properties();
    let key = properties
        .get(KEYS)
        .map(|keys| kept_bytes(keys.as_bytes()).0)
        .unwrap_or_default();
    let mut headers: Vec<(String, String)> = properties
        .get(TAGS)
        .map(|tags| ("tags".to_owned(), tags.to_string()))
        .into_iter()
        .collect();
    let mut user: Vec<(String, String)> = properties
        .iter()
        .filter(|(name, _)| !STRING_HASH_SET.contains(name.as_str()))
        .map(|(name, value)| (name.to_string(), value.to_string()))
        .collect();
    user.sort();
    headers.extend(user);
    let body = found.body().unwrap_or_default();
    let (value, size) = kept_bytes(&body);
    let time = [found.store_timestamp(), found.born_timestamp()]
        .into_iter()
        .find(|time| *time > 0);
    Message {
        partition: partition.to_owned(),
        offset: found.queue_offset(),
        time,
        key,
        headers,
        value,
        size,
        redelivered: false,
    }
}

/// The name servers as the client takes them: `host:9876;host:9876` (commas taken too).
fn name_servers(address: &str) -> Result<String> {
    let servers: Vec<&str> = address
        .split([';', ','])
        .map(str::trim)
        .filter(|server| !server.is_empty())
        .collect();
    if servers.is_empty() {
        bail!("no name server address: give one as host:9876");
    }
    Ok(servers.join(";"))
}

/// A queue's id as the plugin shows it: `broker-a:3`.
fn queue_id(broker: &str, queue: i32) -> String {
    format!("{broker}:{queue}")
}

/// A queue id's order: by broker, then by queue number (so `:10` comes after `:9`).
fn queue_order(id: &str) -> (&str, i64) {
    match id.rsplit_once(':') {
        Some((broker, queue)) => (broker, queue.parse().unwrap_or(i64::MAX)),
        None => (id, i64::MAX),
    }
}

/// RocketMQ's own topics: the system topics its `TopicValidator` knows (`TBW102`,
/// `SCHEDULE_TOPIC_XXXX`, `RMQ_SYS_*`, `rmq_sys_*`, `OFFSET_MOVED_EVENT`, …), each group's retry
/// and dead letter topics, and the topics named after the cluster and its brokers (`special`).
fn is_internal(topic: &str, special: &HashSet<String>) -> bool {
    TopicValidator::is_system_topic(topic)
        || topic.starts_with(mix_all::RETRY_GROUP_TOPIC_PREFIX)
        || topic.starts_with(mix_all::DLQ_GROUP_TOPIC_PREFIX)
        || topic.starts_with(mix_all::LMQ_PREFIX)
        || topic.starts_with("SCHEDULE_TOPIC_")
        || topic.starts_with("RMQ_SYS_")
        || special.contains(topic)
}

/// A group's state from its online clients' consume type and model (`push, clustering`).
fn state_of(consume_type: Option<&str>, model: Option<&str>) -> String {
    let kind = match consume_type {
        Some("CONSUME_PASSIVELY") => "push",
        Some("CONSUME_ACTIVELY") => "pull",
        Some("CONSUME_POP") => "pop",
        _ => "",
    };
    let model = match model {
        Some("CLUSTERING") => "clustering",
        Some("BROADCASTING") => "broadcasting",
        _ => "",
    };
    match (kind.is_empty(), model.is_empty()) {
        (false, false) => format!("{kind}, {model}"),
        (false, true) => kind.to_owned(),
        (true, false) => model.to_owned(),
        (true, true) => "Online".to_owned(),
    }
}

fn millis(duration: Duration) -> u64 {
    u64::try_from(duration.as_millis()).unwrap_or(u64::MAX)
}

/// The broker's response code of a failed call, when the error carries one.
fn said_code(error: &anyhow::Error) -> Option<i32> {
    error
        .downcast_ref::<Failure>()
        .and_then(|failure| failure.code)
}

/// A call's failure in a person's words, with the broker's code kept for the callers that tell
/// some answers apart (a group with no consumer online).
#[derive(Debug)]
struct Failure {
    code: Option<i32>,
    words: String,
}

impl std::fmt::Display for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.words)
    }
}

impl std::error::Error for Failure {}

/// A call's answer, or why there is none.
fn settle<T>(
    answer: Result<Result<T, ClientError>, tokio::time::error::Elapsed>,
    within: Duration,
    address: &str,
    secret: Option<&str>,
) -> Result<T> {
    match answer {
        Ok(Ok(value)) => Ok(value),
        Ok(Err(error)) => {
            let code = error.broker_response_code();
            let words = wording(code, &error.to_string(), address, secret);
            Err(Failure { code, words }.into())
        }
        Err(_) => Err(Failure {
            code: None,
            words: format!(
                "RocketMQ at {address} did not answer within {} s",
                within.as_secs_f64().round().max(1.0)
            ),
        }
        .into()),
    }
}

/// What the client said, as one line a person reads: never a stack, never the secret key.
fn wording(code: Option<i32>, text: &str, address: &str, secret: Option<&str>) -> String {
    let mut line = text.lines().next().unwrap_or_default().trim().to_owned();
    if let Some(secret) = secret.filter(|secret| !secret.is_empty()) {
        line = line.replace(secret, "***");
    }
    let lower = line.to_lowercase();
    if code == Some(NO_PERMISSION)
        || [
            "signature",
            "accesskey",
            "access key",
            "no permission",
            "denied",
            "authenticat",
            "authoriz",
        ]
        .iter()
        .any(|word| lower.contains(word))
    {
        return format!("RocketMQ did not accept the access key, or it may not do this ({line})");
    }
    if code == Some(TOPIC_NOT_EXIST)
        || lower.contains("route info not found")
        || lower.contains("route not found")
    {
        return format!("RocketMQ has no such topic ({line})");
    }
    if [
        "refused",
        "connect",
        "unreachable",
        "no route to host",
        "dns",
        "resolve",
    ]
    .iter()
    .any(|word| lower.contains(word))
    {
        return format!("no RocketMQ name server or broker answered at {address} ({line})");
    }
    if lower.contains("timeout") || lower.contains("timed out") {
        return format!("RocketMQ at {address} did not answer in time ({line})");
    }
    format!("RocketMQ at {address}: {line}")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn special() -> HashSet<String> {
        ["DefaultCluster", "broker-a", "DefaultCluster_REPLY_TOPIC"]
            .into_iter()
            .map(str::to_owned)
            .collect()
    }

    #[test]
    fn rocketmqs_own_topics_are_internal() {
        for topic in [
            "TBW102",
            "SCHEDULE_TOPIC_XXXX",
            "RMQ_SYS_TRANS_HALF_TOPIC",
            "RMQ_SYS_TRACE_TOPIC",
            "rmq_sys_wheel_timer",
            "OFFSET_MOVED_EVENT",
            "SELF_TEST_TOPIC",
            "BenchmarkTest",
            "TRANS_CHECK_MAX_TIME_TOPIC",
            "%RETRY%billing",
            "%DLQ%billing",
            "DefaultCluster",
            "broker-a",
            "DefaultCluster_REPLY_TOPIC",
        ] {
            assert!(is_internal(topic, &special()), "{topic} should be internal");
        }
    }

    #[test]
    fn a_users_topics_are_not_internal() {
        for topic in ["orders", "payments-eu", "RETRY_orders", "broker-b"] {
            assert!(
                !is_internal(topic, &special()),
                "{topic} should not be internal"
            );
        }
    }

    #[test]
    fn a_queue_id_is_the_broker_name_and_the_queue_number() {
        assert_eq!(queue_id("broker-a", 3), "broker-a:3");
        assert_eq!(queue_order("broker-a:3"), ("broker-a", 3));
    }

    #[test]
    fn queues_sort_by_broker_then_number() {
        let mut ids = vec!["broker-b:0", "broker-a:10", "broker-a:9", "broker-a:0"];
        ids.sort_by(|a, b| queue_order(a).cmp(&queue_order(b)));
        assert_eq!(
            ids,
            ["broker-a:0", "broker-a:9", "broker-a:10", "broker-b:0"]
        );
    }

    #[test]
    fn name_servers_take_semicolons_and_commas() {
        assert_eq!(
            name_servers(" mq1.example:9876, mq2.example:9876;").expect("the call works"),
            "mq1.example:9876;mq2.example:9876"
        );
        assert!(name_servers(" ; ").is_err());
    }

    #[test]
    fn a_groups_state_is_its_consume_type_and_model() {
        assert_eq!(
            state_of(Some("CONSUME_PASSIVELY"), Some("CLUSTERING")),
            "push, clustering"
        );
        assert_eq!(
            state_of(Some("CONSUME_ACTIVELY"), Some("BROADCASTING")),
            "pull, broadcasting"
        );
        assert_eq!(state_of(Some("CONSUME_POP"), None), "pop");
    }

    #[test]
    fn permission_reads_the_perm_bits() {
        assert_eq!(
            permission(PermName::PERM_READ | PermName::PERM_WRITE),
            "read, write"
        );
        assert_eq!(permission(PermName::PERM_READ), "read");
        assert_eq!(permission(0), "none");
    }

    #[test]
    fn a_refused_connection_names_the_address() {
        let words = wording(
            None,
            "connect to 192.0.2.7:9876 failed: Connection refused (os error 111)\n  at stack",
            "192.0.2.7:9876",
            None,
        );
        assert!(words.starts_with("no RocketMQ name server or broker answered at 192.0.2.7:9876"));
        assert!(!words.contains("stack"));
    }

    #[test]
    fn a_refused_key_says_so_without_the_secret() {
        let words = wording(
            Some(NO_PERMISSION),
            "check signature failed for secret s3cr3t-made-up",
            "192.0.2.7:9876",
            Some("s3cr3t-made-up"),
        );
        assert!(words.starts_with("RocketMQ did not accept the access key"));
        assert!(!words.contains("s3cr3t-made-up"));
    }

    #[test]
    fn a_timeout_says_how_long_was_waited() {
        let owner = RuntimeOwner::plan(RuntimeConfig::for_parallelism("ut-queues-test", 1))
            .expect("the plan is valid")
            .build()
            .expect("the runtime starts");
        let answer: Result<Result<(), ClientError>, _> =
            bounded(&owner, Duration::from_millis(1), std::future::pending());
        let error = settle(answer, Duration::from_secs(10), "192.0.2.7:9876", None)
            .expect_err("the call fails");
        assert_eq!(
            error.to_string(),
            "RocketMQ at 192.0.2.7:9876 did not answer within 10 s"
        );
        // What is left of a deadline is a little under whole seconds: said rounded.
        let answer: Result<Result<(), ClientError>, _> =
            bounded(&owner, Duration::from_millis(1), std::future::pending());
        let error = settle(answer, Duration::from_millis(4_990), "192.0.2.7:9876", None)
            .expect_err("the call fails");
        assert_eq!(
            error.to_string(),
            "RocketMQ at 192.0.2.7:9876 did not answer within 5 s"
        );
    }

    /// A target at the name server named by `QUEUES_TEST_ROCKETMQ`.
    fn real_target() -> Option<Target> {
        let address = std::env::var("QUEUES_TEST_ROCKETMQ").ok()?;
        Some(Target {
            engine: super::super::Engine::Rocketmq,
            address,
            user: String::new(),
            password: None,
            tls: Tls::Off,
            mechanism: super::super::Mechanism::None,
            vhost: String::new(),
            creds: String::new(),
        })
    }

    fn soon() -> Instant {
        Instant::now() + Duration::from_secs(30)
    }

    /// The fixture, on apache/rocketmq:5.3.2 (name server and one broker `broker-a` in cluster
    /// `DefaultCluster`, listening on 10911), with the image's `mqadmin` and `tools.sh`:
    /// 1. `mqadmin updateTopic -c DefaultCluster -t orders -r 4 -w 4` and
    ///    `mqadmin updateSubGroup -c DefaultCluster -g billing`.
    /// 2. `tools.sh org.apache.rocketmq.example.benchmark.Producer -t orders -q 200 -w 1 -k true
    ///    -s 64 -l 2 -ri 100000` (messages with keys and two tags).
    /// 3. The benchmark `Consumer -t orders -g billing` for a while, stopped; then the producer
    ///    again with `-q 40`, so `billing` is behind.
    /// 4. The benchmark `Consumer -t orders -g audit` left running (a push consumer online).
    #[test]
    #[ignore = "needs a RocketMQ name server in QUEUES_TEST_ROCKETMQ"]
    fn a_real_cluster_reads_topics_groups_and_the_last_messages() {
        let Some(target) = real_target() else { return };
        let mut client = Rocketmq::connect(&target, soon()).expect("the call works");
        let read = client.read(soon()).expect("the call works");
        assert!(!read.cut);
        let orders = the_topics_are_right(&read);
        let billing = the_groups_are_right(&read, orders);

        // The last 5 of one queue, in order, ending at its end.
        let first = &orders.partitions[0];
        let peek = Peek {
            topic: "orders".to_owned(),
            vhost: String::new(),
            partition: Some(first.id.clone()),
            count: 5,
        };
        let messages = client.peek(&peek, soon()).expect("the call works");
        let offsets: Vec<i64> = messages.iter().map(|message| message.offset).collect();
        assert_eq!(offsets, (first.end - 5..first.end).collect::<Vec<_>>());
        assert!(messages.iter().all(|message| message.partition == first.id
            && !message.key.is_empty()
            && message.time.is_some_and(|time| time > 0)
            && message.size == u64::try_from(message.value.len()).expect("the call works")
            && message.headers.iter().any(|(name, _)| name == "tags")));

        // Every queue's last 3, queue by queue.
        let every = Peek {
            partition: None,
            count: 3,
            ..peek
        };
        let messages = client.peek(&every, soon()).expect("the call works");
        assert_eq!(messages.len(), 12);
        let mut expected = Vec::new();
        for partition in &orders.partitions {
            for offset in partition.end - 3..partition.end {
                expected.push((partition.id.clone(), offset));
            }
        }
        let got: Vec<(String, i64)> = messages
            .iter()
            .map(|message| (message.partition.clone(), message.offset))
            .collect();
        assert_eq!(got, expected);

        // Peeking moved no group.
        let again = client.read(soon()).expect("the call works");
        let billing_again = again
            .groups
            .iter()
            .find(|group| group.name == "billing")
            .expect("the call works");
        assert_eq!(billing_again.offsets, billing.offsets);

        let missing = Peek {
            topic: "no-such-topic-made-up".to_owned(),
            ..every
        };
        let error = client.peek(&missing, soon()).expect_err("the call fails");
        assert_eq!(error.to_string(), "there is no topic no-such-topic-made-up");
    }

    /// `orders` and the system topics of the fixture; gives `orders`.
    fn the_topics_are_right(read: &Read) -> &Topic {
        let orders = read
            .topics
            .iter()
            .find(|topic| topic.name == "orders")
            .expect("the call works");
        assert!(!orders.internal);
        let ids: Vec<&str> = orders
            .partitions
            .iter()
            .map(|partition| partition.id.as_str())
            .collect();
        assert_eq!(
            ids,
            ["broker-a:0", "broker-a:1", "broker-a:2", "broker-a:3"]
        );
        assert!(
            orders
                .partitions
                .iter()
                .all(|partition| partition.start == 0
                    && partition.end > 0
                    && partition.leader.ends_with(":10911"))
        );
        for fact in [
            ("permission", "read, write"),
            ("read queues", "4"),
            ("write queues", "4"),
        ] {
            assert!(
                orders
                    .facts
                    .contains(&(fact.0.to_owned(), fact.1.to_owned())),
                "{:?}",
                orders.facts
            );
        }
        for system in [
            "TBW102",
            "DefaultCluster",
            "broker-a",
            "SCHEDULE_TOPIC_XXXX",
        ] {
            let topic = read.topics.iter().find(|topic| topic.name == system);
            assert!(topic.is_some_and(|topic| topic.internal), "{system}");
        }
        assert!(
            read.topics
                .iter()
                .filter(|topic| topic.name.starts_with('%'))
                .all(|topic| topic.internal)
        );
        assert!(
            !read
                .groups
                .iter()
                .any(|group| group.name == "TOOLS_CONSUMER")
        );
        orders
    }

    /// `billing` (stopped, behind) and `audit` (online) of the fixture; gives `billing`.
    fn the_groups_are_right<'a>(read: &'a Read, orders: &Topic) -> &'a Group {
        let billing = read
            .groups
            .iter()
            .find(|group| group.name == "billing")
            .expect("the call works");
        assert_eq!(billing.state, "Empty");
        assert_eq!(billing.members, Vec::<Member>::new());
        let on_orders: Vec<&Committed> = billing
            .offsets
            .iter()
            .filter(|committed| committed.topic == "orders")
            .collect();
        assert_eq!(on_orders.len(), 4);
        for (committed, partition) in on_orders.iter().zip(&orders.partitions) {
            assert_eq!(committed.partition, partition.id);
            assert_eq!(committed.end, Some(partition.end));
            assert!(committed.offset > 0 && committed.offset <= partition.end);
        }
        let lag: i64 = on_orders
            .iter()
            .map(|committed| committed.end.unwrap_or_default() - committed.offset)
            .sum();
        assert!(lag > 0, "the fixture leaves billing behind");

        let audit = read
            .groups
            .iter()
            .find(|group| group.name == "audit")
            .expect("the call works");
        assert_eq!(audit.state, "push, clustering");
        assert_eq!(audit.members.len(), 1);
        assert!(
            audit
                .members
                .iter()
                .all(|member| member.client.contains('@') && member.host.contains(':'))
        );
        let topics: BTreeSet<&str> = audit
            .offsets
            .iter()
            .map(|committed| committed.topic.as_str())
            .collect();
        assert_eq!(topics, BTreeSet::from(["%RETRY%audit", "orders"]));
        billing
    }

    #[test]
    #[ignore = "needs a RocketMQ name server in QUEUES_TEST_ROCKETMQ"]
    fn a_closed_port_says_no_name_server_answered() {
        let Some(mut target) = real_target() else {
            return;
        };
        let host = target
            .address
            .split(':')
            .next()
            .unwrap_or_default()
            .to_owned();
        target.address = format!("{host}:9");
        let error = Rocketmq::connect(&target, soon())
            .err()
            .expect("the call fails");
        let words = error.to_string();
        assert!(words.contains(&target.address), "{words}");
        assert!(!words.contains('\n'), "{words}");
    }

    #[test]
    fn tls_is_refused_with_a_reason() {
        let target = Target {
            engine: super::super::Engine::Rocketmq,
            address: "192.0.2.7:9876".to_owned(),
            user: String::new(),
            password: None,
            tls: Tls::On,
            mechanism: super::super::Mechanism::None,
            vhost: String::new(),
            creds: String::new(),
        };
        let error = Rocketmq::connect(&target, Instant::now() + Duration::from_secs(1))
            .err()
            .expect("the call works");
        assert!(
            error
                .to_string()
                .contains("TLS to RocketMQ is not supported")
        );
    }
}
