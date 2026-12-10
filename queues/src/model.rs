//! What the plugin computes from an engine's read: a topic's backlog, a group's lag, rates from
//! two reads, and whether a lag grows. Pure functions, tested here. Design: `docs/design-queues.md`
//! §2 (backlog, lag) and §4 (filters, trend).

use std::collections::BTreeMap;

use crate::engines::{Group, Read, Topic};

/// A group's lag on one partition: the end minus where the group is; an offset the group never
/// committed (below 0) is not counted.
pub fn partition_lag(end: i64, offset: i64) -> Option<u64> {
    (offset >= 0).then(|| u64::try_from(end.saturating_sub(offset)).unwrap_or(0))
}

/// The ends of every partition of the read, by topic and partition.
pub fn ends(read: &Read) -> BTreeMap<(&str, &str), (i64, i64)> {
    read.topics
        .iter()
        .flat_map(|topic| {
            topic.partitions.iter().map(move |part| {
                (
                    (topic.name.as_str(), part.id.as_str()),
                    (part.start, part.end),
                )
            })
        })
        .collect()
}

/// A group's lag, topic by topic (RabbitMQ: its queue's backlog).
pub fn group_lags(group: &Group, read: &Read) -> BTreeMap<String, u64> {
    let mut lags = BTreeMap::new();
    if group.offsets.is_empty() {
        for name in &group.topics {
            let backlog = read
                .topics
                .iter()
                .find(|topic| topic.name == *name && topic.vhost == group.vhost)
                .and_then(|topic| topic.backlog)
                .unwrap_or(0);
            lags.insert(name.clone(), backlog);
        }
        return lags;
    }
    let ends = ends(read);
    for committed in &group.offsets {
        let end = committed.end.or_else(|| {
            ends.get(&(committed.topic.as_str(), committed.partition.as_str()))
                .map(|(_, end)| *end)
        });
        let lag = end.and_then(|end| partition_lag(end, committed.offset));
        let entry = lags.entry(committed.topic.clone()).or_insert(0);
        *entry = entry.saturating_add(lag.unwrap_or(0));
    }
    lags
}

/// A group's whole lag.
pub fn group_lag(group: &Group, read: &Read) -> u64 {
    group_lags(group, read)
        .values()
        .copied()
        .fold(0, u64::saturating_add)
}

/// The topics a group reads.
pub fn group_topics(group: &Group) -> Vec<String> {
    let mut topics: Vec<String> = group
        .topics
        .iter()
        .cloned()
        .chain(
            group
                .offsets
                .iter()
                .map(|committed| committed.topic.clone()),
        )
        .collect();
    topics.sort();
    topics.dedup();
    topics
}

/// The groups reading a topic.
pub fn readers<'a>(topic: &Topic, read: &'a Read) -> Vec<&'a Group> {
    read.groups
        .iter()
        .filter(|group| group.vhost == topic.vhost && group_topics(group).contains(&topic.name))
        .collect()
}

/// A topic's backlog: what the engine said (RabbitMQ); else, partition by partition, the end
/// minus the slowest group's offset, or minus the start when no group reads it.
pub fn backlog(topic: &Topic, read: &Read) -> u64 {
    if let Some(backlog) = topic.backlog {
        return backlog;
    }
    let readers = readers(topic, read);
    topic
        .partitions
        .iter()
        .map(|part| {
            let slowest = readers
                .iter()
                .flat_map(|group| &group.offsets)
                .filter(|committed| {
                    committed.topic == topic.name
                        && committed.partition == part.id
                        && committed.offset >= 0
                })
                .map(|committed| committed.offset)
                .min();
            u64::try_from(part.end.saturating_sub(slowest.unwrap_or(part.start))).unwrap_or(0)
        })
        .fold(0, u64::saturating_add)
}

/// The largest lag of a group on a topic.
pub fn largest_lag(topic: &Topic, read: &Read) -> Option<u64> {
    readers(topic, read)
        .iter()
        .filter_map(|group| group_lags(group, read).get(&topic.name).copied())
        .max()
}

/// Every message written to a topic so far (Kafka, RocketMQ: the partitions' ends; RabbitMQ: its
/// published counter).
pub fn written(topic: &Topic) -> Option<u64> {
    if topic.partitions.is_empty() {
        return topic.published;
    }
    Some(
        topic
            .partitions
            .iter()
            .map(|part| u64::try_from(part.end).unwrap_or(0))
            .fold(0, u64::saturating_add),
    )
}

/// Every message read from a topic so far (Kafka, RocketMQ: the furthest group's offsets;
/// RabbitMQ: its delivered counter).
pub fn consumed(topic: &Topic, read: &Read) -> Option<u64> {
    if topic.partitions.is_empty() {
        return topic.delivered;
    }
    let readers = readers(topic, read);
    if readers.is_empty() {
        return None;
    }
    Some(
        topic
            .partitions
            .iter()
            .map(|part| {
                readers
                    .iter()
                    .flat_map(|group| &group.offsets)
                    .filter(|committed| {
                        committed.topic == topic.name && committed.partition == part.id
                    })
                    .map(|committed| u64::try_from(committed.offset).unwrap_or(0))
                    .max()
                    .unwrap_or(0)
            })
            .fold(0, u64::saturating_add),
    )
}

/// Messages a second between two counts `seconds` apart; none when either is unknown, the time
/// is not positive, or the count went back (a topic made again).
pub fn rate(before: Option<u64>, now: Option<u64>, seconds: f64) -> Option<f64> {
    let (before, now) = (before?, now?);
    #[allow(clippy::cast_precision_loss)]
    (seconds > 0.0 && now >= before).then(|| (now - before) as f64 / seconds)
}

/// How a lag moves over its last values, oldest first.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Trend {
    Rising,
    Falling,
    Flat,
}

