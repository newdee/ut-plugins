//! What the CLI's answers hold, as the plugin keeps it: machines (EC2), alarms (CloudWatch) and
//! functions (Lambda). Read from the JSON with care: a field AWS leaves out is empty here.
//!
//! A function's environment variables are read by name only: their values (often keys and
//! passwords) are dropped as the answer is read, and never kept.

use serde_json::Value;

use crate::cli::millis_of;

fn text(value: &Value, key: &str) -> String {
    value
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned()
}

fn list<'a>(value: &'a Value, key: &str) -> &'a [Value] {
    value
        .get(key)
        .and_then(Value::as_array)
        .map_or(&[][..], Vec::as_slice)
}

/// The two status checks of a running machine: AWS's (system) and the machine's own (instance).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Checks {
    pub system: String,
    pub instance: String,
}

impl Checks {
    /// One failed (`impaired`); `initializing`, `insufficient-data` and `not-applicable` are not.
    pub fn failed(&self) -> bool {
        self.system == "impaired" || self.instance == "impaired"
    }
}

/// One machine.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Machine {
    pub id: String,
    /// Its `Name` tag (empty when it has none).
    pub name: String,
    /// pending, running, stopping, stopped, shutting-down, terminated.
    pub state: String,
    pub kind: String,
    pub private_ip: String,
    pub public_ip: String,
    pub zone: String,
    pub launched: Option<i64>,
    pub vpc: String,
    pub subnet: String,
    pub image: String,
    pub key: String,
    pub role: String,
    pub groups: Vec<String>,
    pub tags: Vec<(String, String)>,
    pub platform: String,
    /// Why it is in its state (`User initiated (2026-…)`).
    pub reason: String,
    pub checks: Option<Checks>,
}

impl Machine {
    /// Its name, else its id.
    pub fn title(&self) -> &str {
        if self.name.is_empty() {
            &self.id
        } else {
            &self.name
        }
    }

    pub fn running(&self) -> bool {
        self.state == "running"
    }

    pub fn stopped(&self) -> bool {
        self.state == "stopped"
    }
}

/// The machines of `describe-instances`.
pub fn machines(answer: &Value) -> Vec<Machine> {
    list(answer, "Reservations")
        .iter()
        .flat_map(|reservation| list(reservation, "Instances"))
        .map(|one| {
            let tags: Vec<(String, String)> = list(one, "Tags")
                .iter()
                .map(|tag| (text(tag, "Key"), text(tag, "Value")))
                .collect();
            Machine {
                id: text(one, "InstanceId"),
                name: tags
                    .iter()
                    .find(|(key, _)| key == "Name")
                    .map(|(_, value)| value.clone())
                    .unwrap_or_default(),
                state: one["State"]["Name"].as_str().unwrap_or_default().to_owned(),
                kind: text(one, "InstanceType"),
                private_ip: text(one, "PrivateIpAddress"),
                public_ip: text(one, "PublicIpAddress"),
                zone: one["Placement"]["AvailabilityZone"]
                    .as_str()
                    .unwrap_or_default()
                    .to_owned(),
                launched: one
                    .get("LaunchTime")
                    .and_then(Value::as_str)
                    .and_then(millis_of),
                vpc: text(one, "VpcId"),
                subnet: text(one, "SubnetId"),
                image: text(one, "ImageId"),
                key: text(one, "KeyName"),
                role: one["IamInstanceProfile"]["Arn"]
                    .as_str()
                    .unwrap_or_default()
                    .to_owned(),
                groups: list(one, "SecurityGroups")
                    .iter()
                    .map(|group| text(group, "GroupName"))
                    .collect(),
                tags,
                platform: text(one, "PlatformDetails"),
                reason: text(one, "StateTransitionReason"),
                checks: None,
            }
        })
        .filter(|machine| !machine.id.is_empty())
        .collect()
}

