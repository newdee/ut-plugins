//! What is kept in the plugin's folder: the connections added in the window (never a password:
//! only the name of its UnifyTerm secret), and each group's lag of the last hour for agents.

use serde::{Deserialize, Serialize};

/// The connections added in the window.
pub const ADDED_FILE: &str = "connections.json";
/// The groups' lag as the window's run last read it, for a run for agents.
pub const LAG_FILE: &str = "lag.json";

/// A connection as given in the settings or added in the window.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Connection {
    pub name: String,
    /// kafka, rabbitmq, rocketmq or nats.
    pub engine: String,
    pub address: String,
    #[serde(default)]
    pub user: String,
    /// The UnifyTerm secret holding the password (added in the window).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub password_secret: Option<String>,
    /// The environment variable holding it (named in the settings).
    #[serde(skip)]
    pub password_env: Option<String>,
    /// off, on or insecure.
    #[serde(default)]
    pub tls: String,
    /// Kafka's SASL mechanism: none, PLAIN, SCRAM-SHA-256, SCRAM-SHA-512.
    #[serde(default)]
    pub mechanism: String,
    /// RabbitMQ's virtual host; empty: every one the user sees.
    #[serde(default)]
    pub vhost: String,
    /// NATS: the path of a `.creds` file (the file holds the secret, not this).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub creds: String,
    #[serde(skip)]
    pub from_settings: bool,
}

/// A group's lag as the window's run read it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct GroupLag {
    pub connection: String,
    pub engine: String,
    pub vhost: String,
    pub group: String,
    pub state: String,
    pub members: usize,
    pub topics: Vec<String>,
    pub lag: u64,
    /// rising, falling or flat.
    pub trend: String,
    /// The last hour: `[milliseconds, lag]`, oldest first.
    pub points: Vec<[f64; 2]>,
}

/// What the window's run wrote for agents, and when.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Lags {
    pub at: i64,
    pub groups: Vec<GroupLag>,
    /// Connections whose last read failed, and why.
    #[serde(default)]
    pub failed: Vec<(String, String)>,
}
