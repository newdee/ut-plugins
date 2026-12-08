//! OpenSSH's client configuration, read as `ssh` reads it: the file and those it includes, `Host`
//! blocks with patterns and negation, the first value of a keyword winning. `Match` blocks are
//! not evaluated (their conditions need the connection); a host's details say one may change it.
//!
//! Read only: nothing here writes a file.

use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

/// At most this much of one file is read.
pub const FILE_MOST: u64 = 1024 * 1024;
/// At most this many files, the first included.
pub const FILES_MOST: usize = 64;
/// At most this many hosts.
pub const HOSTS_MOST: usize = 2000;
/// `Include` nested at most this deep, as OpenSSH.
const DEPTH_MOST: usize = 16;
/// A value is cut to this many characters (it is shown on one line).
const VALUE_MOST: usize = 1024;

/// One forward a host declares.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Forward {
    /// `L`, `R` or `D`.
    pub kind: char,
    /// What listens: `[bind:]port`.
    pub listen: String,
    /// Where it goes (`host:port`); none for `D`.
    pub target: Option<String>,
}

impl Forward {
    /// `L 5432 → db:5432`, `D 1080`.
    pub fn shown(&self) -> String {
        match &self.target {
            Some(target) => format!("{} {} → {target}", self.kind, self.listen),
            None => format!("{} {}", self.kind, self.listen),
        }
    }
}

/// One host of the config: an alias written in a `Host` line, with no pattern in it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Host {
    pub alias: String,
    /// The file it is written in: `config` for the main file, else the file's name.
    pub group: String,
    pub hostname: String,
    pub user: Option<String>,
    pub port: u16,
    /// `ProxyJump`, unless `none`.
    pub jump: Option<String>,
    pub identity_files: Vec<String>,
    pub forwards: Vec<Forward>,
    /// Every setting that applies to it, as `keyword value`, in the order taken.
    pub settings: Vec<(String, String)>,
    pub file: PathBuf,
    pub line: usize,
}

impl Host {
    /// `user@hostname:port`, the user and port only when set.
    pub fn address(&self) -> String {
        let mut text = String::new();
        if let Some(user) = &self.user {
            text.push_str(user);
            text.push('@');
        }
        text.push_str(&self.hostname);
        if self.port != 22 {
            let _ = write!(text, ":{}", self.port);
        }
        text
    }
}

/// What the config gave.
#[derive(Debug, Default)]
pub struct Config {
    pub hosts: Vec<Host>,
    /// The files read, in the order read.
    pub files: Vec<PathBuf>,
    /// A `Match` block is somewhere: a host's settings may differ when it connects.
    pub has_match: bool,
    /// More hosts or files than the bounds: the first are kept.
    pub cut: bool,
    /// What could not be read, as `file: why` (a missing included glob is no problem).
    pub problems: Vec<String>,
}

/// A block's condition: before any `Host` line, a `Host` line's patterns, or a `Match`.
#[derive(Debug, Clone)]
enum Condition {
    All,
    /// A `Host` line's patterns, within the condition of the block that included its file (an
    /// included file is read only where that block applies: OpenSSH's `SSHCONF_NEVERMATCH`).
    Host {
        patterns: Vec<String>,
        within: usize,
    },
    Match,
}

#[derive(Debug)]
struct Setting {
    keyword: String,
    args: Vec<String>,
    condition: usize,
}

/// Everything read, in order: the conditions, the settings under them, the aliases and where.
#[derive(Debug, Default)]
struct Read {
    conditions: Vec<Condition>,
    settings: Vec<Setting>,
    /// Each alias, where it is written, and its block's condition.
    aliases: Vec<(String, PathBuf, usize, usize)>,
    /// The files being read, the outer first: a file that includes itself is not read again.
    open: Vec<PathBuf>,
    /// How many times a file was read (a file included twice is read twice, as OpenSSH).
    reads: usize,
    files: Vec<PathBuf>,
    has_match: bool,
    cut: bool,
    problems: Vec<String>,
}

