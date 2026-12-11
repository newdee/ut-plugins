//! The errors and warnings grouped: by source, level and the message's shape, the numbers, ids
//! and times in it set aside, so "took 1234 ms" and "took 987 ms" are one group.

use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash as _, Hasher as _};

use ut_logwin::{Hit, Level};

/// The characters of a shape compared.
const SHAPE_MOST: usize = 300;
/// The times a group keeps (its details show them).
pub const TIMES_MOST: usize = 20;

/// Errors and warnings of one shape.
#[derive(Debug, Clone)]
pub struct Group {
    /// Stable while its source, level and shape are.
    pub id: String,
    pub source: String,
    pub level: Option<Level>,
    /// How many came.
    pub count: usize,
    /// When the first and the last came (milliseconds).
    pub first: i64,
    pub last: i64,
    /// The last [`TIMES_MOST`], newest first.
    pub times: Vec<i64>,
    /// The newest of them, whole.
    pub newest: Hit,
}

/// A message's shape: each run of digits (with the dots, colons, dashes and commas between them)
/// a `#`; each word of hex digits and punctuation only, with a digit and at least 8 letters and
/// digits (a GUID, an address, `0x80070005`), a `#`; space made one; cut to [`SHAPE_MOST`].
#[must_use]
pub fn shape(message: &str) -> String {
    let mut shaped = String::new();
    for word in message.split_whitespace() {
        if !shaped.is_empty() {
            shaped.push(' ');
        }
        let looks_like_id = word.chars().any(|c| c.is_ascii_digit())
            && word.chars().filter(char::is_ascii_alphanumeric).count() >= 8
            && word
                .chars()
                .all(|c| c.is_ascii_hexdigit() || "-{}<>:x.()[],;'\"".contains(c));
        if looks_like_id {
            shaped.push('#');
            continue;
        }
        let mut in_number = false;
        let chars: Vec<char> = word.chars().collect();
        for (at, &c) in chars.iter().enumerate() {
            // A dot, colon, dash or comma between two digits is part of the number.
            let joins = in_number
                && ".:-,".contains(c)
                && chars.get(at + 1).is_some_and(char::is_ascii_digit);
            if c.is_ascii_digit() || joins {
                if !in_number {
                    shaped.push('#');
                    in_number = true;
                }
            } else {
                in_number = false;
                shaped.push(c);
            }
        }
        if shaped.chars().count() >= SHAPE_MOST {
            break;
        }
    }
    shaped.chars().take(SHAPE_MOST).collect()
}

/// `troubles` (newest first) grouped, the groups newest first.
#[must_use]
pub fn grouped(troubles: &[Hit]) -> Vec<Group> {
    let mut groups: Vec<Group> = Vec::new();
    let mut at: HashMap<(String, Option<&str>, String), usize> = HashMap::new();
    for hit in troubles {
        let key = (
            hit.source.clone(),
            hit.level.map(Level::name),
            shape(&hit.message),
        );
        if let Some(&index) = at.get(&key) {
            let group = &mut groups[index];
            group.count += 1;
            group.first = group.first.min(hit.time);
            group.last = group.last.max(hit.time);
            if group.times.len() < TIMES_MOST {
                group.times.push(hit.time);
            }
        } else {
            let mut hasher = DefaultHasher::new();
            key.hash(&mut hasher);
            at.insert(key, groups.len());
            groups.push(Group {
                id: format!("{:016x}", hasher.finish()),
                source: hit.source.clone(),
                level: hit.level,
                count: 1,
                first: hit.time,
                last: hit.time,
                times: vec![hit.time],
                newest: hit.clone(),
            });
        }
    }
    groups.sort_by(|a, b| b.last.cmp(&a.last).then_with(|| a.id.cmp(&b.id)));
    groups
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    #[test]
    fn numbers_ids_and_times_are_set_aside() {
        assert_eq!(shape("took 1234 ms"), shape("took 987 ms"));
        assert_eq!(shape("took 1234 ms"), "took # ms");
        assert_eq!(
            shape("session {0a1b2c3d-1111-2222-3333-444455556666} ended at 2026-12-11 10:00:01"),
            "session # ended at # #"
        );
        assert_eq!(shape("pid 42: code 0x80070005"), "pid #: code #");
        assert_eq!(
            shape("flags 0x1f, 1,024 items"),
            "flags #x#f, # items",
            "short: a number"
        );
        assert_eq!(
            shape("Task <60DED161-9328-4729-8AF5-D2444C2BD02E>.1 failed"),
            "Task # failed",
            "an id in angle brackets, as macOS writes a task's"
        );
        assert_ne!(shape("disk full"), shape("disk gone"));
        assert_eq!(shape("a   b\n c"), "a b c");
    }

    #[test]
    fn groups_keep_counts_times_and_the_newest() {
        let hit = |id: &str, time: i64, message: &str| Hit {
            id: id.into(),
            time,
            level: Some(Level::Error),
            source: "app".into(),
            source_field: String::new(),
            message: message.into(),
            origin: String::new(),
            fields: Value::Null,
        };
        let groups = grouped(&[
            hit("3", 30, "took 3 ms"),
            hit("2", 20, "other"),
            hit("1", 10, "took 1 ms"),
        ]);
        assert_eq!(groups.len(), 2);
        assert_eq!(
            (groups[0].count, groups[0].first, groups[0].last),
            (2, 10, 30)
        );
        assert_eq!(groups[0].times, [30, 10]);
        assert_eq!(groups[0].newest.id, "3");
        assert_eq!(groups[1].newest.message, "other");
        assert_eq!(
            grouped(&[hit("9", 1, "took 9 ms")])[0].id,
            groups[0].id,
            "the same id again"
        );
    }
}
