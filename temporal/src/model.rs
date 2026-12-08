//! What the CLI answers, read leniently: every field may be missing or `null` (the arrays of a
//! queue no worker polls are `null`), numbers may be strings (protojson writes int64 so), and a
//! value of another kind reads as missing, so one odd field never loses a read.

use base64::Engine as _;
use serde_json::{Value, json};

/// Text at `pointer`: a string as it is, a number or a bool written out, anything else empty.
pub fn text(value: &Value, pointer: &str) -> String {
    match value.pointer(pointer) {
        Some(Value::String(text)) => text.clone(),
        Some(Value::Number(number)) => number.to_string(),
        Some(Value::Bool(yes)) => yes.to_string(),
        _ => String::new(),
    }
}

/// A whole number at `pointer`: a number, or a string holding one.
pub fn number(value: &Value, pointer: &str) -> Option<u64> {
    match value.pointer(pointer)? {
        Value::Number(number) => number.as_u64().or_else(|| number.as_f64().and_then(whole)),
        Value::String(text) => text.trim().parse().ok(),
        _ => None,
    }
}

/// The whole number a float holds, rounded down; none when negative, not finite or too large.
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
fn whole(float: f64) -> Option<u64> {
    // 1.8e19 is below u64's largest (about 1.84e19): every float under it fits.
    (float.is_finite() && (0.0..1.8e19).contains(&float)).then_some(float as u64)
}

/// A time at `pointer` (RFC 3339, as protojson writes it), in milliseconds.
pub fn time(value: &Value, pointer: &str) -> Option<i64> {
    match value.pointer(pointer)? {
        Value::String(text) => chrono::DateTime::parse_from_rfc3339(text.trim())
            .ok()
            .map(|at| at.timestamp_millis()),
        _ => None,
    }
}

/// A duration in milliseconds, as the CLI writes one: protojson (`"2s"`, `"1.500s"`, from
/// `describe`) or its own (`"3d 0h 2m 10.858s"`, `"250m s"` for 250 ms: Go's units with a space
/// after each letter, from `task-queue describe`); `"0s"` and anything else: none.
pub fn duration(value: &Value, pointer: &str) -> Option<u64> {
    const UNITS: [(&str, f64); 8] = [
        ("ns", 1e-6),
        ("us", 1e-3),
        ("µs", 1e-3),
        ("ms", 1.0),
        ("s", 1_000.0),
        ("m", 60_000.0),
        ("h", 3_600_000.0),
        ("d", 86_400_000.0),
    ];
    let joined: String = text(value, pointer).split_whitespace().collect();
    let mut rest = joined.as_str();
    if rest.is_empty() {
        return None;
    }
    let mut millis = 0.0;
    while !rest.is_empty() {
        let digits = rest
            .find(|c: char| !c.is_ascii_digit() && c != '.')
            .unwrap_or(rest.len());
        let amount: f64 = rest[..digits].parse().ok()?;
        rest = &rest[digits..];
        let (unit, per) = UNITS.iter().find(|(unit, _)| rest.starts_with(unit))?;
        millis += amount * per;
        rest = &rest[unit.len()..];
    }
    whole(millis.round()).filter(|millis| *millis > 0)
}

/// The array at `pointer`; `null`, missing or another kind: empty.
pub fn list<'a>(value: &'a Value, pointer: &str) -> &'a [Value] {
    value
        .pointer(pointer)
        .and_then(Value::as_array)
        .map_or(&[], Vec::as_slice)
}

/// A workflow's status.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Status {
    Running,
    Failed,
    TimedOut,
    Terminated,
    Canceled,
    Completed,
    ContinuedAsNew,
    Unknown,
}

impl Status {
    pub const ALL: [Self; 8] = [
        Self::Running,
        Self::Failed,
        Self::TimedOut,
        Self::Terminated,
        Self::Canceled,
        Self::Completed,
        Self::ContinuedAsNew,
        Self::Unknown,
    ];