/// Reads `main` and what it includes. Relative includes are under `main`'s folder (`~/.ssh`
/// for the usual file, as OpenSSH); `~` is `home`.
pub fn read(main: &Path, home: &Path) -> Config {
    let base = main.parent().map(Path::to_path_buf).unwrap_or_default();
    let mut read = Read {
        conditions: vec![Condition::All],
        ..Read::default()
    };
    if let Err(why) = read_file(&mut read, main, &base, home, 0, 0) {
        read.problems.push(format!("{}: {why}", main.display()));
    }
    let runs = runs_of(&read.settings);
    let mut hosts = Vec::new();
    let mut taken = BTreeSet::new();
    for (alias, file, line, condition) in &read.aliases {
        let lowered = alias.to_ascii_lowercase();
        let mut known = vec![None; read.conditions.len()];
        // An alias in a block that never applies to it (written in a file included under
        // another host's block) is no host of its own.
        if !applies(&read.conditions, *condition, &lowered, &mut known) {
            continue;
        }
        if !taken.insert(lowered.clone()) {
            continue;
        }
        if hosts.len() >= HOSTS_MOST {
            read.cut = true;
            break;
        }
        hosts.push(host_of(
            &read,
            &runs,
            Alias {
                written: alias,
                lowered: &lowered,
            },
            &mut known,
            (file, *line),
            main,
        ));
    }
    Config {
        hosts,
        files: read.files,
        has_match: read.has_match,
        cut: read.cut,
        problems: read.problems,
    }
}

fn read_file(
    read: &mut Read,
    file: &Path,
    base: &Path,
    home: &Path,
    depth: usize,
    condition: usize,
) -> Result<(), String> {
    if read.open.iter().any(|open| open == file) {
        return Ok(());
    }
    if read.reads >= FILES_MOST {
        read.cut = true;
        return Ok(());
    }
    read.reads += 1;
    let text = text_of(file)?;
    if !read.files.iter().any(|known| known == file) {
        read.files.push(file.to_path_buf());
    }
    read.open.push(file.to_path_buf());
    let mut current = condition;
    for (at, raw) in text.lines().enumerate() {
        let Some((keyword, args)) = parsed(raw) else {
            continue;
        };
        match keyword.as_str() {
            "host" => {
                let patterns: Vec<String> =
                    args.iter().map(|arg| arg.to_ascii_lowercase()).collect();
                read.conditions.push(Condition::Host {
                    patterns,
                    within: condition,
                });
                current = read.conditions.len() - 1;
                for pattern in &args {
                    if !pattern.starts_with('!') && !pattern.contains(['*', '?']) {
                        read.aliases
                            .push((pattern.clone(), file.to_path_buf(), at + 1, current));
                    }
                }
            }
            "match" => {
                read.has_match = true;
                read.conditions.push(Condition::Match);
                current = read.conditions.len() - 1;
            }
            "include" => {
                if depth + 1 > DEPTH_MOST {
                    read.problems
                        .push(format!("{}: Include nested too deep", file.display()));
                    continue;
                }
                for pattern in &args {
                    for found in expanded(pattern, base, home) {
                        // What the included file says is under this block's condition; its own
                        // Host lines start blocks of their own, and this block goes on after it.
                        if let Err(why) = read_file(read, &found, base, home, depth + 1, current) {
                            read.problems.push(format!("{}: {why}", found.display()));
                        }
                    }
                }
            }
            _ => read.settings.push(Setting {
                keyword,
                args,
                condition: current,
            }),
        }
    }
    read.open.pop();
    Ok(())
}

/// Whether condition `at` applies to `alias` (lowercased): its patterns take it, and so does
/// every block it is within. Each condition is worked out once for the alias (`known`).
fn applies(conditions: &[Condition], at: usize, alias: &str, known: &mut [Option<bool>]) -> bool {
    if let Some(known) = known[at] {
        return known;
    }
    let applies = match &conditions[at] {
        Condition::All => true,
        Condition::Match => false,
        Condition::Host { patterns, within } => {
            takes_lowered(patterns, alias) && applies(conditions, *within, alias, known)
        }
    };
    known[at] = Some(applies);
    applies
}

