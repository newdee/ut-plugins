//! The CLI's profiles: their names as `aws configure list-profiles` gives them, and how each
//! signs in and its region as `aws configure get` gives them (the CLI finds its own config file,
//! `AWS_CONFIG_FILE` or `~/.aws/config`). The credentials file is never read: it holds keys.

/// The config keys asked of each profile: its region, and what says how it signs in.
pub const KEYS: [&str; 5] = [
    "region",
    "sso_session",
    "sso_start_url",
    "role_arn",
    "credential_process",
];

/// How a profile signs in, as its config says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SignIn {
    /// IAM Identity Center (`sso_session` or `sso_start_url`): `aws sso login` when it ends.
    Sso,
    /// A role taken from another profile or source (`role_arn`).
    Role,
    /// A program gives the credentials (`credential_process`).
    Process,
    /// Keys, in the credentials file or the environment.
    Keys,
}

/// One profile.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Profile {
    pub name: String,
    /// Its own region (the config's, else the environment's).
    pub region: Option<String>,
    pub sign_in: SignIn,
}

/// The names the CLI listed (a name a line), each once.
pub fn names(listed: &str) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    for name in listed
        .lines()
        .map(str::trim)
        .filter(|name| !name.is_empty())
    {
        if !names.iter().any(|one| one == name) {
            names.push(name.to_owned());
        }
    }
    names
}

/// Profile `name`, from the values of its [`KEYS`] (`value` gives one, none when unset) and the
/// environment's region.
pub fn profile_of(
    name: &str,
    value: impl Fn(&str) -> Option<String>,
    env_region: Option<&str>,
) -> Profile {
    let value = |key: &str| {
        value(key)
            .map(|value| value.trim().to_owned())
            .filter(|value| !value.is_empty())
    };
    let sign_in = if value("sso_session").is_some() || value("sso_start_url").is_some() {
        SignIn::Sso
    } else if value("role_arn").is_some() {
        SignIn::Role
    } else if value("credential_process").is_some() {
        SignIn::Process
    } else {
        SignIn::Keys
    };
    let env_region = env_region
        .map(str::trim)
        .filter(|region| !region.is_empty())
        .map(str::to_owned);
    Profile {
        name: name.to_owned(),
        region: value("region").or(env_region),
        sign_in,
    }
}

/// `default` first, then by name.
pub fn ordered(mut profiles: Vec<Profile>) -> Vec<Profile> {
    profiles.sort_by(|a, b| {
        (a.name != "default")
            .cmp(&(b.name != "default"))
            .then_with(|| a.name.cmp(&b.name))
    });
    profiles
}

/// The environment's region (`AWS_REGION`, else `AWS_DEFAULT_REGION`).
pub fn env_region() -> Option<String> {
    ["AWS_REGION", "AWS_DEFAULT_REGION"]
        .iter()
        .find_map(|name| std::env::var(name).ok())
        .filter(|region| !region.trim().is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    #[test]
    fn profiles_and_how_each_signs_in() {
        assert_eq!(
            names("work\n ops \n\nwork\ndefault\n"),
            ["work", "ops", "default"]
        );
        assert_eq!(names(""), Vec::<String>::new());
        let config: HashMap<(&str, &str), &str> = [
            (("work", "sso_session"), "corp"),
            (("work", "region"), "us-east-1"),
            (
                ("old-sso", "sso_start_url"),
                "https://made-up.awsapps.com/start",
            ),
            (("ops", "role_arn"), "arn:aws:iam::123456789012:role/ops"),
            (("tool", "credential_process"), "/bin/made-up"),
            (("blank", "sso_session"), "  "),
        ]
        .into_iter()
        .collect();
        let of = |name: &str| {
            profile_of(
                name,
                |key| config.get(&(name, key)).map(|value| (*value).to_owned()),
                Some(" ap-south-1 "),
            )
        };
        assert_eq!(of("work").sign_in, SignIn::Sso);
        assert_eq!(of("work").region.as_deref(), Some("us-east-1"));
        assert_eq!(of("old-sso").sign_in, SignIn::Sso);
        assert_eq!(of("ops").sign_in, SignIn::Role);
        assert_eq!(of("tool").sign_in, SignIn::Process);
        assert_eq!(
            of("blank").sign_in,
            SignIn::Keys,
            "an empty value is no value"
        );
        assert_eq!(
            of("ops").region.as_deref(),
            Some("ap-south-1"),
            "the environment's"
        );
        assert_eq!(profile_of("x", |_| None, None).region, None);
        let ordered = ordered(vec![of("work"), of("default"), of("ops")]);
        let order: Vec<&str> = ordered.iter().map(|one| one.name.as_str()).collect();
        assert_eq!(order, ["default", "ops", "work"]);
    }
}
