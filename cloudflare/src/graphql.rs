//! The numbers cf has no command for: a zone's traffic and a Worker's invocations of the last 24
//! hours, from Cloudflare's GraphQL Analytics API, with the analytics token the person added (a
//! UnifyTerm secret). Only queries are sent: GraphQL's analytics has nothing that changes.

use std::collections::BTreeMap;
use std::time::Duration;

use anyhow::{Context as _, Result, anyhow, bail};
use serde_json::{Value, json};
use ut_plugin_kit::address::without_user;
use ut_plugin_kit::text::fill;

use crate::words::Words;

/// The test-only argument naming a pretend Cloudflare API: `--pretend-api <base>` (its GraphQL
/// at `<base>/graphql`).
pub const PRETEND: &str = "--pretend-api";
const GRAPHQL_URL: &str = "https://api.cloudflare.com/client/v4/graphql";
const REQUEST_WITHIN: Duration = Duration::from_secs(20);
/// Zones one query asks of (GraphQL's `zoneTag_in` takes a few at a time).
pub const ZONES_A_QUERY: usize = 10;
/// Groups GraphQL gives of a zone at most (its hours × cache states × statuses; some 3,840 for a
/// usual zone). A zone given this many may have had more: its numbers are counted short.
pub const GROUPS_MOST: u32 = 10_000;
/// Cache states of a request served from Cloudflare's cache.
const CACHED: [&str; 4] = ["hit", "stale", "updating", "revalidated"];
const HOUR_MILLIS: i64 = 3_600_000;
/// The most bytes of an answer read (200 zone-hours of groups are well under it).
const ANSWER_MOST: u64 = 32 * 1024 * 1024;

/// No answer from Cloudflare (no network, a timeout), not a refusal.
#[derive(Debug)]
pub struct Unanswered(pub String);

impl std::fmt::Display for Unanswered {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl std::error::Error for Unanswered {}

/// A zone's requests of an hour.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Hour {
    pub at: i64,
    pub requests: f64,
    pub cached: f64,
}

/// A zone's traffic of the last 24 hours.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Traffic {
    pub hours: Vec<Hour>,
    pub requests: f64,
    pub cached: f64,
    pub client_errors: f64,
    pub server_errors: f64,
    /// GraphQL gave [`GROUPS_MOST`] groups: the day may have had more than were counted.
    pub short: bool,
}

impl Traffic {
    pub fn cached_share(&self) -> Option<f64> {
        (self.requests > 0.0).then(|| self.cached / self.requests)
    }

    pub fn server_error_share(&self) -> Option<f64> {
        (self.requests > 0.0).then(|| self.server_errors / self.requests)
    }
}

/// A Worker's invocations of the last 24 hours.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Usage {
    pub requests: f64,
    pub errors: f64,
    /// The median CPU time of an invocation, in microseconds.
    pub cpu_median: Option<f64>,
}

impl Usage {
    pub fn error_share(&self) -> Option<f64> {
        (self.requests > 0.0).then(|| self.errors / self.requests)
    }
}

/// Cloudflare's GraphQL, and how to reach it.
#[derive(Debug, Clone)]
pub struct Analytics {
    words: &'static Words,
    agent: ureq::Agent,
    direct: ureq::Agent,
    url: String,
}

impl Analytics {
    /// Cloudflare's GraphQL through `proxy` when given; a pretend one when the argument
    /// [`PRETEND`] names one.
    pub fn new(proxy: Option<&str>, user_agent: &str, words: &'static Words) -> Result<Self> {
        let config = || {
            ureq::Agent::config_builder()
                .http_status_as_error(false)
                .timeout_global(Some(REQUEST_WITHIN))
                .user_agent(user_agent)
        };
        let mut through = config();
        if let Some(proxy) = proxy {
            through = through
                .proxy(Some(ureq::Proxy::new(proxy).with_context(|| {
                    fill(words.the_proxy, &[("proxy", &without_user(proxy))])
                })?));
        }
        let pretend = std::env::args().skip_while(|one| one != PRETEND).nth(1);
        let url = match pretend {
            Some(base) if !base.trim().is_empty() => {
                format!("{}/graphql", base.trim().trim_end_matches('/'))
            }
            _ => GRAPHQL_URL.to_owned(),
        };
        Ok(Self {
            words,
            agent: through.build().into(),
            direct: config().proxy(None).build().into(),
            url,
        })
    }

