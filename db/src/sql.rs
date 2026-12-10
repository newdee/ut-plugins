//! Reading SQL text without running it: its words outside strings and comments, whether it is
//! one the person should be warned about, and quoting a name. A reading only: what stops writes
//! is the read-only session or transaction at the server (design 5).

/// The engines the plugin speaks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Engine {
    Postgres,
    Mysql,
    Sqlite,
    Redis,
}

impl Engine {
    pub fn from_name(name: &str) -> Option<Self> {
        match name.trim().to_ascii_lowercase().as_str() {
            "postgres" | "postgresql" => Some(Self::Postgres),
            "mysql" | "mariadb" => Some(Self::Mysql),
            "sqlite" => Some(Self::Sqlite),
            "redis" | "valkey" => Some(Self::Redis),
            _ => None,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Postgres => "postgres",
            Self::Mysql => "mysql",
            Self::Sqlite => "sqlite",
            Self::Redis => "redis",
        }
    }

    /// A name (a table, a column) quoted for this engine, so any characters in it are the name.
    pub fn quoted(self, name: &str) -> String {
        match self {
            Self::Mysql => format!("`{}`", name.replace('`', "``")),
            Self::Postgres | Self::Sqlite => format!("\"{}\"", name.replace('"', "\"\"")),
            // A key is a value, never written into a command's text.
            Self::Redis => name.to_owned(),
        }
    }

    /// The server's port when the address gives none; none for a file.
    pub fn default_port(self) -> Option<u16> {
        match self {
            Self::Postgres => Some(5432),
            Self::Mysql => Some(3306),
            Self::Redis => Some(6379),
            Self::Sqlite => None,
        }
    }

    /// Whether `text` holds no statement (Redis: no command).
    pub fn empty(self, text: &str) -> bool {
        match self {
            Self::Redis => text.trim().is_empty(),
            _ => empty(text),
        }
    }

    /// Why `text` is dangerous, when it is (design 5; Redis: design 10).
    pub fn dangerous(self, text: &str) -> Option<&'static str> {
        match self {
            Self::Redis => crate::engines::redis::dangerous(text),
            _ => dangerous(text),
        }
    }

    /// A preview's filter and order as the engine takes them, or why not: SQL engines take parts
    /// of one statement (no `;`); Redis takes a pattern, and keeps its own order.
    pub fn preview_parts(self, filter: &str, order: &str) -> Result<(), PartRefused> {
        match self {
            Self::Redis if !order.trim().is_empty() => Err(PartRefused::NoOrder),
            Self::Redis => Ok(()),
            _ if [filter, order]
                .iter()
                .any(|part| words(part).iter().any(|word| word == ";")) =>
            {
                Err(PartRefused::OneStatement)
            }
            _ => Ok(()),
        }
    }
}

/// Why a preview's filter or order is refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PartRefused {
    /// A `;` would end the statement.
    OneStatement,
    /// Redis keeps its own order.
    NoOrder,
}

/// The words of `sql` outside strings, quoted names and comments, uppercased, with `;` as a word
/// of its own. Quoted names (`"x"`, `` `x` ``, `[x]`) and strings give no word.
pub fn words(sql: &str) -> Vec<String> {
    let chars: Vec<char> = sql.chars().collect();
    let mut words = Vec::new();
    let mut word = String::new();
    let mut at = 0;
    let end_word = |word: &mut String, words: &mut Vec<String>| {
        if !word.is_empty() {
            words.push(std::mem::take(word).to_uppercase());
        }
    };
    while at < chars.len() {
        let c = chars[at];
        let next = chars.get(at + 1).copied();
        match c {
            '-' if next == Some('-') => {
                end_word(&mut word, &mut words);
                while at < chars.len() && chars[at] != '\n' {
                    at += 1;
                }
            }
            '#' => {
                // MySQL's line comment; elsewhere `#` is rare outside strings.
                end_word(&mut word, &mut words);
                while at < chars.len() && chars[at] != '\n' {
                    at += 1;
                }
            }
            '/' if next == Some('*') => {
                end_word(&mut word, &mut words);
                at += 2;
                while at < chars.len() && !(chars[at] == '*' && chars.get(at + 1) == Some(&'/')) {
                    at += 1;
                }
                at += 1;
            }
            '\'' | '"' | '`' | '[' => {
                end_word(&mut word, &mut words);
                let close = if c == '[' { ']' } else { c };
                at += 1;
                while at < chars.len() {
                    if chars[at] == close {
                        // A doubled quote is one quote inside.
                        if chars.get(at + 1) == Some(&close) && close != ']' {
                            at += 2;
                            continue;
                        }
                        break;
                    }
                    if chars[at] == '\\' && c == '\'' {
                        at += 1;
                    }
                    at += 1;
                }
            }
            '$' if word.is_empty() => {
                // PostgreSQL's dollar quoting: $tag$ ... $tag$.
                let tag_end = chars[at + 1..]
                    .iter()
                    .position(|c| *c == '$')
                    .map(|n| at + 1 + n);
                match tag_end {
                    Some(close)
                        if chars[at + 1..close]
                            .iter()
                            .all(|c| c.is_alphanumeric() || *c == '_') =>
                    {
                        let tag = &chars[at..=close];
                        // At the tag's last character when found; the end of the text when not.
                        at = (close + 1..=chars.len().saturating_sub(tag.len()))
                            .find(|from| &chars[*from..*from + tag.len()] == tag)
                            .map_or(chars.len(), |from| from + tag.len() - 1);
                    }
                    _ => word.push(c),
                }
            }
            ';' => {
                end_word(&mut word, &mut words);
                words.push(";".to_owned());
            }
            c if c.is_alphanumeric() || c == '_' => word.push(c),
            _ => end_word(&mut word, &mut words),
        }
        at += 1;
    }
    end_word(&mut word, &mut words);
    words
}