    /// `WORKFLOW_EXECUTION_STATUS_TIMED_OUT` (a workflow's), or `TimedOut` (a count's group).
    pub fn of(text: &str) -> Self {
        let word: String = text
            .trim()
            .trim_start_matches("WORKFLOW_EXECUTION_STATUS_")
            .chars()
            .filter(|c| *c != '_')
            .collect::<String>()
            .to_ascii_lowercase();
        match word.as_str() {
            "running" => Self::Running,
            "failed" => Self::Failed,
            "timedout" => Self::TimedOut,
            "terminated" => Self::Terminated,
            "canceled" | "cancelled" => Self::Canceled,
            "completed" => Self::Completed,
            "continuedasnew" => Self::ContinuedAsNew,
            _ => Self::Unknown,
        }
    }

    /// Its name in a visibility query (`ExecutionStatus = 'TimedOut'`).
    pub fn query_name(self) -> &'static str {
        match self {
            Self::Running => "Running",
            Self::Failed => "Failed",
            Self::TimedOut => "TimedOut",
            Self::Terminated => "Terminated",
            Self::Canceled => "Canceled",
            Self::Completed => "Completed",
            Self::ContinuedAsNew => "ContinuedAsNew",
            Self::Unknown => "Unspecified",
        }
    }

    pub fn color(self) -> &'static str {
        match self {
            Self::Running => "blue",
            Self::Failed | Self::TimedOut => "red",
            Self::Terminated | Self::Canceled => "yellow",
            Self::Completed => "green",
            Self::ContinuedAsNew | Self::Unknown => "faint",
        }
    }
}

/// One run of a workflow, as `workflow list` gives it (and `describe`'s `workflowExecutionInfo`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Workflow {
    pub id: String,
    pub run: String,
    pub kind: String,
    pub status: Status,
    pub started: Option<i64>,
    pub closed: Option<i64>,
    pub queue: String,
    pub events: Option<u64>,
    /// The workflow that started it, `id` and run, when a child.
    pub parent: Option<(String, String)>,
}

impl Workflow {
    pub fn read(info: &Value) -> Option<Self> {
        let id = text(info, "/execution/workflowId");
        let run = text(info, "/execution/runId");
        if id.is_empty() || run.is_empty() {
            return None;
        }
        // `workflow list` writes the queue as a string; `describe` too, older servers an object.
        let queue = match info.get("taskQueue") {
            Some(Value::Object(_)) => text(info, "/taskQueue/name"),
            _ => text(info, "/taskQueue"),
        };
        let parent_id = text(info, "/parentExecution/workflowId");
        Some(Self {
            id,
            run,
            kind: text(info, "/type/name"),
            status: Status::of(&text(info, "/status")),
            started: time(info, "/startTime"),
            closed: time(info, "/closeTime"),
            queue,
            events: number(info, "/historyLength"),
            parent: (!parent_id.is_empty())
                .then(|| (parent_id, text(info, "/parentExecution/runId"))),
        })
    }
}

/// `workflow list`'s answer: an array (or nothing when none).
pub fn workflows(answer: &Value) -> Vec<Workflow> {
    answer
        .as_array()
        .map(|all| all.iter().filter_map(Workflow::read).collect())
        .unwrap_or_default()
}

/// `workflow count`'s answer: the whole count, and each status's when grouped.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Counted {
    pub all: u64,
    pub by_status: Vec<(Status, u64)>,
}

pub fn counted(answer: &Value) -> Counted {
    let by_status = list(answer, "/groups")
        .iter()
        .filter_map(|group| {
            let status = list(group, "/groupValues").first()?.as_str()?;
            Some((Status::of(status), number(group, "/count")?))
        })
        .collect();
    Counted {
        all: number(answer, "/count").unwrap_or_default(),
        by_status,
    }
}

