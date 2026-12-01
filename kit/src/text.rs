//! Text others wrote, made safe to put on a line of what is shown or given to agents.

/// The characters that end a line, by any reckoning (Unicode's mandatory breaks: line feed,
/// carriage return, vertical tab, form feed, next line, line and paragraph separators), and a tab
/// (a column, where rows are split by tabs). [`plain_breaks`] takes the same breaks.
const BREAKS: [char; 8] = [
    '\r', '\n', '\t', '\u{0b}', '\u{0c}', '\u{85}', '\u{2028}', '\u{2029}',
];

/// `text` on one line: each line break and tab a space. A name, title or place someone else
/// wrote makes no line of its own in a list an agent reads.
#[must_use]
pub fn one_line(text: &str) -> String {
    text.chars()
        .map(|c| if BREAKS.contains(&c) { ' ' } else { c })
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_stays_on_its_line() {
        assert_eq!(
            one_line("a\nb\r\nc\td\u{2028}e\u{0b}f\u{0c}g\u{85}h"),
            "a b  c d e f g h"
        );
        assert_eq!(one_line("plain"), "plain");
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
