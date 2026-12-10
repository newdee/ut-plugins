//! What the window's run keeps in the plugin's folder, for itself after a restart and for the runs
//! for agents: each registry's last read (`registry.json`) and each instance's last probe
//! (`probes.json`).

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::grpc::Probe;
use crate::nacos::{Config, Instance, Service, Version};

/// The file of the registries' reads.
pub const REGISTRY_FILE: &str = "registry.json";
/// The file of the probes.
pub const PROBES_FILE: &str = "probes.json";

/// What a read is of: the server, the namespace asked, and as whom. A read is of that only: a
/// registry changed since (in the window or in the settings) is not shown it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReadOf {
    pub address: String,
    pub namespace: String,
    pub username: String,
}

/// One registry as last read: its services from the last good read, and the last failure when
/// the latest read failed.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Kept {
    #[serde(default)]
    pub of: ReadOf,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<Version>,
    #[serde(default)]
    pub services: Vec<Service>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub cut: bool,
    /// When the last good read ended, in milliseconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub read_at: Option<i64>,
    /// Why the latest read failed (none: it went well), in the window's words.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failure: Option<String>,
    /// The configs from the last good list (never their contents).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub configs: Vec<Config>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub configs_cut: bool,
    /// Why the configs could not be read, when the services could.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub configs_failure: Option<String>,
}

/// Every registry's read, by the registry's name.
pub type Snapshot = BTreeMap<String, Kept>;

/// Every probe, by [`key`].
pub type Probes = BTreeMap<String, Probe>;

/// An instance's key: its registry, its service in its group, its address.
pub fn key(registry: &str, service: &Service, instance: &Instance) -> String {
    format!(
        "{registry}\u{1f}{}@@{}\u{1f}{}",
        service.group,
        service.name,
        instance.address()
    )
}

/// The probes of `registry` whose instance is no longer in `services` are dropped; those of
/// other registries stay. Whether any was dropped.
pub fn drop_gone(probes: &mut Probes, registry: &str, services: &[Service]) -> bool {
    let kept: BTreeSet<String> = services
        .iter()
        .flat_map(|service| {
            service
                .instances
                .iter()
                .map(move |instance| key(registry, service, instance))
        })
        .collect();
    let prefix = format!("{registry}\u{1f}");
    let before = probes.len();
    probes.retain(|key, _| !key.starts_with(&prefix) || kept.contains(key));
    probes.len() != before
}

/// Every probe of `registry` dropped (the registry was removed).
pub fn drop_registry(probes: &mut Probes, registry: &str) {
    let prefix = format!("{registry}\u{1f}");
    probes.retain(|key, _| !key.starts_with(&prefix));
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::*;
    use crate::grpc::{Health, Methods};

    fn instance(ip: &str) -> Instance {
        Instance {
            ip: ip.into(),
            port: 9090,
            healthy: true,
            enabled: true,
            weight: 1.0,
            cluster: "DEFAULT".into(),
            metadata: BTreeMap::new(),
        }
    }

    fn probe() -> Probe {
        Probe {
            at: 1,
            address: String::new(),
            tls: false,
            health: Health::Serving,
            methods: Methods::NotAsked,
        }
    }

    #[test]
    fn probes_of_instances_gone_leave_and_other_registries_stay() {
        let service = Service {
            name: "orders".into(),
            group: "G".into(),
            protect: 0.0,
            metadata: BTreeMap::new(),
            instances: vec![instance("10.0.0.1")],
        };
        let gone = Service {
            instances: vec![instance("10.0.0.2")],
            ..service.clone()
        };
        let mut probes = Probes::new();
        probes.insert(key("dev", &service, &service.instances[0]), probe());
        probes.insert(key("dev", &gone, &gone.instances[0]), probe());
        // A registry whose name begins like this one's is another registry.
        probes.insert(key("dev2", &gone, &gone.instances[0]), probe());
        assert!(drop_gone(
            &mut probes,
            "dev",
            std::slice::from_ref(&service)
        ));
        assert_eq!(probes.len(), 2);
        assert!(!drop_gone(
            &mut probes,
            "dev",
            std::slice::from_ref(&service)
        ));
        drop_registry(&mut probes, "dev2");
        assert_eq!(
            probes.keys().cloned().collect::<Vec<_>>(),
            [key("dev", &service, &service.instances[0])]
        );
    }
}
