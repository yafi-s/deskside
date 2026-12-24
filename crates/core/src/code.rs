//! Pairing codes such as `maple-otter-violin-comet-lantern`.
//!
//! The friend's app makes up five random words. Both sides stretch them with
//! Argon2id and derive two things: the friend's temporary network identity, so
//! the helper knows whom to dial without any server of ours, and a separate
//! key that each side uses to prove it knows the words. Someone who only sees
//! the public network identity learns neither.

use std::sync::OnceLock;

use argon2::{Algorithm, Argon2, Params, Version};
use hkdf::Hkdf;
use hmac::{Hmac, KeyInit, Mac};
use sha2::Sha256;
use zeroize::{Zeroize, ZeroizeOnDrop};

pub const WORDS: usize = 5;

/// Argon2id settings. Changing any of these changes every derived key, so a
/// change needs a new [`crate::protocol::ALPN`].
const MEMORY_KIB: u32 = 128 * 1024;
const PASSES: u32 = 3;
const LANES: u32 = 1;
const SALT: &[u8] = b"deskside pairing code v1";

fn words() -> &'static [&'static str] {
    static LIST: OnceLock<Vec<&'static str>> = OnceLock::new();
    // Words containing a hyphen would be ambiguous when typed.
    LIST.get_or_init(|| {
        include_str!("wordlist.txt")
            .lines()
            .filter(|w| !w.contains('-'))
            .collect()
    })
}

/// Five words, checked against the word list.
#[derive(Clone, PartialEq, Eq, Zeroize, ZeroizeOnDrop)]
pub struct Code(String);

impl std::fmt::Debug for Code {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Code(hidden)")
    }
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum CodeError {
    #[error("a code has {WORDS} words, but this has {0}")]
    WrongLength(usize),
    #[error("\"{word}\" is not one of Deskside's words{}", suggestion.map(|s| format!("; did you mean \"{s}\"?")).unwrap_or_default())]
    UnknownWord {
        word: String,
        suggestion: Option<&'static str>,
    },
}

impl Code {
    /// Picks a fresh code using the operating system's secure random source.
    pub fn random() -> Self {
        let list = words();
        let mut picked = Vec::with_capacity(WORDS);
        // Rejection sampling keeps every word equally likely.
        let limit = u32::MAX - u32::MAX % list.len() as u32;
        while picked.len() < WORDS {
            let mut raw = [0u8; 4];
            getrandom::fill(&mut raw).expect("the operating system has no random source");
            let value = u32::from_le_bytes(raw);
            if value < limit {
                picked.push(list[value as usize % list.len()]);
            }
        }
        Self(picked.join("-"))
    }

