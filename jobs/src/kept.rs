//! What the plugin keeps in its folder: the admins added in the window (`added.json`). No
//! password: an added admin's is one of UnifyTerm's secrets, kept by its name; one named in the
//! settings names the environment variable that holds it.

use serde::{Deserialize, Serialize};

pub const ADDED_FILE: &str = "added.json";

/// An XXL-Job admin: added in the window, or named in the settings.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Admin {
    pub name: String,
    /// Its root, as its web page opens: `http://host:8080/xxl-job-admin`.
    pub address: String,
    #[serde(default)]
    pub user: String,
    /// The UnifyTerm secret holding the password (added in the window).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub password_secret: Option<String>,
    /// The environment variable holding the password (named in the settings).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub password_env: Option<String>,
    #[serde(skip)]
    pub from_settings: bool,
}

/// Why an admin cannot be kept, if it cannot: the field at fault. A name names rows, so it holds
/// no control character (the rows' separator among them); an address is http or https, on one
/// line, without spaces.
pub fn refusal(admin: &Admin) -> Option<&'static str> {
    if admin.name.trim().is_empty() || admin.name.chars().any(char::is_control) {
        return Some("name");
    }
    let address = admin.address.to_ascii_lowercase();
    if !(address.starts_with("http://") || address.starts_with("https://"))
        || admin
            .address
            .chars()
            .any(|c| c.is_control() || c.is_whitespace())
    {
        return Some("address");
    }
    if admin.user.chars().any(char::is_control) {
        return Some("user");
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn admin() -> Admin {
        Admin {
            name: "prod".into(),
            address: "http://xxl.example:8080/xxl-job-admin".into(),
            user: "reader".into(),
            ..Admin::default()
        }
    }

    #[test]
    fn admins_that_cannot_be_kept() {
        assert_eq!(refusal(&admin()), None);
        for name in ["", "  ", "a\u{1f}b", "a\nb"] {
            let one = Admin {
                name: name.into(),
                ..admin()
            };
            assert_eq!(refusal(&one), Some("name"), "{name:?}");
        }
        for address in [
            "xxl.example:8080",
            "ftp://x",
            "http://a b",
            "javascript:alert(1)",
        ] {
            let one = Admin {
                address: address.into(),
                ..admin()
            };
            assert_eq!(refusal(&one), Some("address"), "{address:?}");
        }
        let one = Admin {
            user: "a\u{7}".into(),
            ..admin()
        };
        assert_eq!(refusal(&one), Some("user"));
    }

    #[test]
    fn no_password_is_kept_in_the_file() {
        let one = Admin {
            password_secret: Some("jobs-prod".into()),
            ..admin()
        };
        let written = serde_json::to_string(&one).expect("JSON");
        assert!(
            written.contains("\"password_secret\":\"jobs-prod\""),
            "{written}"
        );
        assert!(!written.contains("password_env"), "{written}");
    }
}
