//! Text others wrote, made safe to put on a line of what is shown or given to agents.

/// The characters that end a line, by any reckoning (Unicode's mandatory breaks: line feed,
/// carriage return, vertical tab, form feed, next line, line and paragraph separators), and a tab
/// (a column, where rows are split by tabs). [`plain_breaks`] takes the same breaks.
const BREAKS: [char; 8] = [
    '\r', '\n', '\t', '\u{0b}', '\u{0c}', '\u{85}', '\u{2028}', '\u{2029}',
];

/// `text` on one line: each line break and tab a space; every other control character (an
/// escape, DEL, the C1 set) and each bidirectional override `U+FFFD`. A name, title or place
/// someone else wrote makes no line of its own in a list an agent reads, and cannot move a
/// terminal's cursor, change its colors, or turn the text after it around.
#[must_use]
pub fn one_line(text: &str) -> String {
    text.chars()
        .map(|c| {
            if BREAKS.contains(&c) {
                ' '
            } else if c.is_control()
                || matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
            {
                '\u{fffd}'
            } else {
                c
            }
        })
        .collect()
}

/// At most `most` characters of `text`, trimmed, with `…` when cut.
#[must_use]
pub fn shortened(text: &str, most: usize) -> String {
    let text = text.trim();
    let mut kept: String = text.chars().take(most).collect();
    if kept.len() < text.len() {
        kept.push('…');
    }
    kept
}

/// The text `bytes` hold, or none when they are not UTF-8. `cut`: they are the start of
/// something longer (a value read up to a size), so a character cut at their end is left out
/// rather than taking them for bytes that are not text.
#[must_use]
pub fn utf8_of(bytes: &[u8], cut: bool) -> Option<&str> {
    match std::str::from_utf8(bytes) {
        Ok(text) => Some(text),
        Err(error) if cut && error.error_len().is_none() => {
            std::str::from_utf8(&bytes[..error.valid_up_to()]).ok()
        }
        Err(_) => None,
    }
}

/// `text` with every line break `\n`: a lone carriage return or a Unicode line break would
/// otherwise end a line where the reader sees none.
#[must_use]
pub fn plain_breaks(text: &str) -> String {
    text.replace("\r\n", "\n")
        .chars()
        .map(|c| match c {
            '\r' | '\u{85}' | '\u{2028}' | '\u{2029}' | '\u{0b}' | '\u{0c}' => '\n',
            other => other,
        })
        .collect()
}

/// `template` with each `{name}` of `values` put in, in one pass: what is put in is never read
/// for names again, so a name, title or argument someone else wrote that holds `{server}` stays as
/// it was written. A `{…}` not in `values` stays as it is.
#[must_use]
pub fn fill(template: &str, values: &[(&str, &str)]) -> String {
    let mut out = String::with_capacity(template.len());
    let mut rest = template;
    while let Some(open) = rest.find('{') {
        out.push_str(&rest[..open]);
        // `{` is one byte: what follows it starts at 1.
        let after = &rest[open + 1..];
        let named = values
            .iter()
            .find(|(name, _)| after.starts_with(name) && after[name.len()..].starts_with('}'));
        if let Some((name, value)) = named {
            out.push_str(value);
            rest = &after[name.len() + 1..];
        } else {
            out.push('{');
            rest = after;
        }
    }
    out.push_str(rest);
    out
}

/// `one` when `n` is 1, else `many`: a count's words, as English has two forms ("1 row", "3
/// rows"); a language with one form gives the same words to both.
#[must_use]
pub fn by_count<'a>(n: usize, one: &'a str, many: &'a str) -> &'a str {
    if n == 1 { one } else { many }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_takes_the_words_for_one_and_every_other_count_the_others() {
        let words = |n: usize| fill(by_count(n, "{n} row", "{n} rows"), &[("n", &n.to_string())]);
        assert_eq!(words(1), "1 row");
        assert_eq!(words(0), "0 rows");
        assert_eq!(words(2), "2 rows");
        assert_eq!(words(21), "21 rows", "English's one is the number one only");
    }

    #[test]
    fn text_cut_inside_a_character_is_still_text() {
        let whole = "订单 order".as_bytes();
        // "订" is 3 bytes: cut after its first two.
        assert_eq!(utf8_of(&whole[..2], true), Some(""));
        assert_eq!(utf8_of(&whole[..5], true), Some("订"));
        assert_eq!(utf8_of(&whole[..5], false), None, "not cut: not text");
        assert_eq!(utf8_of(whole, false), Some("订单 order"));
        assert_eq!(
            utf8_of(&[0xff, b'a'], true),
            None,
            "a bad byte inside is never text"
        );
        assert_eq!(utf8_of(&[b'a', 0xff, b'b'], true), None);
    }

    #[test]
    fn what_is_put_in_is_not_filled_again() {
        let values = [
            ("tool", "{server}"),
            ("server", "docs"),
            ("args", "{\"a\":\"{tool}\"}"),
        ];
        assert_eq!(
            fill("{tool} of {server}: {args} {other} {", &values),
            "{server} of docs: {\"a\":\"{tool}\"} {other} {"
        );
        assert_eq!(fill("", &values), "");
        assert_eq!(fill("no names", &[]), "no names");
        assert_eq!(fill("{server}{server}", &values), "docsdocs");
        assert_eq!(fill("日本{server}語", &values), "日本docs語");
    }

    #[test]
    fn a_name_stays_on_its_line() {
        assert_eq!(
            one_line("a\nb\r\nc\td\u{2028}e\u{0b}f\u{0c}g\u{85}h"),
            "a b  c d e f g h"
        );
        assert_eq!(one_line("plain"), "plain");
        assert_eq!(
            one_line("red\u{1b}[31m\u{7}\u{7f}\u{9b}x\u{202e}txt.exe\u{2067}"),
            "red\u{fffd}[31m\u{fffd}\u{fffd}\u{fffd}x\u{fffd}txt.exe\u{fffd}"
        );
        assert_eq!(
            one_line("日本 ünï"),
            "日本 ünï",
            "letters of any script stay"
        );
    }

    #[test]
    fn long_text_is_cut_with_a_mark() {
        assert_eq!(shortened("  abc  ", 5), "abc");
        assert_eq!(shortened("abcdef", 3), "abc…");
        assert_eq!(shortened("日本語です", 2), "日本…");
    }

    #[test]
    fn every_break_becomes_one_newline() {
        assert_eq!(plain_breaks("a\r\nb\rc\u{2029}d"), "a\nb\nc\nd");
    }
}
