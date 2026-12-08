//! The person's keys: the public halves in `~/.ssh` (`*.pub`), their fingerprints computed here,
//! and which the agent holds (`ssh-add -l`). A private key file is never opened.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::time::Duration;

use base64::Engine as _;
use sha2::{Digest as _, Sha256};
use ut_plugin_kit::command::Program;

/// At most this many keys are listed.
pub const KEYS_MOST: usize = 200;
/// A `.pub` file larger than this is not a public key.
const PUB_MOST: u64 = 64 * 1024;
/// A comment is cut to this.
const COMMENT_MOST: usize = 200;

/// One public key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Key {
    /// `ED25519`, `RSA`, `ECDSA`, … (as `ssh-add -l` writes it).
    pub kind: String,
    pub bits: Option<u32>,
    /// `SHA256:…`, as OpenSSH writes it.
    pub fingerprint: String,
    pub comment: String,
    pub file: PathBuf,
}

impl Key {
    /// The private half's path: the file without `.pub`.
    pub fn private(&self) -> PathBuf {
        self.file.with_extension("")
    }
}

/// The `*.pub` files of `folder`, in name order; files that are not public keys are left out.
pub fn listed(folder: &Path) -> Vec<Key> {
    let Ok(entries) = std::fs::read_dir(folder) else {
        return Vec::new();
    };
    let mut files: Vec<PathBuf> = entries
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|extension| extension == "pub"))
        .filter(|path| {
            std::fs::metadata(path).is_ok_and(|meta| meta.is_file() && meta.len() <= PUB_MOST)
        })
        .collect();
    files.sort();
    files
        .into_iter()
        .filter_map(|file| {
            let text = std::fs::read_to_string(&file).ok()?;
            key_of(&text, file)
        })
        .take(KEYS_MOST)
        .collect()
}

/// A public key line: `type base64 [comment]`.
fn key_of(text: &str, file: PathBuf) -> Option<Key> {
    let line = text.lines().find(|line| !line.trim().is_empty())?;
    let mut words = line.split_whitespace();
    let kind = words.next()?;
    let blob = base64::engine::general_purpose::STANDARD
        .decode(words.next()?)
        .ok()?;
    // The blob starts with its own type: a file that says otherwise is not a key.
    let mut reader = Blob(&blob);
    if reader.string()? != kind.as_bytes() {
        return None;
    }
    let comment: Vec<&str> = words.collect();
    let digest = Sha256::digest(&blob);
    let fingerprint = format!(
        "SHA256:{}",
        base64::engine::general_purpose::STANDARD_NO_PAD.encode(digest)
    );
    let (shown, bits) = describe(kind, &mut reader);
    Some(Key {
        kind: shown,
        bits,
        fingerprint,
        comment: ut_plugin_kit::text::shortened(
            &ut_plugin_kit::text::one_line(&comment.join(" ")),
            COMMENT_MOST,
        ),
        file,
    })
}

/// The kind as `ssh-add -l` writes it, and the key's bits.
fn describe(kind: &str, rest: &mut Blob<'_>) -> (String, Option<u32>) {
    match kind {
        "ssh-ed25519" => ("ED25519".into(), Some(256)),
        "sk-ssh-ed25519@openssh.com" => ("ED25519-SK".into(), Some(256)),
        "ssh-rsa" => {
            // e, then n: the bits of n.
            let bits = rest.string().and_then(|_| rest.string()).map(mpint_bits);
            ("RSA".into(), bits)
        }
        "ssh-dss" => ("DSA".into(), Some(1024)),
        kind if kind.starts_with("ecdsa-sha2-nistp") => {
            let bits = kind.trim_start_matches("ecdsa-sha2-nistp").parse().ok();
            ("ECDSA".into(), bits)
        }
        kind if kind.starts_with("sk-ecdsa-sha2-nistp256") => ("ECDSA-SK".into(), Some(256)),
        other => (other.to_owned(), None),
    }
}

fn mpint_bits(bytes: &[u8]) -> u32 {
    let significant: &[u8] = {
        let start = bytes
            .iter()
            .position(|byte| *byte != 0)
            .unwrap_or(bytes.len());
        &bytes[start..]
    };
    match significant.first() {
        None => 0,
        Some(first) => {
            let whole = u32::try_from(significant.len() - 1).unwrap_or(u32::MAX / 8) * 8;
            whole + (8 - first.leading_zeros())
        }
    }
}

/// SSH's wire strings: a 4-byte length, then the bytes.
struct Blob<'a>(&'a [u8]);