/// The settings in runs of one condition, in file order: a host's settings look at each run's
/// condition once, not at each setting's.
fn runs_of(settings: &[Setting]) -> Vec<(usize, std::ops::Range<usize>)> {
    let mut runs: Vec<(usize, std::ops::Range<usize>)> = Vec::new();
    for (at, setting) in settings.iter().enumerate() {
        match runs.last_mut() {
            Some((condition, range)) if *condition == setting.condition => range.end = at + 1,
            _ => runs.push((setting.condition, at..at + 1)),
        }
    }
    runs
}

fn text_of(file: &Path) -> Result<String, String> {
    use std::io::Read as _;
    let opened = std::fs::File::open(file).map_err(|error| error.to_string())?;
    let mut bytes = Vec::new();
    opened
        .take(FILE_MOST)
        .read_to_end(&mut bytes)
        .map_err(|error| error.to_string())?;
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

/// A line's keyword (lowercased) and its arguments; none for a blank line or a comment.
/// `Keyword value`, `Keyword=value` and `Keyword = value` are the same; `"quoted words"` are one.
fn parsed(raw: &str) -> Option<(String, Vec<String>)> {
    let line = raw.trim();
    if line.is_empty() || line.starts_with('#') {
        return None;
    }
    let split = line
        .find(|c: char| c.is_whitespace() || c == '=')
        .unwrap_or(line.len());
    let keyword = line[..split].to_ascii_lowercase();
    let rest = line[split..].trim_start();
    let rest = rest.strip_prefix('=').unwrap_or(rest).trim_start();
    let mut args = Vec::new();
    let mut word = String::new();
    let mut quoted = false;
    let mut any = false;
    for c in rest.chars() {
        match c {
            '"' => {
                quoted = !quoted;
                any = true;
            }
            '#' if !quoted && word.is_empty() && !any => break,
            c if c.is_whitespace() && !quoted => {
                if any || !word.is_empty() {
                    args.push(std::mem::take(&mut word));
                    any = false;
                }
            }
            c if c.is_control() => {}
            c => word.push(c),
        }
    }
    if any || !word.is_empty() {
        args.push(word);
    }
    if keyword.is_empty() {
        return None;
    }
    Some((keyword, args))
}

/// An `Include` argument's files: `~` expanded, relative under `base`, `*` and `?` matched in
/// each part, in name order. A pattern that matches nothing gives nothing.
fn expanded(pattern: &str, base: &Path, home: &Path) -> Vec<PathBuf> {
    let path = if let Some(rest) = pattern.strip_prefix("~/") {
        home.join(rest)
    } else if pattern == "~" {
        home.to_path_buf()
    } else {
        let given = Path::new(pattern);
        if given.is_absolute() {
            given.to_path_buf()
        } else {
            base.join(given)
        }
    };
    let mut found = vec![PathBuf::new()];
    for part in path.components() {
        let text = part.as_os_str().to_string_lossy();
        if !text.contains(['*', '?']) {
            for each in &mut found {
                each.push(part.as_os_str());
            }
            continue;
        }
        let mut next = Vec::new();
        for folder in &found {
            let Ok(entries) = std::fs::read_dir(folder) else {
                continue;
            };
            let mut names: Vec<String> = entries
                .filter_map(Result::ok)
                .map(|entry| entry.file_name().to_string_lossy().into_owned())
                .filter(|name| !name.starts_with('.') && glob(&text, name))
                .collect();
            names.sort();
            next.extend(names.into_iter().map(|name| folder.join(name)));
        }
        found = next;
    }
    found.into_iter().filter(|path| path.is_file()).collect()
}

/// `*` any run, `?` any one character; the rest as it is. Walks both texts in place (it runs
/// once for each host and each `Host` block).
pub fn glob(pattern: &str, text: &str) -> bool {
    let next = |of: &str, at: usize| of[at..].chars().next();
    let (mut p, mut t) = (0, 0);
    let mut star: Option<(usize, usize)> = None;
    while let Some(here) = next(text, t) {
        match next(pattern, p) {
            Some(wanted) if wanted == '?' || wanted == here => {
                p += wanted.len_utf8();
                t += here.len_utf8();
            }
            Some('*') => {
                star = Some((p, t));
                p += 1;
            }
            _ => {
                let Some((at, from)) = star else {
                    return false;
                };
                let from = from + next(text, from).map_or(1, char::len_utf8);
                p = at + 1;
                t = from;
                star = Some((at, from));
            }
        }
    }
    pattern[p..].chars().all(|c| c == '*')
}

/// Whether `Host` patterns take `alias`: one matches, and no negated one does (any case).
#[cfg(test)]
fn takes(patterns: &[String], alias: &str) -> bool {
    takes_lowered(patterns, &alias.to_ascii_lowercase())
}

/// [`takes`] for an alias already lowercased (patterns are lowercased when read).
fn takes_lowered(patterns: &[String], alias: &str) -> bool {
    let mut any = false;
    for pattern in patterns {
        if let Some(negated) = pattern.strip_prefix('!') {
            if glob(negated, alias) {
                return false;
            }
        } else if glob(pattern, alias) {
            any = true;
        }
    }
    any
}

/// Keywords that add up instead of the first winning.
const MANY: [&str; 5] = [
    "identityfile",
    "certificatefile",
    "localforward",
    "remoteforward",
    "dynamicforward",
];

/// A host's alias as written, and lowercased for matching.
#[derive(Clone, Copy)]
struct Alias<'a> {
    written: &'a str,
    lowered: &'a str,
}