impl Counted {
    pub fn of(&self, status: Status) -> u64 {
        self.by_status
            .iter()
            .filter(|(each, _)| *each == status)
            .map(|(_, count)| count)
            .sum()
    }
}

/// An activity scheduled and not closed, as `describe` gives it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pending {
    pub id: String,
    pub kind: String,
    /// `SCHEDULED`, `STARTED`, `CANCEL_REQUESTED`, `PAUSED`.
    pub state: String,
    pub attempt: u64,
    /// None: no limit.
    pub most: Option<u64>,
    pub failure: String,
    pub next_try: Option<i64>,
    pub interval: Option<u64>,
    pub scheduled: Option<i64>,
}

impl Pending {
    pub fn read(activity: &Value) -> Self {
        Self {
            id: text(activity, "/activityId"),
            kind: text(activity, "/activityType/name"),
            state: text(activity, "/state")
                .trim_start_matches("PENDING_ACTIVITY_STATE_")
                .to_owned(),
            attempt: number(activity, "/attempt").unwrap_or(1),
            most: number(activity, "/maximumAttempts")
                .or_else(|| number(activity, "/activityOptions/retryPolicy/maximumAttempts"))
                .filter(|most| *most > 0),
            failure: failure_text(activity.get("lastFailure").unwrap_or(&Value::Null)),
            next_try: time(activity, "/nextAttemptScheduleTime"),
            interval: duration(activity, "/currentRetryInterval"),
            scheduled: time(activity, "/scheduledTime"),
        }
    }
}

/// A failure's messages, outer first (`Activity task failed: card_expired`): its chain of causes.
pub fn failure_text(failure: &Value) -> String {
    let mut said: Vec<String> = Vec::new();
    let mut at = failure;
    for _ in 0..8 {
        let message = text(at, "/message");
        if !message.trim().is_empty() && said.last() != Some(&message) {
            said.push(message);
        }
        match at.get("cause") {
            Some(cause) if cause.is_object() => at = cause,
            _ => break,
        }
    }
    said.join(": ")
}

/// A Temporal payload as the person reads it: JSON shown as JSON, `null` as null, anything a
/// codec encoded (or binary) said so, never decoded by the plugin.
pub fn payload(payload: &Value) -> Value {
    let engine = base64::engine::general_purpose::STANDARD;
    let decoded = |pointer: &str| -> Option<String> {
        let text = text(payload, pointer);
        engine
            .decode(text.trim())
            .ok()
            .and_then(|bytes| String::from_utf8(bytes).ok())
    };
    let encoding = decoded("/metadata/encoding").unwrap_or_default();
    match encoding.as_str() {
        "json/plain" => decoded("/data").map_or(Value::Null, |text| {
            serde_json::from_str(&text).unwrap_or(Value::String(text))
        }),
        "binary/null" => Value::Null,
        "" => json!("(a payload with no encoding)"),
        other => json!(format!("(encoded: {other})")),
    }
}

/// `{payloads: [...]}` as the person reads it: one value, or an array of them.
pub fn payloads(value: &Value) -> Option<Value> {
    let all = list(value, "/payloads");
    match all {
        [] => None,
        [one] => Some(payload(one)),
        many => Some(Value::Array(many.iter().map(payload).collect())),
    }
}

/// What `task-queue describe` says of a queue.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Queue {
    pub workflow_workers: Vec<Poller>,
    pub activity_workers: Vec<Poller>,
    pub backlog: u64,
    /// Milliseconds the oldest waiting task has waited.
    pub backlog_age: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Poller {
    pub identity: String,
    pub last: Option<i64>,
    pub build: String,
}

