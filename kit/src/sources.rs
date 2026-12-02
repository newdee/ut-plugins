//! The person's own entries (UnifyTerm 0.21's `sources` component, `docs/plan-plugins.md` 15.2 in
//! UnifyTerm): the requests `sources/list`, `sources/add`, `sources/update`, `sources/remove`
//! read, and what they are answered with. What an entry is (a feed, a calendar) is the plugin's;
//! UnifyTerm draws the table and the forms, and keeps secret fields in its secrets.

use std::collections::BTreeMap;

use anyhow::{Result, bail};
use serde_json::{Map, Value, json};

/// A field's value as UnifyTerm gives it: words, or the name of a secret it keeps (the plugin
/// reads it with `secret/get`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FieldValue {
    Text(String),
    Secret(String),
}

impl FieldValue {
    /// The value as the protocol writes it.
    #[must_use]
    pub fn to_json(&self) -> Value {
        match self {
            Self::Text(text) => json!(text),
            Self::Secret(name) => json!({"secret": name}),
        }
    }

    /// The words, trimmed; empty for a secret.
    #[must_use]
    pub fn text(&self) -> &str {
        match self {
            Self::Text(text) => text.trim(),
            Self::Secret(_) => "",
        }
    }
}

/// What one of the four requests asks: the view, the entry (not for `list` and `add`), the
/// fields given (only `add` and `update`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Asked {
    pub view: String,
    pub id: Option<String>,
    pub fields: BTreeMap<String, FieldValue>,
}

impl Asked {
    /// Reads a request's params. A field neither words nor `{"secret": name}` is refused.
    pub fn read(params: &Value) -> Result<Self> {
        let view = params
            .get("view")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned();
        if view.is_empty() {
            bail!("no view");
        }
        let id = params
            .get("id")
            .and_then(Value::as_str)
            .filter(|id| !id.is_empty())
            .map(str::to_owned);
        let mut fields = BTreeMap::new();
        if let Some(given) = params.get("fields").and_then(Value::as_object) {
            for (name, value) in given {
                let value = match value {
                    Value::String(text) => FieldValue::Text(text.clone()),
                    Value::Object(secret) => match secret.get("secret").and_then(Value::as_str) {
                        Some(name) if !name.is_empty() => FieldValue::Secret(name.to_owned()),
                        _ => bail!("field {name:?} is neither words nor a secret's name"),
                    },
                    Value::Null => continue,
                    other => bail!("field {name:?} is neither words nor a secret's name: {other}"),
                };
                fields.insert(name.clone(), value);
            }
        }
        Ok(Self { view, id, fields })
    }

    /// The entry asked for (`update`, `remove`).
    pub fn id(&self) -> Result<&str> {
        match &self.id {
            Some(id) => Ok(id),
            None => bail!("no id"),
        }
    }

    /// A text field's words, trimmed (empty when absent or a secret).
    #[must_use]
    pub fn text(&self, field: &str) -> &str {
        self.fields.get(field).map_or("", FieldValue::text)
    }
}

/// Where an entry comes from: the settings (read only in the window) or added here.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum From {
    Settings,
    Here,
}

/// One entry of `sources/list`.
#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    pub id: String,
    pub fields: Vec<(String, FieldValue)>,
    pub from: From,
    /// How it is: words and a tone (`fine`, `waiting`, `wrong`).
    pub state: Option<(String, &'static str)>,
    /// When it was read last, in milliseconds.
    pub read: Option<i64>,
    /// How many things of it are kept (articles, events).
    pub count: Option<u64>,
}

impl Entry {
    #[must_use]
    pub fn to_json(&self) -> Value {
        let fields: Map<String, Value> = self
            .fields
            .iter()
            .map(|(name, value)| (name.clone(), value.to_json()))
            .collect();
        let mut entry = json!({
            "id": self.id,
            "fields": fields,
            "from": match self.from { From::Settings => "settings", From::Here => "here" },
        });
        if let Some((text, tone)) = &self.state {
            entry["state"] = json!({"text": text, "tone": tone});
        }
        if let Some(read) = self.read {
            entry["read"] = json!(read);
        }
        if let Some(count) = self.count {
            entry["count"] = json!(count);
        }
        entry
    }
}

/// `sources/list`'s answer.
#[must_use]
pub fn listed(entries: &[Entry]) -> Value {
    json!({"sources": entries.iter().map(Entry::to_json).collect::<Vec<_>>()})
}

/// The component of a sources view: its fields (as a form's) and those that can be changed.
#[must_use]
pub fn component(fields: &Value, editable: &[&str]) -> Value {
    json!({"type": "sources", "fields": fields, "editable": editable})
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requests_are_read_with_their_fields() {
        let asked = Asked::read(&json!({"view": "feeds", "id": "ab12",
            "fields": {"url": " https://e.com/feed ", "link": {"secret": "url:Home"}, "gone": null}}))
        .expect("read");
        assert_eq!(asked.view, "feeds");
        assert_eq!(asked.id().expect("an id"), "ab12");
        assert_eq!(asked.text("url"), "https://e.com/feed", "trimmed");
        assert_eq!(
            asked.fields.get("link"),
            Some(&FieldValue::Secret("url:Home".into()))
        );
        assert_eq!(asked.text("link"), "", "a secret has no words");
        assert_eq!(asked.text("absent"), "");
        assert!(!asked.fields.contains_key("gone"), "null: not given");

        let bare = Asked::read(&json!({"view": "feeds"})).expect("read");
        assert!(bare.fields.is_empty() && bare.id().is_err());
        let empty = Asked::read(&json!({"view": "feeds", "id": ""})).expect("read");
        assert!(empty.id().is_err(), "an empty id is none");
        for odd in [
            json!({}),
            json!({"view": ""}),
            json!({"view": "v", "fields": {"a": 5}}),
            json!({"view": "v", "fields": {"a": {"secret": ""}}}),
            json!({"view": "v", "fields": {"a": {}}}),
        ] {
            assert!(Asked::read(&odd).is_err(), "{odd}");
        }
    }

    #[test]
    fn entries_are_answered_as_the_protocol_writes_them() {
        let entries = [
            Entry {
                id: "1".into(),
                fields: vec![
                    ("url".into(), FieldValue::Text("https://e.com".into())),
                    ("link".into(), FieldValue::Secret("url:Home".into())),
                ],
                from: From::Here,
                state: Some(("ok".into(), "fine")),
                read: Some(5),
                count: Some(3),
            },
            Entry {
                id: "2".into(),
                fields: vec![],
                from: From::Settings,
                state: None,
                read: None,
                count: None,
            },
        ];
        assert_eq!(
            listed(&entries),
            json!({"sources": [
                {"id": "1", "fields": {"url": "https://e.com", "link": {"secret": "url:Home"}}, "from": "here",
                 "state": {"text": "ok", "tone": "fine"}, "read": 5, "count": 3},
                {"id": "2", "fields": {}, "from": "settings"}
            ]}),
            "what is not known is left out"
        );
        assert_eq!(
            component(&json!([{"id": "url"}]), &["name"]),
            json!({"type": "sources", "fields": [{"id": "url"}], "editable": ["name"]})
        );
    }
}