/// Rising: each of the last three steps went up; falling: each went down; else flat. Fewer than
/// four values: flat.
pub fn trend(values: &[f64]) -> Trend {
    let Some(last) = values.get(values.len().saturating_sub(4)..) else {
        return Trend::Flat;
    };
    if last.len() < 4 {
        return Trend::Flat;
    }
    let steps: Vec<f64> = last.windows(2).map(|pair| pair[1] - pair[0]).collect();
    if steps.iter().all(|step| *step > 0.0) {
        Trend::Rising
    } else if steps.iter().all(|step| *step < 0.0) {
        Trend::Falling
    } else {
        Trend::Flat
    }
}

/// Whether a group lags: over the warning, or rising three reads running.
pub fn lagging(lag: u64, trend: Trend, warn: u64) -> bool {
    lag > warn || trend == Trend::Rising
}

/// Whether a group's state is a rebalance.
pub fn rebalancing(state: &str) -> bool {
    state.to_lowercase().contains("rebalanc")
}

/// Whether a group has no member but has committed offsets.
pub fn empty_group(group: &Group) -> bool {
    group.members.is_empty() && !group.offsets.is_empty()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engines::{Committed, Member, Partition};

    fn part(id: &str, start: i64, end: i64) -> Partition {
        Partition {
            id: id.into(),
            start,
            end,
            ..Partition::default()
        }
    }

    fn committed(topic: &str, partition: &str, offset: i64) -> Committed {
        Committed {
            topic: topic.into(),
            partition: partition.into(),
            offset,
            ..Committed::default()
        }
    }

    /// orders: partitions 0 (10..100) and 1 (0..50); billing at 90 and 50, audit at 40 and -1
    /// (never committed on 1); payments: 0..7, read by nobody.
    fn read() -> Read {
        Read {
            topics: vec![
                Topic {
                    name: "orders".into(),
                    partitions: vec![part("0", 10, 100), part("1", 0, 50)],
                    ..Topic::default()
                },
                Topic {
                    name: "payments".into(),
                    partitions: vec![part("0", 0, 7)],
                    ..Topic::default()
                },
            ],
            groups: vec![
                Group {
                    name: "billing".into(),
                    members: vec![Member {
                        client: "billing-1".into(),
                        host: "/10.0.0.5".into(),
                    }],
                    offsets: vec![committed("orders", "0", 90), committed("orders", "1", 50)],
                    ..Group::default()
                },
                Group {
                    name: "audit".into(),
                    offsets: vec![committed("orders", "0", 40), committed("orders", "1", -1)],
                    ..Group::default()
                },
            ],
            cut: false,
        }
    }

    #[test]
    fn lag_is_the_end_minus_the_group_s_offset_and_backlog_follows_the_slowest_group() {
        let read = read();
        assert_eq!(group_lag(&read.groups[0], &read), 10);
        assert_eq!(
            group_lag(&read.groups[1], &read),
            60,
            "a partition never committed is not counted"
        );
        assert_eq!(
            backlog(&read.topics[0], &read),
            60,
            "slowest on 0 is 40; on 1 only billing, at 50: 0"
        );
        assert_eq!(
            backlog(&read.topics[1], &read),
            7,
            "no group: end minus start"
        );
        assert_eq!(largest_lag(&read.topics[0], &read), Some(60));
        assert_eq!(largest_lag(&read.topics[1], &read), None);
        assert!(empty_group(&read.groups[1]) && !empty_group(&read.groups[0]));
    }

    #[test]
    fn a_rabbitmq_group_lags_by_its_queue_s_backlog() {
        let read = Read {
            topics: vec![Topic {
                name: "orders".into(),
                vhost: "shop".into(),
                backlog: Some(12),
                published: Some(100),
                delivered: Some(88),
                ..Topic::default()
            }],
            groups: vec![Group {
                name: "orders".into(),
                vhost: "shop".into(),
                topics: vec!["orders".into()],
                ..Group::default()
            }],
            cut: false,
        };
        assert_eq!(group_lag(&read.groups[0], &read), 12);
        assert_eq!(backlog(&read.topics[0], &read), 12);
        assert_eq!(
            (written(&read.topics[0]), consumed(&read.topics[0], &read)),
            (Some(100), Some(88))
        );
    }

    #[test]
    fn rates_come_from_two_counts_and_a_count_that_went_back_is_none() {
        assert_eq!(rate(Some(100), Some(150), 10.0), Some(5.0));
        assert_eq!(rate(Some(100), Some(90), 10.0), None);
        assert_eq!(rate(None, Some(90), 10.0), None);
        assert_eq!(rate(Some(1), Some(2), 0.0), None);
        let read = read();
        assert_eq!(written(&read.topics[0]), Some(150));
        assert_eq!(consumed(&read.topics[0], &read), Some(90 + 50));
    }

    #[test]
    fn a_trend_rises_or_falls_three_steps_running() {
        assert_eq!(trend(&[1.0, 2.0, 3.0, 4.0]), Trend::Rising);
        assert_eq!(
            trend(&[9.0, 1.0, 2.0, 3.0, 4.0]),
            Trend::Rising,
            "the last four"
        );
        assert_eq!(trend(&[4.0, 3.0, 2.0, 1.0]), Trend::Falling);
        assert_eq!(trend(&[1.0, 2.0, 2.0, 3.0]), Trend::Flat);
        assert_eq!(trend(&[1.0, 2.0, 3.0]), Trend::Flat, "too few");
        assert!(lagging(1001, Trend::Flat, 1000) && lagging(5, Trend::Rising, 1000));
        assert!(!lagging(1000, Trend::Falling, 1000));
        assert!(rebalancing("PreparingRebalance") && !rebalancing("Stable"));
    }
}
