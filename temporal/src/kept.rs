//! What the plugin keeps in its folder: the connections added in the window (`added.json`) and the
//! connections with writes on, with what each was when turned on (`writes.json`). Nothing secret:
//! the CLI's profile holds keys and certificates.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::cli::Target;

pub const ADDED_FILE: &str = "added.json";
pub const WRITES_FILE: &str = "writes.json";
/// The connection used when none is set up: the CLI's defaults (a dev server on this machine).
pub const DEFAULT_NAME: &str = "default";
/// The dev server's Web UI, for that connection.
pub const DEFAULT_WEB: &str = "http://localhost:8233";

/// A connection: added in the window, or named in the settings.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Connection {
    pub name: String,
    /// A profile of the CLI's configuration; empty: its default.
    #[serde(default)]
    pub profile: String,
    /// Empty: the profile's.
    #[serde(default)]
    pub namespace: String,
    /// `host:port`; empty: the profile's.
    #[serde(default)]
    pub address: String,
    /// The Web UI (`https://…`); empty: none.
    #[serde(default)]
    pub web: String,
    #[serde(skip)]
    pub from_settings: bool,
    /// The connection standing in when none is set up.
    #[serde(skip)]
    pub implicit: bool,
}

impl Connection {
    pub fn target(&self) -> Target {
        Target {
            profile: self.profile.clone(),
            namespace: self.namespace.clone(),
            address: self.address.clone(),
        }
    }

    pub fn identity(&self) -> Identity {
        Identity {
            profile: self.profile.clone(),
            namespace: self.namespace.clone(),
            address: self.address.clone(),
        }
    }

    /// The namespace as the Web UI names it (the CLI's default is `default`).
    pub fn namespace_shown(&self) -> &str {
        if self.namespace.is_empty() {
            "default"
        } else {
            &self.namespace
        }
    }

    pub fn standing_in() -> Self {
        Self {
            name: DEFAULT_NAME.to_owned(),
            web: DEFAULT_WEB.to_owned(),
            implicit: true,
            ..Self::default()
        }
    }
}

/// What a connection is, for the writes switch: another profile, namespace or address is another
/// namespace, and writes are off for it again.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Identity {
    pub profile: String,
    pub namespace: String,
    pub address: String,
}

/// The connections with writes on, by name.
pub type Writes = BTreeMap<String, Identity>;

pub fn writes_on(writes: &Writes, connection: &Connection) -> bool {
    writes
        .get(&connection.name)
        .is_some_and(|identity| *identity == connection.identity())
}

/// Why a field's value cannot be kept, if it cannot: a name names rows (`name/run/id`), so it has
/// no `/` and no space; no value holds a control character; a Web UI is http or https.
pub fn refusal(connection: &Connection) -> Option<&'static str> {
    let name = &connection.name;
    if name.is_empty() {
        return Some("name");
    }
    if name.contains('/') || name.chars().any(char::is_whitespace) {
        return Some("name");
    }
    for (field, value) in [
        ("name", name),
        ("profile", &connection.profile),
        ("namespace", &connection.namespace),
        ("address", &connection.address),
        ("web", &connection.web),
    ] {
        if value.chars().any(char::is_control) {
            return Some(field);
        }
    }
    if connection.address.starts_with('-') {
        return Some("address");
    }
    let web = connection.web.to_ascii_lowercase();
    if !web.is_empty() && !web.starts_with("https://") && !web.starts_with("http://") {
        return Some("web");
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shop() -> Connection {
        Connection {
            name: "shop".into(),
            profile: "prod".into(),
            namespace: "orders".into(),
            ..Connection::default()
        }
    }

    #[test]
    fn writes_are_on_only_for_the_connection_as_it_was() {
        let mut writes = Writes::new();
        assert!(!writes_on(&writes, &shop()));
        writes.insert("shop".into(), shop().identity());
        assert!(writes_on(&writes, &shop()));
        let mut moved = shop();
        moved.namespace = "billing".into();
        assert!(!writes_on(&writes, &moved));
        let mut web = shop();
        web.web = "https://ui.example.com".into();
        assert!(
            writes_on(&writes, &web),
            "the Web UI is not where writes go"
        );
    }

    #[test]
    fn names_and_values_that_cannot_be_kept() {
        assert_eq!(refusal(&shop()), None);
        for name in ["", "a/b", "a b", "a\u{7}"] {
            let mut one = shop();
            one.name = name.into();
            assert_eq!(refusal(&one), Some("name"), "{name:?}");
        }
        let mut one = shop();
        one.web = "javascript:alert(1)".into();
        assert_eq!(refusal(&one), Some("web"));
        let mut one = shop();
        one.address = "-x".into();
        assert_eq!(refusal(&one), Some("address"));
        let mut one = shop();
        one.namespace = "a\nb".into();
        assert_eq!(refusal(&one), Some("namespace"));
    }
}
