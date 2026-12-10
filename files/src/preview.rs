//! What a file shows in the details: its text with line numbers, or its first bytes in hex. A
//! file's content is data: control characters are shown as their symbols, never sent as they are.

use std::fmt::Write as _;
use std::io::Read as _;
use std::path::Path;

/// The most of a file read for its text.
pub const TEXT_MOST: u64 = 256 * 1024;
/// A NUL in this much of the start: binary.
const SNIFF: usize = 8 * 1024;
/// The most lines shown.
pub const LINES_MOST: usize = 2000;
/// Bytes shown of a binary file.
const HEX_MOST: usize = 512;
const TAB: &str = "    ";

/// What a file is, read for the details.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Shown {
    /// Its text with line numbers, and whether it was cut (by bytes or lines).
    Text { text: String, cut: bool },
    /// Its first bytes in hex.
    Binary { hex: String },
}

/// What UnifyTerm 0.38 shows of a file itself, by its extension (case aside).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rich {
    /// A picture or a PDF: its path is given, and UnifyTerm draws it.
    File,
    /// A video (the names `ut view` plays): its path is given, and UnifyTerm 0.40 draws its
    /// first frame; an older one would try to read it as a picture, so it is not given there.
    Video,
    /// Its text, drawn as Markdown.
    Markdown,
    /// Its text, laid out and colored as JSON.
    Json,
}

impl Rich {
    pub fn of(path: &Path) -> Option<Self> {
        let ext = path.extension()?.to_str()?.to_ascii_lowercase();
        match ext.as_str() {
            "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "pdf" => Some(Self::File),
            "mp4" | "m4v" | "mkv" | "webm" | "mov" | "avi" | "wmv" | "flv" | "mpg" => {
                Some(Self::Video)
            }
            "md" | "markdown" => Some(Self::Markdown),
            "json" => Some(Self::Json),
            _ => None,
        }
    }

    /// The details' `format`; none for a file shown by its path.
    pub fn format(self) -> Option<&'static str> {
        match self {
            Self::File | Self::Video => None,
            Self::Markdown => Some("markdown"),
            Self::Json => Some("json"),
        }
    }
}

pub fn of_file(path: &Path) -> std::io::Result<Shown> {
    Ok(of_bytes(&read_most(path)?))
}

fn read_most(path: &Path) -> std::io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    std::fs::File::open(path)?
        .take(TEXT_MOST + 1)
        .read_to_end(&mut bytes)?;
    Ok(bytes)
}

/// A file's whole text as it is written, with no line numbers, for UnifyTerm to draw: none when
/// it is binary, unreadable, or longer than what is read (a cut Markdown or JSON file is not
/// drawn as one). Each line is made safe as [`safe`] makes it.
pub fn whole_text(path: &Path) -> Option<String> {
    whole_of_bytes(&read_most(path).ok()?)
}

fn whole_of_bytes(bytes: &[u8]) -> Option<String> {
    if bytes.len() as u64 > TEXT_MOST || bytes[..bytes.len().min(SNIFF)].contains(&0) {
        return None;
    }
    let text = String::from_utf8_lossy(bytes);
    let lines: Vec<String> = text.split('\n').map(safe).collect();
    // A file ending with a break has no empty line after it, as in [`of_bytes`].
    let count = lines.len() - usize::from(lines.last().is_some_and(String::is_empty));
    (count <= LINES_MOST).then(|| lines.join("\n"))
}

/// The bytes read of a file (at most [`TEXT_MOST`] and one more, to know it was cut).
pub fn of_bytes(bytes: &[u8]) -> Shown {
    if bytes[..bytes.len().min(SNIFF)].contains(&0) {
        return Shown::Binary {
            hex: hex(&bytes[..bytes.len().min(HEX_MOST)]),
        };
    }
    let cut_bytes = bytes.len() as u64 > TEXT_MOST;
    let kept = &bytes[..bytes
        .len()
        .min(usize::try_from(TEXT_MOST).unwrap_or(usize::MAX))];
    let text = String::from_utf8_lossy(kept);
    let lines: Vec<&str> = text.split('\n').collect();
    // A last line cut in the middle by the byte bound is still shown; a file ending with a
    // break has no empty line after it.
    let count = if lines.last() == Some(&"") {
        lines.len() - 1
    } else {
        lines.len()
    };
    let width = count.min(LINES_MOST).to_string().len().max(3);
    let mut shown = String::new();
    for (at, line) in lines.iter().take(count.min(LINES_MOST)).enumerate() {
        let _ = writeln!(shown, "{:>width$}  {}", at + 1, safe(line));
    }
    Shown::Text {
        text: shown,
        cut: cut_bytes || count > LINES_MOST,
    }
}