/// The status checks of `describe-instance-status`, by machine id.
pub fn checks(answer: &Value) -> Vec<(String, Checks)> {
    list(answer, "InstanceStatuses")
        .iter()
        .map(|one| {
            (
                text(one, "InstanceId"),
                Checks {
                    system: one["SystemStatus"]["Status"]
                        .as_str()
                        .unwrap_or_default()
                        .to_owned(),
                    instance: one["InstanceStatus"]["Status"]
                        .as_str()
                        .unwrap_or_default()
                        .to_owned(),
                },
            )
        })
        .collect()
}

/// One alarm.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Alarm {
    pub name: String,
    /// ALARM, `INSUFFICIENT_DATA`, OK.
    pub state: String,
    pub since: Option<i64>,
    pub reason: String,
    pub description: String,
    pub namespace: String,
    pub metric: String,
    pub dimensions: Vec<(String, String)>,
    pub statistic: String,
    pub threshold: Option<f64>,
    pub comparison: String,
    pub period: Option<i64>,
    pub evaluations: Option<i64>,
    pub actions_enabled: bool,
    pub actions: Vec<String>,
    /// A composite alarm's rule (empty for a metric alarm).
    pub rule: String,
}

impl Alarm {
    pub fn ringing(&self) -> bool {
        self.state == "ALARM"
    }

    pub fn no_data(&self) -> bool {
        self.state == "INSUFFICIENT_DATA"
    }

    /// What it watches, on one line: `AWS/EC2 CPUUtilization`, or a composite's rule.
    pub fn watches(&self) -> String {
        if !self.rule.is_empty() {
            return self.rule.clone();
        }
        [self.namespace.as_str(), self.metric.as_str()]
            .into_iter()
            .filter(|part| !part.is_empty())
            .collect::<Vec<_>>()
            .join(" ")
    }

    /// Its dimensions, on one line: `InstanceId=i-0a1b…`.
    pub fn resource(&self) -> String {
        self.dimensions
            .iter()
            .map(|(name, value)| format!("{name}={value}"))
            .collect::<Vec<_>>()
            .join(", ")
    }

    /// Whether it watches `machine` (a dimension `InstanceId` of it).
    pub fn of_machine(&self, machine: &str) -> bool {
        self.dimensions
            .iter()
            .any(|(name, value)| name == "InstanceId" && value == machine)
    }
}

/// The alarms of `describe-alarms` (metric and composite): ringing first, then those without
/// data, then the rest, each in AWS's order (by name).
pub fn alarms(answer: &Value) -> Vec<Alarm> {
    let metric = list(answer, "MetricAlarms").iter().map(|one| Alarm {
        dimensions: list(one, "Dimensions")
            .iter()
            .map(|dimension| (text(dimension, "Name"), text(dimension, "Value")))
            .collect(),
        namespace: text(one, "Namespace"),
        metric: text(one, "MetricName"),
        statistic: if one.get("Statistic").is_some() {
            text(one, "Statistic")
        } else {
            text(one, "ExtendedStatistic")
        },
        threshold: one.get("Threshold").and_then(Value::as_f64),
        comparison: text(one, "ComparisonOperator"),
        period: one.get("Period").and_then(Value::as_i64),
        evaluations: one.get("EvaluationPeriods").and_then(Value::as_i64),
        ..common(one)
    });
    let composite = list(answer, "CompositeAlarms").iter().map(|one| Alarm {
        rule: text(one, "AlarmRule"),
        ..common(one)
    });
    let mut alarms: Vec<Alarm> = metric
        .chain(composite)
        .filter(|alarm| !alarm.name.is_empty())
        .collect();
    alarms.sort_by_key(|alarm| (!alarm.ringing(), !alarm.no_data()));
    alarms
}

fn common(one: &Value) -> Alarm {
    Alarm {
        name: text(one, "AlarmName"),
        state: text(one, "StateValue"),
        since: one
            .get("StateUpdatedTimestamp")
            .and_then(Value::as_str)
            .and_then(millis_of),
        reason: text(one, "StateReason"),
        description: text(one, "AlarmDescription"),
        actions_enabled: one
            .get("ActionsEnabled")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        actions: ["AlarmActions", "OKActions", "InsufficientDataActions"]
            .iter()
            .flat_map(|key| list(one, key))
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect(),
        ..Alarm::default()
    }
}

