//! A connection: one cluster or one Loki, with its account. Those the settings name, and those
//! added in the window (kept in the plugin's folder, a secret's name and never its value).

use serde::{Deserialize, Serialize};
use serde_json::Value;
use ut_plugin_kit::text::{fill, one_line};

use crate::words::Words;

/// Where the connections added in the window are kept.
pub const ADDED_FILE: &str = "connections.json";
/// What parts of a row's id are put between: no name has it.
pub const SEP: char = '\u{1f}';

/// Which server the plugin speaks to: what a connection's form asks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// Elasticsearch and OpenSearch: an API key, a time field.
    Elasticsearch,
    /// Loki: a tenant.
    Loki,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Connection {
    pub name: String,
    pub address: String,
    pub user: String,
    /// The name of the secret UnifyTerm keeps the password in.
    pub password_secret: Option<String>,
    /// The environment variable the settings name for the password.
    #[serde(skip)]
    pub password_env: Option<String>,
    pub api_key_secret: Option<String>,
    #[serde(skip)]
    pub api_key_env: Option<String>,
    pub tenant: String,
    /// `on` or `insecure`.
    pub tls: String,
    pub time_field: String,
    /// The Kibana, Dashboards or Grafana address `T` opens.
    pub ui: String,
    #[serde(skip)]
    pub from_settings: bool,
}

impl Connection {
    /// A server's own certificate is taken.
    #[must_use]
    pub fn insecure(&self) -> bool {
        self.tls == "insecure"
    }

    /// The field Elasticsearch's hits are timed by.
    #[must_use]
    pub fn time_field(&self) -> &str {
        if self.time_field.is_empty() {
            "@timestamp"
        } else {
            &self.time_field
        }
    }
}

/// A connection with its words as the plugin keeps them: trimmed, on one line, TLS in lower case
/// (`on` when not said).
#[must_use]
pub fn normalized(mut connection: Connection) -> Connection {
    let clean = |text: &mut String| one_line(text).trim().clone_into(text);
    for text in [
        &mut connection.name,
        &mut connection.address,
        &mut connection.user,
        &mut connection.tenant,
        &mut connection.time_field,
        &mut connection.ui,
    ] {
        clean(text);
    }
    connection.tls = connection.tls.trim().to_lowercase();
    if connection.tls.is_empty() {
        "on".clone_into(&mut connection.tls);
    }
    connection
}

fn web(address: &str) -> bool {
    let lower = address.to_ascii_lowercase();
    ["http://", "https://"].iter().any(|scheme| {
        lower
            .strip_prefix(scheme)
            .is_some_and(|rest| !rest.trim_matches('/').is_empty())
    })
}

/// A connection as given: a name, a web address, TLS on or insecure, a web address to open.
pub fn check(connection: &Connection, words: &Words) -> anyhow::Result<()> {
    if connection.name.is_empty() || connection.name.contains(SEP) {
        anyhow::bail!("{}", words.name_needed);
    }
    if !web(&connection.address) {
        anyhow::bail!("{}", words.not_an_address);
    }
    if !["on", "insecure"].contains(&connection.tls.as_str()) {
        anyhow::bail!("{}", fill(words.bad_tls, &[("tls", &connection.tls)]));
    }
    if !connection.ui.is_empty() && !web(&connection.ui) {
        anyhow::bail!("{}", words.bad_ui);
    }
    Ok(())
}

/// The connections kept in the plugin's file as both runs take them (the window's and one for
/// agents): normalized, usable, and not named in the settings.
#[must_use]
pub fn kept(named: &[Connection], file: Vec<Connection>, words: &Words) -> Vec<Connection> {
    file.into_iter()
        .map(normalized)
        .filter(|one| named.iter().all(|other| other.name != one.name) && check(one, words).is_ok())
        .collect()
}

/// The connections the setting `connections` names, and what in it could not be read.
#[must_use]
pub fn named(setting: Option<&Value>, words: &Words) -> (Vec<Connection>, Vec<String>) {
    let mut connections: Vec<Connection> = Vec::new();
    let mut problems = Vec::new();
    let Some(setting) = setting else {
        return (connections, problems);
    };
    let Some(list) = setting.as_array() else {
        problems.push(words.setting_not_list.to_owned());
        return (connections, problems);
    };
    for (n, item) in list.iter().enumerate() {
        let text = |key: &str| {
            item.get(key)
                .and_then(Value::as_str)
                .map(str::to_owned)
                .unwrap_or_default()
        };
        let variable = |key: &str| {
            Some(one_line(&text(key)).trim().to_owned()).filter(|name| !name.is_empty())
        };
        let connection = normalized(Connection {
            name: text("name"),
            address: text("address"),
            user: text("user"),
            password_secret: None,
            password_env: variable("password_env"),
            api_key_secret: None,
            api_key_env: variable("api_key_env"),
            tenant: text("tenant"),
            tls: text("tls"),
            time_field: text("time_field"),
            ui: text("ui"),
            from_settings: true,
        });
        if let Err(error) = check(&connection, words) {
            problems.push(format!(
                "{}: {error:#}",
                fill(words.setting_entry_bad, &[("n", &(n + 1).to_string())])
            ));
            continue;
        }
        if connections.iter().any(|one| one.name == connection.name) {
            problems.push(fill(
                words.setting_entry_twice,
                &[("name", &connection.name)],
            ));
            continue;
        }
        connections.push(connection);
    }
    (connections, problems)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn the_settings_name_connections_and_say_what_is_wrong() {
        let words = Words::of(false);
        let (named, problems) = named(
            Some(&json!([
                {"name": "prod", "address": "https://es.test:9200", "user": "reader", "password_env": "ES_PASSWORD"},
                {"name": "bad", "address": "es.test:9200"},
                {"name": "prod", "address": "http://other.test:9200"},
                {"name": "lab", "address": "https://es.test:9200", "tls": "Insecure", "ui": "ftp://x"}
            ])),
            words,
        );
        assert_eq!(named.len(), 1);
        assert_eq!(named[0].password_env.as_deref(), Some("ES_PASSWORD"));
        assert_eq!(named[0].tls, "on");
        assert_eq!(
            problems,
            [
                "Connection 2 in the settings: The address starts with http:// or https://",
                "Two connections in the settings are named prod",
                "Connection 4 in the settings: The browser address starts with http:// or https://"
            ]
        );
        let (_, problems) = super::named(Some(&json!({"name": "x"})), words);
        assert_eq!(problems, ["The setting connections is not a list"]);
    }

    #[test]
    fn what_is_kept_holds_no_secret_value() {
        let connection = Connection {
            name: "prod".into(),
            address: "https://es.test:9200".into(),
            password_secret: Some("prod-password".into()),
            password_env: Some("NOT_KEPT".into()),
            from_settings: true,
            ..Connection::default()
        };
        let kept = serde_json::to_value(&connection).expect("written");
        assert_eq!(kept["password_secret"], "prod-password");
        assert!(kept.get("password_env").is_none() && kept.get("from_settings").is_none());
        let parted = Connection {
            name: "a\u{1f}b".into(),
            tls: "on".into(),
            ..connection
        };
        assert!(check(&parted, Words::of(false)).is_err(), "the parts' mark");
        assert_eq!(
            normalized(parted).name,
            "a\u{fffd}b",
            "never kept in a name"
        );
    }
}