/// A line made safe to show: tabs as spaces, a `\r` at the end left out, other control
/// characters as their symbols (U+2400 block; DEL as U+2421).
pub fn safe(line: &str) -> String {
    let line = line.strip_suffix('\r').unwrap_or(line);
    let mut shown = String::with_capacity(line.len());
    for c in line.chars() {
        match c {
            '\t' => shown.push_str(TAB),
            '\u{0}'..='\u{1f}' => {
                shown.push(char::from_u32(0x2400 + u32::from(c)).unwrap_or('\u{fffd}'));
            }
            '\u{7f}' => shown.push('\u{2421}'),
            // C1 controls and the bidirectional overrides would change what follows.
            '\u{80}'..='\u{9f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' => {
                shown.push('\u{fffd}');
            }
            c => shown.push(c),
        }
    }
    shown
}

/// `00000000  25 50 44 46 ...  |%PDF...|`, 16 bytes a line.
fn hex(bytes: &[u8]) -> String {
    let mut shown = String::new();
    for (at, chunk) in bytes.chunks(16).enumerate() {
        let _ = write!(shown, "{:08x}  ", at * 16);
        for column in 0..16 {
            match chunk.get(column) {
                Some(byte) => {
                    let _ = write!(shown, "{byte:02x} ");
                }
                None => shown.push_str("   "),
            }
            if column == 7 {
                shown.push(' ');
            }
        }
        shown.push_str(" |");
        for byte in chunk {
            shown.push(if byte.is_ascii_graphic() || *byte == b' ' {
                char::from(*byte)
            } else {
                '.'
            });
        }
        shown.push_str("|\n");
    }
    shown
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_gets_line_numbers_and_controls_are_shown_not_sent() {
        let Shown::Text { text, cut } = of_bytes(b"one\n\ttwo\x1b[31m red\r\nthree\n") else {
            panic!("text");
        };
        assert!(!cut);
        assert_eq!(text, "  1  one\n  2      two\u{241b}[31m red\n  3  three\n");
        assert!(!text.contains('\u{1b}'), "no escape reaches the terminal");
        assert_eq!(safe("a\u{202e}b\u{7f}"), "a\u{fffd}b\u{2421}");
    }

    #[test]
    fn rich_kinds_are_by_extension_and_whole_text_is_never_cut() {
        let of = |name: &str| Rich::of(Path::new(name));
        assert_eq!(of("a.PNG"), Some(Rich::File));
        assert_eq!(of("doc.pdf"), Some(Rich::File));
        assert_eq!(of("clip.MP4"), Some(Rich::Video));
        assert_eq!(of("talk.webm"), Some(Rich::Video));
        assert_eq!(Rich::Video.format(), None);
        assert_eq!(of("README.md"), Some(Rich::Markdown));
        assert_eq!(of("package.json"), Some(Rich::Json));
        for plain in ["notes.txt", "Makefile", "x.svg", "a.jsonc", ".md"] {
            assert_eq!(of(plain), None, "{plain}");
        }
        assert_eq!(Rich::File.format(), None);
        assert_eq!(Rich::Markdown.format(), Some("markdown"));
        assert_eq!(Rich::Json.format(), Some("json"));

        assert_eq!(
            whole_of_bytes(b"# One\r\n\n\tx\x1b[0m\n").as_deref(),
            Some("# One\n\n    x\u{241b}[0m\n"),
            "no numbers; controls shown, never sent"
        );
        assert_eq!(whole_of_bytes(b"").as_deref(), Some(""));
        assert_eq!(whole_of_bytes(b"{\x00}"), None, "binary");
        let most = "x\n".repeat(LINES_MOST);
        assert!(
            whole_of_bytes(most.as_bytes()).is_some(),
            "as many lines as shown"
        );
        assert_eq!(
            whole_of_bytes(format!("{most}x").as_bytes()),
            None,
            "one more"
        );
        let big = vec![b'a'; usize::try_from(TEXT_MOST).expect("small") + 1];
        assert_eq!(whole_of_bytes(&big), None, "more than is read");
    }

    #[test]
    fn a_nul_near_the_start_is_binary_shown_in_hex() {
        let Shown::Binary { hex } = of_bytes(b"%PDF\x00\x01abc") else {
            panic!("binary");
        };
        assert!(
            hex.starts_with("00000000  25 50 44 46 00 01 61 62  63"),
            "{hex}"
        );
        assert!(hex.trim_end().ends_with("|%PDF..abc|"), "{hex}");
    }

    #[test]
    fn long_files_are_cut_by_lines_and_by_bytes_and_bad_utf8_is_replaced() {
        let many = "x\n".repeat(LINES_MOST + 5);
        let Shown::Text { text, cut } = of_bytes(many.as_bytes()) else {
            panic!("text");
        };
        assert!(cut);
        assert_eq!(text.lines().count(), LINES_MOST);
        let big = vec![b'a'; usize::try_from(TEXT_MOST).expect("small") + 1];
        let Shown::Text { cut, .. } = of_bytes(&big) else {
            panic!("text");
        };
        assert!(cut, "more than 256 KiB read");
        let Shown::Text { text, .. } = of_bytes(b"caf\xe9") else {
            panic!("text");
        };
        assert!(text.contains("caf\u{fffd}"));
        let Shown::Text { text, cut } = of_bytes(b"") else {
            panic!("text");
        };
        assert_eq!(
            (text.as_str(), cut),
            ("", false),
            "an empty file has no lines"
        );
    }
}