    /// GraphQL's `data` for `query`; its errors when it gives no data.
    fn ask(&self, token: &str, query: &str, variables: &Value) -> Result<(Value, Vec<Value>)> {
        let agent = if ut_plugin_kit::address::is_loopback(&self.url) {
            &self.direct
        } else {
            &self.agent
        };
        let mut answer = agent
            .post(&self.url)
            .header("Authorization", &format!("Bearer {token}"))
            .content_type("application/json")
            .send(json!({"query": query, "variables": variables}).to_string())
            .map_err(|error| anyhow!(Unanswered(error.to_string())))?;
        let status = answer.status().as_u16();
        let bytes = answer
            .body_mut()
            .with_config()
            .limit(ANSWER_MOST)
            .read_to_vec()
            .map_err(|error| anyhow!(Unanswered(error.to_string())))?;
        let body: Value = serde_json::from_slice(&bytes).map_err(|_| {
            anyhow!(
                "{}",
                fill(
                    self.words.answer_not_json,
                    &[("status", &status.to_string())]
                )
            )
        })?;
        let errors: Vec<Value> = body
            .get("errors")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let data = body.get("data").cloned().unwrap_or(Value::Null);
        if data.is_null() {
            match errors.first() {
                Some(first) => bail!("{}", said_of(self.words, first)),
                None => bail!(
                    "{}",
                    fill(
                        self.words.answer_no_data,
                        &[("status", &status.to_string())]
                    )
                ),
            }
        }
        Ok((data, errors))
    }

    /// The traffic of `zones` (their ids, at most [`ZONES_A_QUERY`]) over the 24 hours to
    /// `until` (milliseconds): each zone's, or why it has none.
    pub fn traffic(
        &self,
        token: &str,
        zones: &[String],
        until: i64,
    ) -> Result<BTreeMap<String, std::result::Result<Traffic, String>>> {
        const QUERY: &str = "query ($zones: [string!], $since: Time!, $until: Time!) { viewer { zones(filter: {zoneTag_in: $zones}) { zoneTag httpRequestsAdaptiveGroups(limit: GROUPS, filter: {datetime_geq: $since, datetime_lt: $until}) { count dimensions { datetimeHour cacheStatus edgeResponseStatus } } } } }";
        let query = QUERY.replace("GROUPS", &GROUPS_MOST.to_string());
        let (since, until_text) = day_to(until);
        let (data, errors) = self.ask(
            token,
            &query,
            &json!({"zones": zones, "since": since, "until": until_text}),
        )?;
        let mut found: BTreeMap<String, std::result::Result<Traffic, String>> = BTreeMap::new();
        for zone in data
            .pointer("/viewer/zones")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let Some(id) = zone.get("zoneTag").and_then(Value::as_str) else {
                continue;
            };
            let Some(groups) = zone
                .get("httpRequestsAdaptiveGroups")
                .and_then(Value::as_array)
            else {
                continue;
            };
            found.insert(id.to_owned(), Ok(traffic_of(groups, until)));
        }
        // A zone GraphQL gave nothing of: its error (a plan without the dataset, a zone the token
        // may not read), else the first.
        let why = errors.first().map(|error| said_of(self.words, error));
        for zone in zones {
            found.entry(zone.clone()).or_insert_with(|| {
                Err(why
                    .clone()
                    .unwrap_or_else(|| self.words.no_zone_traffic.to_owned()))
            });
        }
        Ok(found)
    }

    /// Each Worker's invocations of `account` over the 24 hours to `until`, by its name.
    pub fn usage(&self, token: &str, account: &str, until: i64) -> Result<BTreeMap<String, Usage>> {
        const QUERY: &str = "query ($account: string!, $since: Time!, $until: Time!) { viewer { accounts(filter: {accountTag: $account}) { workersInvocationsAdaptive(limit: GROUPS, filter: {datetime_geq: $since, datetime_lt: $until}) { sum { requests errors } quantiles { cpuTimeP50 } dimensions { scriptName } } } } }";
        let query = QUERY.replace("GROUPS", &GROUPS_MOST.to_string());
        let (since, until_text) = day_to(until);
        let (data, errors) = self.ask(
            token,
            &query,
            &json!({"account": account, "since": since, "until": until_text}),
        )?;
        let Some(groups) = data
            .pointer("/viewer/accounts/0/workersInvocationsAdaptive")
            .and_then(Value::as_array)
        else {
            bail!(
                "{}",
                errors.first().map_or_else(
                    || self.words.no_worker_data.to_owned(),
                    |error| said_of(self.words, error)
                )
            );
        };
        let mut found: BTreeMap<String, Usage> = BTreeMap::new();
        for group in groups {
            let Some(name) = group
                .pointer("/dimensions/scriptName")
                .and_then(Value::as_str)
            else {
                continue;
            };
            let number = |pointer: &str| group.pointer(pointer).and_then(Value::as_f64);
            let one = found.entry(name.to_owned()).or_default();
            one.requests += number("/sum/requests").unwrap_or(0.0);
            one.errors += number("/sum/errors").unwrap_or(0.0);
            if let Some(cpu) = number("/quantiles/cpuTimeP50") {
                one.cpu_median = Some(one.cpu_median.map_or(cpu, |was| was.max(cpu)));
            }
        }
        Ok(found)
    }

    /// Tries `token`: a query of no zone that GraphQL answers only for a token it takes.
    pub fn try_token(&self, token: &str, zone: Option<&str>) -> Result<()> {
        match zone {
            Some(zone) => {
                let traffic = self.traffic(token, &[zone.to_owned()], now_millis())?;
                match traffic.get(zone) {
                    Some(Err(why)) => bail!("{why}"),
                    _ => Ok(()),
                }
            }
            None => self
                .ask(token, "query { viewer { __typename } }", &json!({}))
                .map(|_| ()),
        }
    }
}