fn host_of(
    read: &Read,
    runs: &[(usize, std::ops::Range<usize>)],
    alias: Alias<'_>,
    known: &mut [Option<bool>],
    (file, line): (&Path, usize),
    main: &Path,
) -> Host {
    let mut settings: Vec<(String, String)> = Vec::new();
    let mut seen = BTreeSet::new();
    for (condition, range) in runs {
        if !applies(&read.conditions, *condition, alias.lowered, known) {
            continue;
        }
        for setting in &read.settings[range.clone()] {
            let many = MANY.contains(&setting.keyword.as_str());
            if !many && !seen.insert(setting.keyword.clone()) {
                continue;
            }
            let value = cut(&setting.args.join(" "));
            settings.push((setting.keyword.clone(), value));
        }
    }
    let alias = alias.written;
    let first = |keyword: &str| {
        settings
            .iter()
            .find(|(key, _)| key == keyword)
            .map(|(_, value)| value.clone())
    };
    let all = |keyword: &str| -> Vec<String> {
        settings
            .iter()
            .filter(|(key, _)| key == keyword)
            .map(|(_, value)| value.clone())
            .collect()
    };
    let hostname = first("hostname")
        .map(|name| name.replace("%h", alias).replace("%%", "%"))
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| alias.to_owned());
    let port = first("port")
        .and_then(|port| port.parse::<u16>().ok())
        .filter(|port| *port != 0)
        .unwrap_or(22);
    let jump = first("proxyjump").filter(|jump| !jump.eq_ignore_ascii_case("none"));
    let mut forwards = Vec::new();
    for (keyword, kind) in [
        ("localforward", 'L'),
        ("remoteforward", 'R'),
        ("dynamicforward", 'D'),
    ] {
        for value in all(keyword) {
            let mut words = value.split_whitespace();
            let Some(listen) = words.next() else { continue };
            let target = words.next().map(str::to_owned);
            // A local forward needs where it goes; a remote one with none is SOCKS on the server.
            if kind == 'L' && target.is_none() {
                continue;
            }
            forwards.push(Forward {
                kind,
                listen: listen.to_owned(),
                target,
            });
        }
    }
    Host {
        alias: alias.to_owned(),
        group: group_of(file, main),
        hostname,
        user: first("user").filter(|user| !user.is_empty()),
        port,
        jump,
        identity_files: all("identityfile"),
        forwards,
        settings,
        file: file.to_path_buf(),
        line,
    }
}