/// One state change of an alarm (`describe-alarm-history`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Change {
    pub at: Option<i64>,
    pub summary: String,
}

pub fn history(answer: &Value) -> Vec<Change> {
    list(answer, "AlarmHistoryItems")
        .iter()
        .map(|one| Change {
            at: one
                .get("Timestamp")
                .and_then(Value::as_str)
                .and_then(millis_of),
            summary: text(one, "HistorySummary"),
        })
        .collect()
}

/// One function, with its last day's invocations and errors when read.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Function {
    pub name: String,
    pub runtime: String,
    pub handler: String,
    pub role: String,
    pub memory: Option<i64>,
    pub timeout: Option<i64>,
    pub code_size: Option<u64>,
    pub changed: Option<i64>,
    pub description: String,
    pub package: String,
    pub architectures: Vec<String>,
    /// The names of its environment variables (their values are never read).
    pub env_names: Vec<String>,
    pub layers: Vec<String>,
    pub invocations: Option<f64>,
    pub errors: Option<f64>,
}

impl Function {
    pub fn failing(&self) -> bool {
        self.errors.is_some_and(|errors| errors > 0.0)
    }

    /// Errors per invocation, when it was invoked.
    pub fn error_rate(&self) -> Option<f64> {
        match (self.errors, self.invocations) {
            (Some(errors), Some(invocations)) if invocations > 0.0 => {
                Some((errors / invocations).min(1.0))
            }
            _ => None,
        }
    }
}

/// The functions of `list-functions`.
pub fn functions(answer: &Value) -> Vec<Function> {
    list(answer, "Functions")
        .iter()
        .map(|one| {
            // Names only: the values go no further than this line.
            let mut env_names: Vec<String> = one["Environment"]["Variables"]
                .as_object()
                .map(|variables| variables.keys().cloned().collect())
                .unwrap_or_default();
            env_names.sort();
            Function {
                name: text(one, "FunctionName"),
                runtime: text(one, "Runtime"),
                handler: text(one, "Handler"),
                role: text(one, "Role"),
                memory: one.get("MemorySize").and_then(Value::as_i64),
                timeout: one.get("Timeout").and_then(Value::as_i64),
                code_size: one.get("CodeSize").and_then(Value::as_u64),
                changed: one
                    .get("LastModified")
                    .and_then(Value::as_str)
                    .and_then(millis_of),
                description: text(one, "Description"),
                package: text(one, "PackageType"),
                architectures: list(one, "Architectures")
                    .iter()
                    .filter_map(Value::as_str)
                    .map(str::to_owned)
                    .collect(),
                env_names,
                layers: list(one, "Layers")
                    .iter()
                    .map(|layer| text(layer, "Arn"))
                    .collect(),
                invocations: None,
                errors: None,
            }
        })
        .filter(|function| !function.name.is_empty())
        .collect()
}

/// The sums of `get-metric-data`, by query id: each query's values added up (none when it has
/// no value).
pub fn sums(answer: &Value) -> Vec<(String, f64)> {
    list(answer, "MetricDataResults")
        .iter()
        .filter_map(|one| {
            let values: Vec<f64> = list(one, "Values")
                .iter()
                .filter_map(Value::as_f64)
                .collect();
            (!values.is_empty()).then(|| (text(one, "Id"), values.iter().sum()))
        })
        .collect()
}

/// The points of query `id` of `get-metric-data`, oldest first: `[time, value]`.
pub fn points(answer: &Value, id: &str) -> Vec<[f64; 2]> {
    let Some(one) = list(answer, "MetricDataResults")
        .iter()
        .find(|one| one.get("Id").and_then(Value::as_str) == Some(id))
    else {
        return Vec::new();
    };
    #[allow(clippy::cast_precision_loss)]
    let mut points: Vec<[f64; 2]> = list(one, "Timestamps")
        .iter()
        .zip(list(one, "Values"))
        .filter_map(|(time, value)| {
            Some([time.as_str().and_then(millis_of)? as f64, value.as_f64()?])
        })
        .collect();
    points.sort_by(|a, b| a[0].total_cmp(&b[0]));
    points
}