impl<'a> Blob<'a> {
    fn string(&mut self) -> Option<&'a [u8]> {
        let length = u32::from_be_bytes(self.0.get(..4)?.try_into().ok()?) as usize;
        let value = self.0.get(4..4 + length)?;
        self.0 = &self.0[4 + length..];
        Some(value)
    }
}

/// What the agent said.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Agent {
    /// The fingerprints it holds.
    Holds(BTreeSet<String>),
    /// No agent to ask, in `ssh-add`'s words.
    Absent(String),
}

/// Asks the agent with `ssh-add -l` within `within`.
pub fn agent(program: &Program, within: Duration) -> Agent {
    match program.run(&["-l", "-E", "sha256"], None, &[], within) {
        Err(error) => Agent::Absent(format!("{error:#}")),
        Ok(output) => {
            let held: BTreeSet<String> = output
                .out
                .lines()
                .filter_map(|line| line.split_whitespace().nth(1))
                .filter(|word| word.starts_with("SHA256:"))
                .map(str::to_owned)
                .collect();
            // Exit 1 with "The agent has no identities." is an agent holding none.
            if output.succeeded || output.out.contains("no identities") {
                Agent::Holds(held)
            } else {
                let said = if output.err.trim().is_empty() {
                    output.out
                } else {
                    output.err
                };
                Agent::Absent(ut_plugin_kit::text::shortened(
                    &ut_plugin_kit::text::one_line(said.trim()),
                    COMMENT_MOST,
                ))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Made-up keys, generated for these tests only (never used anywhere).
    const ED25519: &str = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIDr8F3B6bKqZbJ0B5mJ0cBqyZoW9pKPnNnS1v2u3hR4e test@example\n";

    fn rsa_line(bits: usize) -> String {
        let mut blob = Vec::new();
        let mut put = |bytes: &[u8]| {
            blob.extend_from_slice(&u32::try_from(bytes.len()).expect("short").to_be_bytes());
            blob.extend_from_slice(bytes);
        };
        put(b"ssh-rsa");
        put(&[1, 0, 1]);
        let mut n = vec![0u8; bits / 8 + 1];
        n[1] = 0x80;
        put(&n);
        format!(
            "ssh-rsa {} made-up rsa",
            base64::engine::general_purpose::STANDARD.encode(&blob)
        )
    }

    #[test]
    fn a_public_key_gives_its_kind_bits_fingerprint_and_comment() {
        let key = key_of(ED25519, PathBuf::from("/k/id_ed25519.pub")).expect("a key");
        assert_eq!(key.kind, "ED25519");
        assert_eq!(key.bits, Some(256));
        assert_eq!(key.comment, "test@example");
        // As OpenSSH 9.5's `ssh-keygen -lf` writes it for this key.
        assert_eq!(
            key.fingerprint,
            "SHA256:KtoUrMgIVBxHbaScBCxJCI4MU058PwUAqhJX2P/pO7I"
        );
        assert_eq!(key.private(), PathBuf::from("/k/id_ed25519"));
        let rsa = key_of(&rsa_line(3072), PathBuf::from("/k/id_rsa.pub")).expect("a key");
        assert_eq!((rsa.kind.as_str(), rsa.bits), ("RSA", Some(3072)));
    }

    #[test]
    fn files_that_are_not_public_keys_are_left_out() {
        assert!(key_of("not a key", PathBuf::new()).is_none());
        assert!(key_of("ssh-rsa !!!", PathBuf::new()).is_none());
        // The type written differs from the blob's own.
        let lying = ED25519.replacen("ssh-ed25519", "ssh-rsa", 1);
        assert!(key_of(&lying, PathBuf::new()).is_none());
        let dir = tempfile::tempdir().expect("a folder");
        std::fs::write(dir.path().join("b.pub"), ED25519).expect("written");
        std::fs::write(dir.path().join("a.pub"), rsa_line(2048)).expect("written");
        std::fs::write(dir.path().join("junk.pub"), "hello").expect("written");
        std::fs::write(dir.path().join("id_ed25519"), "PRIVATE").expect("written");
        let keys = listed(dir.path());
        let names: Vec<String> = keys
            .iter()
            .map(|key| {
                key.file
                    .file_name()
                    .expect("a name")
                    .to_string_lossy()
                    .into_owned()
            })
            .collect();
        assert_eq!(names, ["a.pub", "b.pub"]);
    }

    #[test]
    fn bits_of_a_number() {
        assert_eq!(mpint_bits(&[0, 0x80, 0]), 16);
        assert_eq!(mpint_bits(&[0x01]), 1);
        assert_eq!(mpint_bits(&[]), 0);
    }
}
