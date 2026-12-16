//! The English BIP39 encoding of a 32-byte identity seed: 24 words that the
//! person writes down and that restore the same key. The shell encodes it in
//! TypeScript with `@scure/bip39` (`runtime/lib-shell/src/row/recovery-phrase.ts`),
//! this module with the `bip39` crate, and the shared vectors in
//! `tests/vectors/recovery-phrases.json` hold the two equal. No passphrase is
//! used, so the words are the seed and nothing else.

use bip39::{Language, Mnemonic};
use zeroize::Zeroizing;

/// Number of words that encode a 32-byte seed with its checksum.
pub const RECOVERY_PHRASE_WORDS: usize = 24;

/// Why a recovery phrase was not decoded. Neither case quotes the input.
#[derive(Clone, Copy, Debug, Eq, thiserror::Error, PartialEq)]
pub enum RecoveryPhraseError {
    #[error("Enter all 24 recovery words.")]
    WordCount,
    #[error("Invalid recovery phrase. Check the words and their order.")]
    Invalid,
}

/// The 24 words that encode `seed`, separated by single spaces.
pub fn recovery_phrase_from_seed(seed: &[u8; 32]) -> Zeroizing<String> {
    let mnemonic = Mnemonic::from_entropy_in(Language::English, seed)
        .expect("32 bytes is a BIP39 entropy length");
    Zeroizing::new(mnemonic.to_string())
}

/// What separates words as the shell reads them: JavaScript's `\s`, which
/// is also what its `trim` removes. It differs from Unicode's White_Space
/// in U+FEFF, which it includes, and U+0085, which it does not.
fn separates(c: char) -> bool {
    matches!(
        c,
        '\t' | '\n' | '\u{0b}' | '\u{0c}' | '\r' | ' ' | '\u{a0}' | '\u{1680}' | '\u{2000}'
            ..='\u{200a}'
                | '\u{2028}'
                | '\u{2029}'
                | '\u{202f}'
                | '\u{205f}'
                | '\u{3000}'
                | '\u{feff}'
    )
}

/// The seed a recovery phrase encodes, read as the shell reads it: in lower
/// case, with any of its whitespace between and around the words, and in
/// BIP39's NFKD normalization. The word count, each word and the checksum
/// must be right.
pub fn seed_from_recovery_phrase(phrase: &str) -> Result<Zeroizing<[u8; 32]>, RecoveryPhraseError> {
    let lowered = Zeroizing::new(phrase.to_lowercase());
    let words: Vec<&str> = lowered.split(separates).filter(|w| !w.is_empty()).collect();
    if words.len() != RECOVERY_PHRASE_WORDS {
        return Err(RecoveryPhraseError::WordCount);
    }
    let joined = Zeroizing::new(words.join(" "));
    let mnemonic = Mnemonic::parse_in(Language::English, joined.as_str())
        .map_err(|_| RecoveryPhraseError::Invalid)?;
    let (entropy, length) = mnemonic.to_entropy_array();
    let entropy = Zeroizing::new(entropy);
    let mut seed = Zeroizing::new([0u8; 32]);
    if length != seed.len() {
        return Err(RecoveryPhraseError::Invalid);
    }
    seed.copy_from_slice(&entropy[..length]);
    Ok(seed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use sha2::{Digest, Sha256};

    #[test]
    fn the_word_list_is_the_standard_english_list() {
        let list = Language::English.word_list();
        assert_eq!(
            hex::encode(Sha256::digest(format!("{}\n", list.join("\n")))),
            "2f5eed53a4727b4bf8880d8f3f199efc90e58503646d9ff8eff3a2ed3b24dbda"
        );
    }

    #[test]
    fn javascripts_whitespace_separates_words_and_nothing_else_does() {
        for c in ['\u{feff}', '\u{3000}', '\u{a0}', '\u{2009}'] {
            assert!(separates(c), "{c:?}");
        }
        for c in ['\u{85}', '\u{200b}', 'a'] {
            assert!(!separates(c), "{c:?}");
        }
    }
}