/// Lambda's runtimes past their deprecation, with its date (`None`: years ago). From AWS's
/// "Lambda runtimes" page (checked 2026-12-11); a runtime whose date is still to come is old
/// only from that day.
const OLD_RUNTIMES: &[(&str, Option<&str>)] = &[
    ("nodejs", None),
    ("nodejs4.3", None),
    ("nodejs6.10", None),
    ("nodejs8.10", None),
    ("nodejs10.x", None),
    ("nodejs12.x", None),
    ("nodejs14.x", None),
    ("nodejs16.x", Some("2024-06-12")),
    ("nodejs18.x", Some("2025-09-01")),
    ("nodejs20.x", Some("2026-04-30")),
    ("python2.7", None),
    ("python3.6", None),
    ("python3.7", None),
    ("python3.8", Some("2024-10-14")),
    ("python3.9", Some("2025-12-15")),
    ("python3.10", Some("2026-10-31")),
    ("ruby2.5", None),
    ("ruby2.7", None),
    ("ruby3.2", Some("2026-03-31")),
    ("ruby3.3", Some("2027-03-31")),
    ("java8", Some("2024-01-08")),
    ("java8.al2", Some("2027-06-30")),
    ("go1.x", Some("2024-01-08")),
    ("provided", Some("2024-01-08")),
    ("dotnetcore1.0", None),
    ("dotnetcore2.0", None),
    ("dotnetcore2.1", None),
    ("dotnetcore3.1", None),
    ("dotnet5.0", None),
    ("dotnet6", Some("2024-12-20")),
    ("dotnet7", Some("2024-05-14")),
    ("dotnet8", Some("2026-11-10")),
];

/// When a runtime was deprecated.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Deprecated {
    /// Years ago.
    LongAgo,
    /// On that day (`YYYY-MM-DD`).
    On(&'static str),
}

