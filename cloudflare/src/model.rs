//! What cf's answers hold, read into what the views show. Each reader takes what Cloudflare's API
//! reference says the answer has, and leaves out what is not there: an item without its id or
//! name is not one.

use serde_json::Value;

use crate::cli::millis_of;

fn text(value: &Value, key: &str) -> String {
    value
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned()
}

fn texts(value: &Value, key: &str) -> Vec<String> {
    value
        .get(key)
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_owned)
        .collect()
}

fn time(value: &Value, key: &str) -> Option<i64> {
    value.get(key).and_then(Value::as_str).and_then(millis_of)
}

/// The text at `key`, when there is one.
fn needed(value: &Value, key: &str) -> Option<String> {
    value
        .get(key)
        .and_then(Value::as_str)
        .filter(|one| !one.is_empty())
        .map(str::to_owned)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Account {
    pub id: String,
    pub name: String,
    pub created: Option<i64>,
}

pub fn account(value: &Value) -> Option<Account> {
    Some(Account {
        id: needed(value, "id")?,
        name: text(value, "name"),
        created: time(value, "created_on"),
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Zone {
    pub id: String,
    pub name: String,
    /// `initializing`, `pending`, `active` or `moved` (and `deactivated` in older answers).
    pub status: String,
    pub paused: bool,
    /// `full`, `partial`, `secondary` or `internal`.
    pub kind: String,
    pub plan: String,
    pub account: String,
    pub name_servers: Vec<String>,
    pub original_name_servers: Vec<String>,
    pub development_mode: bool,
    pub created: Option<i64>,
    pub changed: Option<i64>,
    pub activated: Option<i64>,
}

impl Zone {
    pub fn active(&self) -> bool {
        self.status == "active" && !self.paused
    }
}

pub fn zone(value: &Value) -> Option<Zone> {
    Some(Zone {
        id: needed(value, "id")?,
        name: needed(value, "name")?,
        status: text(value, "status"),
        paused: value.get("paused").and_then(Value::as_bool) == Some(true),
        kind: text(value, "type"),
        plan: value
            .pointer("/plan/name")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned(),
        account: value
            .pointer("/account/id")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned(),
        name_servers: texts(value, "name_servers"),
        original_name_servers: texts(value, "original_name_servers"),
        // Seconds left of development mode; 0 or less: off.
        development_mode: value
            .get("development_mode")
            .and_then(Value::as_f64)
            .is_some_and(|left| left > 0.0),
        created: time(value, "created_on"),
        changed: time(value, "modified_on"),
        activated: time(value, "activated_on"),
    })
}

#[derive(Debug, Clone, PartialEq)]
pub struct Record {
    pub id: String,
    pub name: String,
    pub kind: String,
    pub content: String,
    pub proxied: bool,
    pub proxiable: bool,
    /// Seconds; 1 is Cloudflare's "auto".
    pub ttl: u64,
    pub priority: Option<u64>,
    pub comment: String,
    pub tags: Vec<String>,
    pub created: Option<i64>,
    pub changed: Option<i64>,
}

impl Record {
    /// A mail record: MX; SPF, a TXT starting `v=spf1` (RFC 7208, 4.5); DMARC and DKIM by the
    /// names they are kept at, `_dmarc.<domain>` (RFC 7489, 6.1) and
    /// `<selector>._domainkey.<domain>` (RFC 6376, 3.6.2.1), as a TXT or a CNAME to one. A DKIM
    /// key need not start `v=DKIM1` (the tag is optional), so its content cannot say it.
    pub fn mail(&self) -> bool {
        match self.kind.as_str() {
            "MX" => true,
            "TXT" | "CNAME" => {
                let name = self.name.to_ascii_lowercase();
                let mut labels = name.split('.');
                let under_dmarc = labels.next() == Some("_dmarc");
                let dkim = labels.any(|label| label == "_domainkey");
                let spf = self.kind == "TXT"
                    && self
                        .content
                        .trim_start_matches('"')
                        .get(..6)
                        .is_some_and(|start| start.eq_ignore_ascii_case("v=spf1"));
                under_dmarc || dkim || spf
            }
            _ => false,
        }
    }
}

pub fn record(value: &Value) -> Option<Record> {
    Some(Record {
        id: needed(value, "id")?,
        name: needed(value, "name")?,
        kind: text(value, "type"),
        content: text(value, "content"),
        proxied: value.get("proxied").and_then(Value::as_bool) == Some(true),
        proxiable: value.get("proxiable").and_then(Value::as_bool) == Some(true),
        ttl: value.get("ttl").and_then(Value::as_u64).unwrap_or(1),
        priority: value.get("priority").and_then(Value::as_u64),
        comment: text(value, "comment"),
        tags: texts(value, "tags"),
        created: time(value, "created_on"),
        changed: time(value, "modified_on"),
    })
}

#[derive(Debug, Clone, PartialEq)]
pub struct Worker {
    pub id: String,
    pub name: String,
    pub created: Option<i64>,
    pub changed: Option<i64>,
    pub deployed: Option<i64>,
    /// Workers Logs on: its logs can be followed.
    pub logs: bool,
    pub workers_dev: bool,
    pub domains: Vec<String>,
    pub tags: Vec<String>,
}

pub fn worker(value: &Value) -> Option<Worker> {
    Some(Worker {
        id: text(value, "id"),
        name: needed(value, "name")?,
        created: time(value, "created_on"),
        changed: time(value, "updated_on"),
        deployed: time(value, "deployed_on"),
        logs: value
            .pointer("/observability/enabled")
            .and_then(Value::as_bool)
            == Some(true)
            && value
                .pointer("/observability/logs/enabled")
                .and_then(Value::as_bool)
                != Some(false),
        workers_dev: value.pointer("/subdomain/enabled").and_then(Value::as_bool) == Some(true),
        domains: value
            .pointer("/references/domains")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|domain| domain.get("hostname").and_then(Value::as_str))
            .map(str::to_owned)
            .collect(),
        tags: texts(value, "tags"),
    })
}

/// A Pages deployment: never its environment variables (they may hold secrets).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Deployment {
    pub id: String,
    pub environment: String,
    pub url: String,
    pub branch: String,
    pub commit: String,
    /// Its last stage: `queued`, `initialize`, `clone_repo`, `build` or `deploy`.
    pub stage: String,
    /// `success`, `idle`, `active`, `failure`, `canceled` or `skipped`.
    pub status: String,
    pub created: Option<i64>,
}

impl Deployment {
    pub fn failed(&self) -> bool {
        self.status == "failure"
    }
}

fn deployment(value: &Value) -> Option<Deployment> {
    Some(Deployment {
        id: needed(value, "id")?,
        environment: text(value, "environment"),
        url: text(value, "url"),
        branch: value
            .pointer("/deployment_trigger/metadata/branch")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned(),
        commit: value
            .pointer("/deployment_trigger/metadata/commit_message")
            .and_then(Value::as_str)
            .map(ut_plugin_kit::text::one_line)
            .unwrap_or_default(),
        stage: value
            .pointer("/latest_stage/name")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned(),
        status: value
            .pointer("/latest_stage/status")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned(),
        created: time(value, "created_on"),
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Project {
    pub name: String,
    pub id: String,
    pub domains: Vec<String>,
    pub subdomain: String,
    pub production_branch: String,
    pub repository: String,
    pub created: Option<i64>,
    pub latest: Option<Deployment>,
    pub production: Option<Deployment>,
}

pub fn project(value: &Value) -> Option<Project> {
    let source = value.pointer("/source/config");
    let repository = match (
        source
            .and_then(|config| config.get("owner"))
            .and_then(Value::as_str),
        source
            .and_then(|config| config.get("repo_name"))
            .and_then(Value::as_str),
    ) {
        (Some(owner), Some(repo)) => format!(
            "{}:{owner}/{repo}",
            value
                .pointer("/source/type")
                .and_then(Value::as_str)
                .unwrap_or("git")
        ),
        _ => String::new(),
    };
    Some(Project {
        name: needed(value, "name")?,
        id: text(value, "id"),
        domains: texts(value, "domains"),
        subdomain: text(value, "subdomain"),
        production_branch: text(value, "production_branch"),
        repository,
        created: time(value, "created_on"),
        latest: value.get("latest_deployment").and_then(deployment),
        production: value.get("canonical_deployment").and_then(deployment),
    })
}

/// A D1 database, a KV namespace or an R2 bucket.
#[derive(Debug, Clone, PartialEq)]
pub struct Store {
    pub kind: StoreKind,
    /// D1's uuid, KV's id, R2's name.
    pub id: String,
    pub name: String,
    pub created: Option<i64>,
    /// D1: its file's bytes.
    pub size: Option<u64>,
    /// D1: its tables.
    pub tables: Option<u64>,
    pub version: String,
    /// R2: its location hint (`weur`…).
    pub location: String,
    pub jurisdiction: String,
    /// R2: its storage class.
    pub class: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StoreKind {
    D1,
    Kv,
    R2,
}

impl StoreKind {
    pub const ALL: [Self; 3] = [Self::D1, Self::Kv, Self::R2];

    pub fn word(self) -> &'static str {
        match self {
            Self::D1 => "D1",
            Self::Kv => "KV",
            Self::R2 => "R2",
        }
    }

    /// The letter of its rows' ids.
    pub fn letter(self) -> &'static str {
        match self {
            Self::D1 => "d",
            Self::Kv => "k",
            Self::R2 => "b",
        }
    }
}

fn store(kind: StoreKind, id: String, name: String) -> Store {
    Store {
        kind,
        id,
        name,
        created: None,
        size: None,
        tables: None,
        version: String::new(),
        location: String::new(),
        jurisdiction: String::new(),
        class: String::new(),
    }
}

pub fn database(value: &Value) -> Option<Store> {
    let name = needed(value, "name")?;
    Some(Store {
        created: time(value, "created_at"),
        size: value.get("file_size").and_then(Value::as_f64).map(|size| {
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            let bytes = size.max(0.0) as u64;
            bytes
        }),
        tables: value.get("num_tables").and_then(Value::as_u64),
        version: text(value, "version"),
        jurisdiction: text(value, "jurisdiction"),
        ..store(StoreKind::D1, needed(value, "uuid")?, name)
    })
}

pub fn namespace(value: &Value) -> Option<Store> {
    Some(Store {
        jurisdiction: text(value, "jurisdiction"),
        ..store(StoreKind::Kv, needed(value, "id")?, needed(value, "title")?)
    })
}

/// The buckets of an answer of `r2 buckets list` (`{"buckets": […]}`).
pub fn buckets(answer: &Value) -> Vec<Store> {
    answer
        .get("buckets")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|value| {
            let name = needed(value, "name")?;
            Some(Store {
                created: time(value, "creation_date"),
                location: text(value, "location"),
                jurisdiction: text(value, "jurisdiction"),
                class: text(value, "storage_class"),
                ..store(StoreKind::R2, name.clone(), name)
            })
        })
        .collect()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Connection {
    pub place: String,
    pub version: String,
    pub opened: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tunnel {
    pub id: String,
    pub name: String,
    /// `inactive`, `degraded`, `healthy` or `down`.
    pub status: String,
    pub connections: Vec<Connection>,
    pub up_since: Option<i64>,
    pub down_since: Option<i64>,
    pub created: Option<i64>,
    /// Its configuration is kept at Cloudflare (`cloudflare`), or by cloudflared (`local`).
    pub config: String,
}

impl Tunnel {
    pub fn trouble(&self) -> bool {
        matches!(self.status.as_str(), "down" | "degraded")
    }
}

/// A cloudflared tunnel; another kind (a WARP connector, an IPsec or GRE tunnel) is `None`. cf 1.2
/// lists cloudflared tunnels only (`/cfd_tunnel`); cf 1.1 listed every kind (`/tunnels`) and
/// took `--tun-types`, which cf 1.2 refuses, so the kind is checked here.
pub fn tunnel(value: &Value) -> Option<Tunnel> {
    if value
        .get("tun_type")
        .and_then(Value::as_str)
        .is_some_and(|kind| kind != "cfd_tunnel")
    {
        return None;
    }
    Some(Tunnel {
        id: needed(value, "id")?,
        name: needed(value, "name")?,
        status: text(value, "status"),
        connections: value
            .get("connections")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .map(|one| Connection {
                place: text(one, "colo_name"),
                version: text(one, "client_version"),
                opened: time(one, "opened_at"),
            })
            .collect(),
        up_since: time(value, "conns_active_at"),
        down_since: time(value, "conns_inactive_at"),
        created: time(value, "created_at"),
        config: text(value, "config_src"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_zone_is_read_as_the_reference_shows_it() {
        let read = zone(
            &json!({"id": "z1", "name": "made-up.example", "status": "active",
            "paused": false, "type": "full", "plan": {"name": "Free Website"},
            "account": {"id": "a1", "name": "x"}, "development_mode": 0,
            "name_servers": ["ada.ns.cloudflare.com"], "created_on": "2024-03-02T10:00:00Z"}),
        )
        .expect("a zone");
        assert!(read.active());
        assert_eq!(read.plan, "Free Website");
        assert_eq!(read.account, "a1");
        assert!(!read.development_mode);
        assert_eq!(zone(&json!({"name": "no id"})), None);
    }

    #[test]
    fn only_cloudflared_tunnels_are_read() {
        let of = |kind: Option<&str>| {
            let mut value = json!({"id": "t1", "name": "home", "status": "healthy"});
            if let Some(kind) = kind {
                value["tun_type"] = json!(kind);
            }
            tunnel(&value).map(|read| read.name)
        };
        assert_eq!(of(Some("cfd_tunnel")).as_deref(), Some("home"));
        // cf 1.2's `/cfd_tunnel` may leave the kind out.
        assert_eq!(of(None).as_deref(), Some("home"));
        // cf 1.1's `/tunnels` lists every kind.
        assert_eq!(of(Some("warp_connector")), None);
        assert_eq!(of(Some("ip_sec")), None);
    }

    #[test]
    fn mail_records_are_mx_and_spf_dmarc_dkim() {
        let at = |name: &str, kind: &str, content: &str| {
            record(&json!({"id": "r", "name": name, "type": kind, "content": content}))
                .expect("a record")
                .mail()
        };
        let of = |kind: &str, content: &str| at("shop.example", kind, content);
        assert!(of("MX", "mail.made-up.example"));
        assert!(of("TXT", "\"v=spf1 include:_spf.made-up.example ~all\""));
        assert!(of("TXT", "V=SPF1 -all"));
        assert!(at("_dmarc.shop.example", "TXT", "v=DMARC1; p=none"));
        // DKIM keys with and without the optional version tag, and one kept by the mail service.
        assert!(at(
            "s1._domainkey.shop.example",
            "TXT",
            "v=DKIM1; k=rsa; p=MIGf"
        ));
        assert!(at("mx._domainkey.shop.example", "TXT", "k=rsa; p=MIGf"));
        assert!(at(
            "Selector1._DomainKey.shop.example",
            "CNAME",
            "selector1-shop._domainkey.made-up.example"
        ));
        assert!(at("_dmarc.shop.example", "CNAME", "dmarc.made-up.example"));
        assert!(!of("TXT", "made-up-site-verification=abc"));
        assert!(!of("CNAME", "v=spf1.made-up.example"));
        assert!(!at("www.shop.example", "CNAME", "shop.example"));
        assert!(!at("_domainkey.shop.example", "TXT", "o=-"));
        assert!(!at("s1._domainkey.shop.example", "A", "192.0.2.1"));
        assert!(!of("A", "192.0.2.1"));
    }

    #[test]
    fn a_worker_s_logs_follow_its_observability() {
        let on = worker(&json!({"name": "w", "observability": {"enabled": true}})).expect("w");
        assert!(on.logs);
        let off = worker(
            &json!({"name": "w", "observability": {"enabled": true, "logs": {"enabled": false}}}),
        )
        .expect("w");
        assert!(!off.logs);
        assert!(!worker(&json!({"name": "w"})).expect("w").logs);
    }

    #[test]
    fn a_project_never_keeps_its_environment() {
        let read = project(&json!({"name": "site", "latest_deployment": {"id": "d1",
            "env_vars": {"SECRET": {"value": "made-up"}},
            "latest_stage": {"name": "deploy", "status": "failure"},
            "deployment_trigger": {"metadata": {"branch": "main", "commit_message": "fix\nmore"}}}}))
        .expect("a project");
        let latest = read.latest.expect("its latest");
        assert!(latest.failed());
        assert_eq!(latest.commit, "fix more");
        assert!(!format!("{latest:?}").contains("made-up"));
    }

    #[test]
    fn buckets_come_inside_their_answer() {
        let read = buckets(&json!({"buckets": [{"name": "b", "location": "weur"}, {"x": 1}]}));
        assert_eq!(read.len(), 1);
        assert_eq!(read[0].id, "b");
        assert_eq!(read[0].location, "weur");
    }
}