/// `config` for the main file, else the file's own name.
fn group_of(file: &Path, main: &Path) -> String {
    if file == main {
        return "config".to_owned();
    }
    file.file_name().map_or_else(
        || file.display().to_string(),
        |name| name.to_string_lossy().into_owned(),
    )
}

fn cut(text: &str) -> String {
    if text.chars().count() > VALUE_MOST {
        text.chars().take(VALUE_MOST).collect()
    } else {
        text.to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(dir: &Path, name: &str, text: &str) -> PathBuf {
        let path = dir.join(name);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).expect("a folder");
        }
        std::fs::write(&path, text).expect("written");
        path
    }

    fn host<'a>(config: &'a Config, alias: &str) -> &'a Host {
        config
            .hosts
            .iter()
            .find(|host| host.alias == alias)
            .unwrap_or_else(|| panic!("no {alias}: {:?}", config.hosts))
    }

    #[test]
    fn the_first_value_wins_and_patterns_apply_in_order() {
        let dir = tempfile::tempdir().expect("a folder");
        let main = write(
            dir.path(),
            "config",
            "# a comment\nUser everyone\nHost web web-2\n  HostName 192.0.2.10\n  Port=2222\n  \
             User deploy\nHost *\n  User nobody\n  Port 22\n  IdentityFile ~/.ssh/id_a\n\
             Host web\n  IdentityFile \"~/.ssh/my key\"\n  LocalForward 5432 db:5432\n\
             Host *.example !bad.example\n  ProxyJump bastion\n",
        );
        let config = read(&main, dir.path());
        let web = host(&config, "web");
        // Before any Host line applies to all, and is first: everyone.
        assert_eq!(web.user.as_deref(), Some("everyone"));
        assert_eq!(web.hostname, "192.0.2.10");
        assert_eq!(web.port, 2222);
        assert_eq!(web.identity_files, ["~/.ssh/id_a", "~/.ssh/my key"]);
        assert_eq!(web.forwards[0].shown(), "L 5432 → db:5432");
        assert_eq!(web.address(), "everyone@192.0.2.10:2222");
        assert_eq!(web.group, "config");
        assert_eq!(web.line, 3);
        assert_eq!(host(&config, "web-2").forwards, []);
        // Details show each one-value keyword once, with the value that wins.
        let users: Vec<&str> = web
            .settings
            .iter()
            .filter(|(key, _)| key == "user")
            .map(|(_, value)| value.as_str())
            .collect();
        assert_eq!(users, ["everyone"]);
        let ports: Vec<&str> = web
            .settings
            .iter()
            .filter(|(key, _)| key == "port")
            .map(|(_, value)| value.as_str())
            .collect();
        assert_eq!(ports, ["2222"]);
        // Patterns are not hosts; negation keeps a pattern off.
        assert_eq!(config.hosts.len(), 2);
    }

    #[test]
    fn negation_and_wildcards_match_as_openssh() {
        assert!(takes(&["*.example".into()], "a.example"));
        assert!(!takes(
            &["*.example".into(), "!bad.example".into()],
            "bad.example"
        ));
        assert!(takes(&["web-?".into()], "WEB-1"));
        assert!(!takes(&["!web".into()], "other"));
        assert!(glob("a*b*c", "aXXbYYc"));
        assert!(!glob("a*b", "aXXc"));
        // Characters of more than one byte: `?` takes one, `*` goes back by whole characters.
        assert!(glob("h?st", "hést"));
        assert!(!glob("h?st", "hst"));
        assert!(glob("a*é*z", "aéxéyz"));
        assert!(glob("*é", "caféé"));
        assert!(!glob("*é", "cafée"));
        assert!(glob("服务器-*", "服务器-一"));
        assert!(glob("", ""));
        assert!(!glob("", "a"));
        assert!(glob("**", ""));
    }

    #[test]
    fn includes_are_read_in_name_order_once_and_under_their_block() {
        let dir = tempfile::tempdir().expect("a folder");
        write(
            dir.path(),
            "config.d/b-work",
            "Host work\n  HostName 198.51.100.2\n",
        );
        write(
            dir.path(),
            "config.d/a-home",
            "Host home\n  HostName 198.51.100.1\n",
        );
        write(dir.path(), "config.d/.hidden", "Host hidden\n");
        write(dir.path(), "inner", "User inside\n");
        let main = write(
            dir.path(),
            "config",
            "Include config.d/*\nInclude config.d/a-home\nInclude missing/*\n\
             Host only\n  Include inner\nHost after\n",
        );
        let config = read(&main, dir.path());
        let aliases: Vec<&str> = config
            .hosts
            .iter()
            .map(|host| host.alias.as_str())
            .collect();
        assert_eq!(aliases, ["home", "work", "only", "after"]);
        assert_eq!(host(&config, "home").group, "a-home");
        // `inner` is under `Host only`: its User is only's.
        assert_eq!(host(&config, "only").user.as_deref(), Some("inside"));
        assert_eq!(host(&config, "after").user, None);
        assert_eq!(config.files.len(), 4);
        assert!(config.problems.is_empty(), "{:?}", config.problems);
    }

    #[test]
    fn a_file_included_in_a_host_block_applies_only_where_that_block_does() {
        let dir = tempfile::tempdir().expect("a folder");
        write(
            dir.path(),
            "inner",
            "User shared\nHost x\n  Port 2201\nHost only *.lab\n  Port 2202\n",
        );
        let main = write(
            dir.path(),
            "config",
            "Host only\n  Include inner\nHost a.lab\n  Include inner\nHost y\n",
        );
        let config = read(&main, dir.path());
        let aliases: Vec<&str> = config
            .hosts
            .iter()
            .map(|host| host.alias.as_str())
            .collect();
        // `x` is written only where `only` and `a.lab` apply: OpenSSH never gives it its block.
        assert_eq!(aliases, ["only", "a.lab", "y"]);
        assert_eq!(host(&config, "only").port, 2202);
        assert_eq!(host(&config, "only").user.as_deref(), Some("shared"));
        // The same file, included under a second block, applies there too.
        assert_eq!(host(&config, "a.lab").port, 2202);
        assert_eq!(host(&config, "a.lab").user.as_deref(), Some("shared"));
        assert_eq!(host(&config, "y").user, None);
        assert_eq!(config.files.len(), 2);
    }

    #[test]
    fn match_blocks_are_not_taken_but_said() {
        let dir = tempfile::tempdir().expect("a folder");
        let main = write(
            dir.path(),
            "config",
            "Host a\n  User one\nMatch host a exec true\n  User two\n  Port 2200\n",
        );
        let config = read(&main, dir.path());
        assert!(config.has_match);
        assert_eq!(host(&config, "a").user.as_deref(), Some("one"));
        assert_eq!(host(&config, "a").port, 22);
    }

    #[test]
    fn an_include_of_itself_and_too_deep_end() {
        let dir = tempfile::tempdir().expect("a folder");
        let main = write(dir.path(), "config", "Include config\nHost x\n");
        let config = read(&main, dir.path());
        assert_eq!(config.hosts.len(), 1);
        // The second read is left out at once: not read again until too deep or too many.
        assert!(config.problems.is_empty(), "{:?}", config.problems);
        assert!(!config.cut);
        assert_eq!(config.files.len(), 1);
        for n in 0..20 {
            write(
                dir.path(),
                &format!("f{n}"),
                &format!("Include f{}\nHost h{n}\n", n + 1),
            );
        }
        let deep = write(dir.path(), "deep", "Include f0\n");
        let config = read(&deep, dir.path());
        assert!(config.hosts.len() <= DEPTH_MOST, "{}", config.hosts.len());
        assert!(
            config
                .problems
                .iter()
                .any(|problem| problem.contains("too deep"))
        );
    }

    #[test]
    fn the_most_hosts_are_read_quickly_and_as_each_setting_would_be_checked() {
        use std::fmt::Write as _;
        let dir = tempfile::tempdir().expect("a folder");
        write(
            dir.path(),
            "inner",
            "User shared\nHost web-1?\n  Port 2210\nHost *\n  Compression yes\n",
        );
        let mut text = String::new();
        for n in 0..HOSTS_MOST {
            let _ = write!(
                text,
                "Host web-{n} WEB-ALT-{n}\n  HostName 10.0.{}.{}\n  User u{n}\n  \
                 IdentityFile ~/.ssh/k{n}\n  LocalForward {} db:5432\n",
                n / 250,
                n % 250,
                10_000 + n
            );
            if n % 500 == 0 {
                text.push_str("  Include inner\n");
            }
        }
        text.push_str("Host *.lab web-1* !web-15\n  ProxyJump bastion\nHost *\n  Port 2222\n");
        let main = write(dir.path(), "config", &text);
        let started = std::time::Instant::now();
        let config = read(&main, dir.path());
        let took = started.elapsed();
        assert_eq!(config.hosts.len(), HOSTS_MOST);
        assert!(
            config.cut,
            "the second alias of each block is past the most"
        );
        // Every 10 s in the window: 2.6 s in a release build (21 s here) before each condition
        // was worked out once a host; 0.06 s (0.75 s) after.
        assert!(took < std::time::Duration::from_secs(8), "{took:?}");
        // The same settings as checking each setting's condition on its own.
        let mut read = Read {
            conditions: vec![Condition::All],
            ..Read::default()
        };
        read_file(&mut read, &main, dir.path(), dir.path(), 0, 0).expect("read");
        for host in config.hosts.iter().step_by(97) {
            let lowered = host.alias.to_ascii_lowercase();
            let mut seen = BTreeSet::new();
            let expected: Vec<(String, String)> = read
                .settings
                .iter()
                .filter(|setting| {
                    let mut known = vec![None; read.conditions.len()];
                    applies(&read.conditions, setting.condition, &lowered, &mut known)
                })
                .filter(|setting| {
                    MANY.contains(&setting.keyword.as_str()) || seen.insert(setting.keyword.clone())
                })
                .map(|setting| (setting.keyword.clone(), cut(&setting.args.join(" "))))
                .collect();
            assert_eq!(host.settings, expected, "{}", host.alias);
        }
        // `inner` is under web-0's and web-500's blocks: its `Host web-1?` never applies.
        assert_eq!(host(&config, "web-12").port, 2222);
        assert_eq!(host(&config, "web-12").jump.as_deref(), Some("bastion"));
        assert_eq!(host(&config, "web-15").jump, None);
        assert_eq!(host(&config, "web-0").user.as_deref(), Some("u0"));
        let compression = |alias: &str| {
            host(&config, alias)
                .settings
                .iter()
                .any(|(key, _)| key == "compression")
        };
        assert!(compression("web-0") && compression("web-500") && !compression("web-7"));
    }

    #[test]
    fn odd_lines_do_not_break_it() {
        let dir = tempfile::tempdir().expect("a folder");
        let main = write(
            dir.path(),
            "config",
            "\u{feff}Host\nHost a # trailing\n  Port 99999\n  HostName\n  =\n\t\tUser\t x \n",
        );
        let config = read(&main, dir.path());
        let a = host(&config, "a");
        assert_eq!(a.port, 22);
        assert_eq!(a.hostname, "a");
        assert_eq!(a.user.as_deref(), Some("x"));
        assert!(config.hosts.iter().all(|host| !host.alias.starts_with('#')));
    }
}