fn now_millis() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

/// The 24 hours to `until`: their start and end, as GraphQL takes a time.
fn day_to(until: i64) -> (String, String) {
    let text = |millis: i64| {
        chrono::DateTime::from_timestamp_millis(millis)
            .map(|time| time.format("%Y-%m-%dT%H:%M:%SZ").to_string())
            .unwrap_or_default()
    };
    (text(until - 24 * HOUR_MILLIS), text(until))
}

/// An error's message (`authz: not authorized`…), as GraphQL gives it.
fn said_of(words: &Words, error: &Value) -> String {
    let message = error
        .get("message")
        .and_then(Value::as_str)
        .unwrap_or(words.error_without_words);
    crate::cli::hide_tokens(&ut_plugin_kit::text::one_line(message))
}

/// A zone's groups added up: each hour's requests and cached requests, and the day's.
fn traffic_of(groups: &[Value], until: i64) -> Traffic {
    let mut hours: BTreeMap<i64, Hour> = BTreeMap::new();
    let mut traffic = Traffic {
        short: groups.len() >= GROUPS_MOST as usize,
        ..Traffic::default()
    };
    for group in groups {
        let count = group.get("count").and_then(Value::as_f64).unwrap_or(0.0);
        let dimensions = group.get("dimensions").unwrap_or(&Value::Null);
        let cached = dimensions
            .get("cacheStatus")
            .and_then(Value::as_str)
            .is_some_and(|status| CACHED.contains(&status));
        let status = dimensions
            .get("edgeResponseStatus")
            .and_then(Value::as_u64)
            .unwrap_or(0);
        traffic.requests += count;
        if cached {
            traffic.cached += count;
        }
        match status {
            400..=499 => traffic.client_errors += count,
            500..=599 => traffic.server_errors += count,
            _ => {}
        }
        let Some(at) = dimensions
            .get("datetimeHour")
            .and_then(Value::as_str)
            .and_then(crate::cli::millis_of)
        else {
            continue;
        };
        let hour = hours.entry(at).or_insert(Hour {
            at,
            requests: 0.0,
            cached: 0.0,
        });
        hour.requests += count;
        if cached {
            hour.cached += count;
        }
    }
    // Every hour of the day, those without requests at 0: the chart shows a quiet hour as one.
    let last = until - until.rem_euclid(HOUR_MILLIS);
    traffic.hours = (0..24)
        .rev()
        .map(|back| {
            let at = last - back * HOUR_MILLIS;
            hours.get(&at).copied().unwrap_or(Hour {
                at,
                requests: 0.0,
                cached: 0.0,
            })
        })
        .collect();
    traffic
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_zone_s_groups_add_up_by_hour_cache_and_status() {
        let until = crate::cli::millis_of("2026-12-12T10:30:00Z").expect("a time");
        let group = |hour: &str, cache: &str, status: u64, count: u64| {
            json!({"count": count, "dimensions": {"datetimeHour": hour, "cacheStatus": cache,
                   "edgeResponseStatus": status}})
        };
        let traffic = traffic_of(
            &[
                group("2026-12-12T10:00:00Z", "hit", 200, 70),
                group("2026-12-12T10:00:00Z", "miss", 200, 20),
                group("2026-12-12T10:00:00Z", "dynamic", 502, 6),
                group("2026-12-12T09:00:00Z", "stale", 404, 4),
            ],
            until,
        );
        assert_eq!(traffic.requests, 100.0);
        assert_eq!(traffic.cached, 74.0);
        assert_eq!(traffic.server_errors, 6.0);
        assert_eq!(traffic.client_errors, 4.0);
        assert_eq!(traffic.cached_share(), Some(0.74));
        assert_eq!(traffic.hours.len(), 24);
        let last = traffic.hours.last().expect("the last hour");
        assert_eq!((last.requests, last.cached), (96.0, 70.0));
        assert_eq!(traffic.hours[22].requests, 4.0);
        assert_eq!(traffic.hours[0].requests, 0.0);
        assert_eq!(Traffic::default().cached_share(), None);
    }

    #[test]
    fn the_day_ends_when_asked() {
        let until = crate::cli::millis_of("2026-12-12T10:30:00Z").expect("a time");
        assert_eq!(
            day_to(until),
            (
                "2026-12-11T10:30:00Z".to_owned(),
                "2026-12-12T10:30:00Z".to_owned()
            )
        );
    }
}
