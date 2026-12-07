//! What the probes found, kept in the plugin's folder (`probes.json`): the window's run writes it,
//! the runs for agents read it. By server id, each with the sources it was found at (a probe is a
//! server's only while they share one: an id can pass to another server) and the configuration it
//! was of (a digest: a probe of another configuration is old). A failed probe keeps the last good
//! description.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::client::Description;
use crate::configs::Server;

/// How the last probe went.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum Outcome {
    Ready,
    Failed { reason: String },
    SignIn,
}

/// The last probe of a server.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Probe {
    /// When, in milliseconds.
    pub at: i64,
    /// The configuration it was of ([`crate::configs::Server::fingerprint`]).
    pub fingerprint: String,
    pub outcome: Outcome,
    /// The last description a probe brought back (this one's when it was ready).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub good: Option<Description>,
    /// When that was, in milliseconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub good_at: Option<i64>,
    /// The sources of the server it was of ([`Server::sources`]).
    #[serde(default)]
    pub sources: BTreeSet<String>,
}

pub type Probes = BTreeMap<String, Probe>;

/// The kept probe of `server`: the one under its id, if it was of a server found at one of the
/// same sources (else that id was another server's).
pub fn of<'a>(probes: &'a Probes, server: &Server) -> Option<&'a Probe> {
    probes
        .get(&server.id)
        .filter(|probe| !probe.sources.is_disjoint(&server.sources()))
}

/// Keeps a probe's result over the one before: the last good description stays when this one is
/// not; a probe of another configuration, or of another server, starts afresh.
pub fn keep(
    probes: &mut Probes,
    server: &Server,
    at: i64,
    outcome: Outcome,
    found: Option<Description>,
) {
    let sources = server.sources();
    let fingerprint = server.fingerprint();
    let before = probes
        .remove(&server.id)
        .filter(|before| !before.sources.is_disjoint(&sources));
    let (good, good_at) = match (found, before) {
        (Some(found), _) => (Some(found), Some(at)),
        (None, Some(before)) if before.fingerprint == fingerprint => (before.good, before.good_at),
        (None, _) => (None, None),
    };
    probes.insert(
        server.id.clone(),
        Probe {
            at,
            fingerprint,
            outcome,
            good,
            good_at,
            sources,
        },
    );
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;
    use crate::configs::{Agent, Found, Reach, Style, Trust};

    fn described(name: &str) -> Description {
        Description {
            era: "2025-11-25".into(),
            name: name.into(),
            ..Description::default()
        }
    }

    /// A server `id` found at `place`, started by `command`.
    fn server(id: &str, place: &str, command: &str) -> Server {
        Server {
            id: id.into(),
            name: id.into(),
            finds: vec![Found {
                agent: Agent::ClaudeCode,
                file: PathBuf::from("claude.json"),
                place: place.into(),
                name: id.into(),
                project: None,
                reach: Reach::Stdio {
                    command: command.into(),
                    args: Vec::new(),
                    env: BTreeMap::new(),
                    cwd: None,
                },
                trust: Trust::Yes,
                style: Style::Braces,
                unused: Vec::new(),
            }],
        }
    }

    #[test]
    fn a_failed_probe_keeps_the_last_good_description_of_the_same_configuration() {
        let mut probes = Probes::new();
        let docs = server("docs", "mcpServers.docs", "docs-1");
        keep(
            &mut probes,
            &docs,
            1,
            Outcome::Ready,
            Some(described("docs")),
        );
        let failed = Outcome::Failed {
            reason: "no answer".into(),
        };
        keep(&mut probes, &docs, 2, failed, None);
        let probe = of(&probes, &docs).expect("kept");
        assert_eq!(probe.at, 2);
        assert_eq!(probe.good_at, Some(1));
        assert_eq!(
            probe.good.as_ref().map(|good| good.name.as_str()),
            Some("docs")
        );
        let changed = server("docs", "mcpServers.docs", "docs-2");
        assert!(of(&probes, &changed).is_some(), "the same server, changed");
        keep(&mut probes, &changed, 3, Outcome::SignIn, None);
        assert_eq!(
            probes["docs"].good, None,
            "another configuration: nothing of the old"
        );
    }

    #[test]
    fn an_id_passed_to_another_server_is_not_its_probe() {
        let mut probes = Probes::new();
        let first = server("docs", "mcpServers.docs", "docs-1");
        keep(
            &mut probes,
            &first,
            1,
            Outcome::Ready,
            Some(described("docs")),
        );
        // A server of the same name now comes first: it has the id `docs`. The same digest (the
        // person's own servers all have one in the window's list: their addresses are secrets).
        let other = server("docs", "projects.shop.mcpServers.docs", "docs-1");
        assert_eq!(of(&probes, &other), None);
        keep(&mut probes, &other, 2, Outcome::SignIn, None);
        assert_eq!(probes["docs"].good, None, "nothing of the other server's");
    }

    #[test]
    fn kept_and_read_back_whole() {
        let mut probes = Probes::new();
        keep(
            &mut probes,
            &server("a", "mcpServers.a", "a"),
            5,
            Outcome::Ready,
            Some(described("a")),
        );
        keep(
            &mut probes,
            &server("b", "mcpServers.b", "b"),
            6,
            Outcome::Failed { reason: "x".into() },
            None,
        );
        let text = serde_json::to_string(&probes).expect("JSON");
        let back: Probes = serde_json::from_str(&text).expect("read back");
        assert_eq!(back, probes);
    }
}