    /// Accepts the code however people paste or dictate it: any case, with
    /// spaces, hyphens, commas or line breaks between the words.
    pub fn parse(input: &str) -> Result<Self, CodeError> {
        let typed: Vec<String> = input
            .split(|c: char| !c.is_alphabetic())
            .filter(|w| !w.is_empty())
            .map(str::to_lowercase)
            .collect();
        if typed.len() != WORDS {
            return Err(CodeError::WrongLength(typed.len()));
        }
        for word in &typed {
            if !words().contains(&word.as_str()) {
                return Err(CodeError::UnknownWord {
                    word: word.clone(),
                    suggestion: closest(word),
                });
            }
        }
        Ok(Self(typed.join("-")))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Slow on purpose (a fraction of a second): it makes guessing codes
    /// impractical. Call it off the UI thread.
    pub fn stretch(&self) -> PairingKeys {
        let params = Params::new(MEMORY_KIB, PASSES, LANES, Some(32)).expect("valid Argon2 settings");
        let mut master = [0u8; 32];
        Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
            .hash_password_into(self.0.as_bytes(), SALT, &mut master)
            .expect("Argon2 accepts these lengths");
        let hkdf = Hkdf::<Sha256>::new(None, &master);
        let mut keys = PairingKeys {
            endpoint_secret: [0; 32],
            proof_key: [0; 32],
        };
        hkdf.expand(b"friend endpoint secret", &mut keys.endpoint_secret)
            .expect("32 bytes is a valid length");
        hkdf.expand(b"pairing proof", &mut keys.proof_key)
            .expect("32 bytes is a valid length");
        master.zeroize();
        keys
    }
}

/// Everything derived from a [`Code`].
#[derive(Clone, Zeroize, ZeroizeOnDrop)]
pub struct PairingKeys {
    /// Seed of the friend's temporary network identity.
    pub endpoint_secret: [u8; 32],
    proof_key: [u8; 32],
}

impl PairingKeys {
    /// Starts a keyed hash for one purpose. `label` keeps purposes apart, and
    /// each part is length-prefixed so parts cannot run into each other.
    pub(crate) fn mac(&self, label: &str, parts: &[&[u8]]) -> Hmac<Sha256> {
        let mut mac = Hmac::<Sha256>::new_from_slice(&self.proof_key).expect("HMAC takes any key length");
        for part in std::iter::once(&label.as_bytes()).chain(parts) {
            mac.update(&(part.len() as u32).to_be_bytes());
            mac.update(part);
        }
        mac
    }
}

/// The only word within two edits, if there is exactly one closest match.
fn closest(typed: &str) -> Option<&'static str> {
    let mut best: Option<(usize, &'static str)> = None;
    let mut tied = false;
    for &word in words() {
        if word.len().abs_diff(typed.len()) > 2 {
            continue;
        }
        let distance = edit_distance(typed, word);
        match best {
            Some((least, _)) if distance > least => {}
            Some((least, _)) if distance == least => tied = true,
            _ => {
                best = Some((distance, word));
                tied = false;
            }
        }
    }
    best.filter(|(distance, _)| *distance <= 2 && !tied)
        .map(|(_, word)| word)
}

/// Edits between two words, counting a swap of neighbours as one.
fn edit_distance(a: &str, b: &str) -> usize {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    let mut table = vec![vec![0usize; b.len() + 1]; a.len() + 1];
    for (i, row) in table.iter_mut().enumerate() {
        row[0] = i;
    }
    for (j, cell) in table[0].iter_mut().enumerate() {
        *cell = j;
    }
    for i in 1..=a.len() {
        for j in 1..=b.len() {
            let change = usize::from(a[i - 1] != b[j - 1]);
            let mut least = (table[i - 1][j] + 1)
                .min(table[i][j - 1] + 1)
                .min(table[i - 1][j - 1] + change);
            if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                least = least.min(table[i - 2][j - 2] + 1);
            }
            table[i][j] = least;
        }
    }
    table[a.len()][b.len()]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn random_codes_parse_back() {
        let code = Code::random();
        assert_eq!(code.as_str().split('-').count(), WORDS);
        assert_eq!(Code::parse(code.as_str()).unwrap(), code);
        assert_ne!(Code::random(), code);
    }

    #[test]
    fn the_word_list_is_intact() {
        assert_eq!(words().len(), 7772);
        assert!(words().iter().all(|w| w.chars().all(|c| c.is_ascii_lowercase())));
    }

    #[test]
    fn codes_can_be_typed_loosely() {
        let strict = Code::parse("abacus-violin-comet-lantern-zoom");
        let strict = strict
            .or_else(|_| Code::parse("abacus-abdomen-ablaze-able-abnormal"))
            .unwrap();
        let loose = strict.as_str().to_uppercase().replace('-', ",  ");
        assert_eq!(Code::parse(&loose).unwrap(), strict);
    }

    #[test]
    fn mistakes_are_explained() {
        assert_eq!(Code::parse("abacus"), Err(CodeError::WrongLength(1)));
        let error = Code::parse("abacus abdomen ablaze able abdominl").unwrap_err();
        assert!(error.to_string().contains("did you mean \"abdominal\""), "{error}");
    }

    #[test]
    fn debug_output_never_shows_the_code() {
        let code = Code::random();
        assert!(!format!("{code:?}").contains(code.as_str()));
    }
}