/// Why `sql` is dangerous, when it is: `DROP`, `TRUNCATE`, `ALTER ... DROP`, or `DELETE` or
/// `UPDATE` with no `WHERE` (as sqlmux warns). Looks at each statement of the text.
pub fn dangerous(sql: &str) -> Option<&'static str> {
    let words = words(sql);
    for statement in words.split(|word| word == ";") {
        // `WITH ... DELETE` and `EXPLAIN ANALYZE DELETE` still run the DELETE.
        let Some(first) = statement
            .iter()
            .position(|word| !matches!(word.as_str(), "EXPLAIN" | "ANALYZE" | "ANALYSE"))
        else {
            continue;
        };
        let statement = &statement[first..];
        let has = |wanted: &str| statement.iter().any(|word| word == wanted);
        match statement[0].as_str() {
            "DROP" => return Some("DROP"),
            "TRUNCATE" => return Some("TRUNCATE"),
            "ALTER" if has("DROP") => return Some("ALTER ... DROP"),
            "DELETE" if !has("WHERE") => return Some("DELETE without WHERE"),
            "UPDATE" if !has("WHERE") => return Some("UPDATE without WHERE"),
            "WITH" => {
                if let Some(at) = statement
                    .iter()
                    .position(|word| word == "DELETE" || word == "UPDATE")
                {
                    let rest = &statement[at..];
                    if !rest.iter().any(|word| word == "WHERE") {
                        return Some(if rest[0] == "DELETE" {
                            "DELETE without WHERE"
                        } else {
                            "UPDATE without WHERE"
                        });
                    }
                }
            }
            _ => {}
        }
    }
    None
}

/// Whether `sql` holds no statement at all (only space, comments and `;`).
pub fn empty(sql: &str) -> bool {
    words(sql).iter().all(|word| word == ";")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_skip_strings_names_and_comments() {
        assert_eq!(
            words("select 'a; drop' , \"x y\" from t -- drop\n/* drop */ where `z`=1;"),
            ["SELECT", "FROM", "T", "WHERE", "1", ";"]
        );
        assert_eq!(words("select 'it''s' ; x"), ["SELECT", ";", "X"]);
        assert_eq!(words("select $$ drop $$, $f$ x $f$ y"), ["SELECT", "Y"]);
        assert_eq!(words("select [a b] from c"), ["SELECT", "FROM", "C"]);
        assert_eq!(words("select 'a\\'b' c"), ["SELECT", "C"]);
        assert_eq!(words("café"), ["CAFÉ"]);
        assert!(empty(" -- nothing\n ; /* */"));
        assert!(!empty("select 1"));
    }

    #[test]
    fn dangerous_statements_are_named() {
        for (sql, why) in [
            ("drop table t", "DROP"),
            ("  TRUNCATE t", "TRUNCATE"),
            ("alter table t drop column c", "ALTER ... DROP"),
            ("delete from t", "DELETE without WHERE"),
            ("update t set a = 1", "UPDATE without WHERE"),
            ("select 1; delete from t", "DELETE without WHERE"),
            ("with x as (select 1) delete from t", "DELETE without WHERE"),
            ("explain analyze delete from t", "DELETE without WHERE"),
            ("delete from t -- where id = 1", "DELETE without WHERE"),
        ] {
            assert_eq!(dangerous(sql), Some(why), "{sql}");
        }
        for sql in [
            "select * from t where 'drop'",
            "delete from t where id = 1",
            "update t set a = 'no where' where id = 2",
            "alter table t add column c int",
            "insert into t values (1)",
            "with x as (select 1) update t set a = 1 where id = 3",
            "select drop_count from t",
        ] {
            assert_eq!(dangerous(sql), None, "{sql}");
        }
    }

    #[test]
    fn names_are_quoted_for_each_engine() {
        assert_eq!(Engine::Postgres.quoted("a\"b"), "\"a\"\"b\"");
        assert_eq!(Engine::Sqlite.quoted("t"), "\"t\"");
        assert_eq!(Engine::Mysql.quoted("a`b"), "`a``b`");
        assert_eq!(Engine::from_name("MariaDB"), Some(Engine::Mysql));
        assert_eq!(Engine::from_name("oracle"), None);
        assert_eq!(Engine::from_name("Valkey"), Some(Engine::Redis));
        assert_eq!(Engine::Redis.default_port(), Some(6379));
        assert_eq!(Engine::Sqlite.default_port(), None);
        assert!(Engine::Redis.empty("  "));
        assert!(!Engine::Redis.empty("PING"));
        assert_eq!(Engine::Redis.dangerous("flushdb"), Some("FLUSHDB"));
        assert_eq!(Engine::Postgres.dangerous("flushdb"), None);
        assert_eq!(Engine::Redis.preview_parts("user:*", ""), Ok(()));
        assert_eq!(
            Engine::Redis.preview_parts("", "id"),
            Err(PartRefused::NoOrder)
        );
        assert_eq!(
            Engine::Mysql.preview_parts("a=1; drop t", ""),
            Err(PartRefused::OneStatement)
        );
        assert_eq!(Engine::Mysql.preview_parts("a=';'", ""), Ok(()));
    }
}