pub fn queue(answer: &Value) -> Queue {
    let mut queue = Queue::default();
    for poller in list(answer, "/pollers") {
        let one = Poller {
            identity: text(poller, "/identity"),
            last: time(poller, "/lastAccessTime"),
            build: text(poller, "/buildId"),
        };
        if text(poller, "/taskQueueType").eq_ignore_ascii_case("activity") {
            queue.activity_workers.push(one);
        } else {
            queue.workflow_workers.push(one);
        }
    }
    for stat in list(answer, "/stats") {
        queue.backlog += number(stat, "/approximateBacklogCount").unwrap_or_default();
        if let Some(age) = duration(stat, "/approximateBacklogAge") {
            queue.backlog_age = Some(queue.backlog_age.map_or(age, |old| old.max(age)));
        }
    }
    queue
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn odd_values_read_as_missing_and_numbers_from_strings() {
        let value = json!({"a": null, "n": "42", "f": 2.0, "s": 5, "t": "2026-12-08T08:40:10.686942Z",
                           "d": "1.500s", "z": "0s", "arr": null});
        assert_eq!(text(&value, "/a"), "");
        assert_eq!(text(&value, "/s"), "5");
        assert_eq!(number(&value, "/n"), Some(42));
        assert_eq!(number(&value, "/f"), Some(2));
        assert_eq!(number(&value, "/a"), None);
        assert_eq!(time(&value, "/t"), Some(1_796_719_210_686));
        assert_eq!(time(&value, "/n"), None);
        assert_eq!(duration(&value, "/d"), Some(1500));
        assert_eq!(duration(&value, "/z"), None);
        // The CLI's own form (`task-queue describe`): Go's units, a space after each letter.
        let cli = json!({"a": "2m 10.8584963s", "b": "250m s", "c": "3d 0h 2m 10.858s",
                         "d": "1h 0m 0s", "e": "500µs", "f": "2m", "g": "s", "h": "2x", "i": "1.5.5s"});
        assert_eq!(duration(&cli, "/a"), Some(130_858));
        assert_eq!(duration(&cli, "/b"), Some(250));
        assert_eq!(duration(&cli, "/c"), Some(259_330_858));
        assert_eq!(duration(&cli, "/d"), Some(3_600_000));
        assert_eq!(duration(&cli, "/e"), Some(1));
        assert_eq!(duration(&cli, "/f"), Some(120_000));
        for odd in ["/g", "/h", "/i", "/none"] {
            assert_eq!(duration(&cli, odd), None, "{odd}");
        }
        assert_eq!(list(&value, "/arr").len(), 0);
    }

    #[test]
    fn statuses_read_both_ways() {
        assert_eq!(
            Status::of("WORKFLOW_EXECUTION_STATUS_TIMED_OUT"),
            Status::TimedOut
        );
        assert_eq!(Status::of("TimedOut"), Status::TimedOut);
        assert_eq!(
            Status::of("WORKFLOW_EXECUTION_STATUS_CONTINUED_AS_NEW"),
            Status::ContinuedAsNew
        );
        assert_eq!(Status::of("Running"), Status::Running);
        assert_eq!(Status::of("SOMETHING_NEW"), Status::Unknown);
        for status in Status::ALL {
            if status != Status::Unknown {
                assert_eq!(Status::of(status.query_name()), status);
            }
        }
    }

    #[test]
    fn a_count_by_status() {
        let counted = counted(&json!({"count": "6", "groups": [
            {"groupValues": ["Running"], "count": "1"},
            {"groupValues": ["Failed"], "count": "2"},
            {"groupValues": [], "count": "9"},
            {"groupValues": ["Failed"], "count": null}
        ]}));
        assert_eq!(counted.all, 6);
        assert_eq!(counted.of(Status::Running), 1);
        assert_eq!(counted.of(Status::Failed), 2);
        assert_eq!(counted.of(Status::TimedOut), 0);
    }

    #[test]
    fn a_workflow_without_ids_is_left_out() {
        let read = workflows(&json!([
            {"execution": {"workflowId": "order-7", "runId": "r1"}, "type": {"name": "Order"},
             "status": "WORKFLOW_EXECUTION_STATUS_RUNNING", "taskQueue": "orders",
             "historyLength": "12", "startTime": "2026-12-08T08:00:00Z"},
            {"execution": {"workflowId": "half"}},
            {"execution": {"workflowId": "old", "runId": "r2"}, "taskQueue": {"name": "q"},
             "parentExecution": {"workflowId": "p", "runId": "r0"}}
        ]));
        assert_eq!(read.len(), 2);
        assert_eq!(read[0].kind, "Order");
        assert_eq!(read[0].events, Some(12));
        assert_eq!(read[0].status, Status::Running);
        assert_eq!(read[1].queue, "q");
        assert_eq!(read[1].parent, Some(("p".into(), "r0".into())));
        assert_eq!(workflows(&Value::Null).len(), 0);
    }

    #[test]
    fn a_failure_is_its_chain() {
        let failure = json!({"message": "Activity task failed", "cause": {"message": "card_expired",
                             "cause": {"message": "card_expired"}}});
        assert_eq!(failure_text(&failure), "Activity task failed: card_expired");
        assert_eq!(failure_text(&Value::Null), "");
    }

    #[test]
    fn payloads_json_null_and_encoded() {
        let engine = base64::engine::general_purpose::STANDARD;
        let of = |encoding: &str, data: &str| {
            json!({"metadata": {"encoding": engine.encode(encoding)},
                                                       "data": engine.encode(data)})
        };
        assert_eq!(payload(&of("json/plain", r#"{"a":1}"#)), json!({"a": 1}));
        assert_eq!(payload(&of("binary/null", "")), Value::Null);
        assert_eq!(
            payload(&of("binary/encrypted", "xx")),
            json!("(encoded: binary/encrypted)")
        );
        assert_eq!(
            payloads(&json!({"payloads": [of("json/plain", "\"x\"")]})),
            Some(json!("x"))
        );
        assert_eq!(
            payloads(&json!({"payloads": [of("json/plain", "1"), of("json/plain", "2")]})),
            Some(json!([1, 2]))
        );
        assert_eq!(payloads(&json!({})), None);
    }

    #[test]
    fn a_queue_no_one_polls_has_null_pollers() {
        let read = queue(&json!({"pollers": null, "stats": [
            {"taskQueueType": "activity", "approximateBacklogCount": 3, "approximateBacklogAge": "90s"},
            {"taskQueueType": "workflow", "approximateBacklogCount": "2", "approximateBacklogAge": "30s"}
        ]}));
        assert_eq!(
            (read.workflow_workers.len(), read.activity_workers.len()),
            (0, 0)
        );
        assert_eq!(read.backlog, 5);
        assert_eq!(read.backlog_age, Some(90_000));
        let polled = queue(&json!({"pollers": [
            {"taskQueueType": "workflow", "identity": "1@w", "lastAccessTime": "2026-12-08T08:40:11Z"},
            {"taskQueueType": "activity", "identity": "1@w"}
        ]}));
        assert_eq!(polled.workflow_workers.len(), 1);
        assert_eq!(polled.activity_workers.len(), 1);
    }

    #[test]
    fn a_pending_activity() {
        let pending = Pending::read(
            &json!({"activityId": "1", "activityType": {"name": "charge"},
            "state": "PENDING_ACTIVITY_STATE_SCHEDULED", "attempt": 16,
            "lastFailure": {"message": "declined"}, "currentRetryInterval": "2s",
            "nextAttemptScheduleTime": "2026-12-08T08:40:41Z",
            "activityOptions": {"retryPolicy": {"maximumAttempts": 0}}}),
        );
        assert_eq!(pending.state, "SCHEDULED");
        assert_eq!(pending.attempt, 16);
        assert_eq!(pending.most, None, "0 is no limit");
        assert_eq!(pending.failure, "declined");
        assert_eq!(pending.interval, Some(2000));
    }
}