/// When `runtime` was deprecated, if it was by `today` (`YYYY-MM-DD`).
pub fn deprecated(runtime: &str, today: &str) -> Option<Deprecated> {
    OLD_RUNTIMES
        .iter()
        .find(|(name, _)| *name == runtime)
        .and_then(|(_, date)| match date {
            None => Some(Deprecated::LongAgo),
            Some(date) if *date <= today => Some(Deprecated::On(date)),
            Some(_) => None,
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn machines_with_their_names_states_and_checks() {
        let answer = json!({"Reservations": [{"Instances": [
            {"InstanceId": "i-1", "State": {"Name": "running"}, "InstanceType": "t3.micro",
             "Tags": [{"Key": "team", "Value": "web"}, {"Key": "Name", "Value": "api"}],
             "Placement": {"AvailabilityZone": "eu-west-1a"}, "LaunchTime": "2026-12-10T18:54:48+00:00",
             "IamInstanceProfile": {"Arn": "arn:aws:iam::123456789012:instance-profile/web"},
             "SecurityGroups": [{"GroupName": "default", "GroupId": "sg-1"}]},
            {"InstanceId": "i-2", "State": {"Name": "stopped"}},
            {"State": {"Name": "running"}}
        ]}]});
        let found = machines(&answer);
        assert_eq!(found.len(), 2, "one without an id is left out");
        assert_eq!(found[0].title(), "api");
        assert_eq!(
            found[0].role,
            "arn:aws:iam::123456789012:instance-profile/web"
        );
        assert_eq!(found[0].groups, ["default"]);
        assert!(found[0].launched.is_some());
        assert_eq!(found[1].title(), "i-2");
        assert!(found[1].stopped());
        assert_eq!(machines(&json!(null)), Vec::new());
        let checks = checks(&json!({"InstanceStatuses": [{"InstanceId": "i-1",
            "SystemStatus": {"Status": "ok"}, "InstanceStatus": {"Status": "impaired"}}]}));
        assert!(checks[0].1.failed());
    }

    #[test]
    fn function_values_of_environment_variables_are_never_kept() {
        let answer = json!({"Functions": [{"FunctionName": "orders", "Runtime": "python3.12",
            "Environment": {"Variables": {"STAGE": "test", "DB_PASSWORD": "made-up-secret"}},
            "LastModified": "2026-12-10T18:55:19.367+0000", "MemorySize": 256}]});
        let found = functions(&answer);
        assert_eq!(found[0].env_names, ["DB_PASSWORD", "STAGE"]);
        assert!(!format!("{found:?}").contains("made-up-secret"));
        assert!(found[0].changed.is_some());
        let mut function = found[0].clone();
        assert_eq!(function.error_rate(), None);
        function.invocations = Some(40.0);
        function.errors = Some(3.0);
        assert!(function.failing());
        assert_eq!(function.error_rate(), Some(0.075));
    }

    #[test]
    fn alarms_metric_and_composite() {
        let answer = json!({"MetricAlarms": [{"AlarmName": "cpu", "StateValue": "ALARM",
            "Namespace": "AWS/EC2", "MetricName": "CPUUtilization",
            "Dimensions": [{"Name": "InstanceId", "Value": "i-1"}], "Threshold": 80.0,
            "AlarmActions": ["arn:aws:sns:eu-west-1:123456789012:ops"]}],
            "CompositeAlarms": [{"AlarmName": "all", "StateValue": "OK", "AlarmRule": "ALARM(cpu)"}]});
        let found = alarms(&answer);
        assert_eq!(found.len(), 2);
        assert!(found[0].ringing());
        assert!(found[0].of_machine("i-1"));
        assert_eq!(found[0].watches(), "AWS/EC2 CPUUtilization");
        assert_eq!(found[0].resource(), "InstanceId=i-1");
        assert_eq!(found[1].watches(), "ALARM(cpu)");

        // Ringing first, then without data, the rest after; each in AWS's order.
        let answer = json!({"MetricAlarms": [
            {"AlarmName": "a", "StateValue": "OK"},
            {"AlarmName": "b", "StateValue": "INSUFFICIENT_DATA"},
            {"AlarmName": "c", "StateValue": "ALARM"},
            {"AlarmName": "d", "StateValue": "OK"},
            {"AlarmName": "e", "StateValue": "ALARM"}]});
        let names: Vec<String> = alarms(&answer).into_iter().map(|one| one.name).collect();
        assert_eq!(names, ["c", "e", "b", "a", "d"]);
    }

    #[test]
    fn metric_sums_and_points() {
        let answer = json!({"MetricDataResults": [
            {"Id": "e0", "Timestamps": ["2026-12-10T19:00:00+00:00", "2026-12-10T18:55:00+00:00"],
             "Values": [2.0, 1.0]},
            {"Id": "n0", "Timestamps": [], "Values": []}
        ]});
        assert_eq!(sums(&answer), [("e0".to_owned(), 3.0)]);
        let points = points(&answer, "e0");
        assert_eq!(points.len(), 2);
        assert!(points[0][0] < points[1][0], "oldest first");
        assert_eq!(super::points(&answer, "x"), Vec::<[f64; 2]>::new());
    }

    #[test]
    fn runtimes_are_old_from_their_day() {
        assert_eq!(
            deprecated("python3.9", "2026-12-11"),
            Some(Deprecated::On("2025-12-15"))
        );
        assert_eq!(
            deprecated("nodejs12.x", "2026-12-11"),
            Some(Deprecated::LongAgo)
        );
        assert_eq!(deprecated("ruby3.3", "2026-12-11"), None, "not yet");
        assert_eq!(
            deprecated("ruby3.3", "2027-03-31"),
            Some(Deprecated::On("2027-03-31"))
        );
        assert_eq!(deprecated("python3.13", "2026-12-11"), None);
    }
}
