//! The English BIP39 encoding of a 32-byte identity seed: 24 words that the
//! person writes down and that restore the same key. The shell encodes it in
//! TypeScript (`runtime/lib-shell/src/row/recovery-phrase.ts`), and the
//! shared vectors in `tests/vectors/recovery-phrases.json` hold the two equal.
//! No passphrase is used, so the words are the seed and nothing else.

use sha2::{Digest, Sha256};
use zeroize::Zeroizing;

/// Number of words that encode a 32-byte seed with its checksum.
pub const RECOVERY_PHRASE_WORDS: usize = 24;

const WORDLIST: &str = include_str!("bip39-english.txt");

/// Why a recovery phrase was not decoded. Neither case quotes the input.
#[derive(Clone, Copy, Debug, Eq, thiserror::Error, PartialEq)]
pub enum RecoveryPhraseError {
    #[error("Enter all 24 recovery words.")]
    WordCount,
    #[error("Invalid recovery phrase. Check the words and their order.")]
    Invalid,
}

fn words() -> impl Iterator<Item = &'static str> {
    WORDLIST.lines()
}

/// The 24 words that encode `seed`, separated by single spaces.
pub fn recovery_phrase_from_seed(seed: &[u8; 32]) -> Zeroizing<String> {
    // 256 bits of seed and the first 8 bits of its SHA-256, read in groups of 11.
    let mut bits = Zeroizing::new([0u8; 33]);
    bits[..32].copy_from_slice(seed);
    bits[32] = Sha256::digest(seed)[0];
    let list: Vec<&str> = words().collect();
    let mut phrase = Zeroizing::new(String::with_capacity(RECOVERY_PHRASE_WORDS * 9));
    for word in 0..RECOVERY_PHRASE_WORDS {
        let mut index = 0usize;
        for bit in word * 11..word * 11 + 11 {
            index = (index << 1) | usize::from((bits[bit / 8] >> (7 - bit % 8)) & 1);
        }
        if word > 0 {
            phrase.push(' ');
        }
        phrase.push_str(list[index]);
    }
    phrase
}

/// The seed a recovery phrase encodes. Case and the whitespace between and
/// around the words do not matter, as in the shell; the word count, each
/// word and the checksum do.
pub fn seed_from_recovery_phrase(phrase: &str) -> Result<Zeroizing<[u8; 32]>, RecoveryPhraseError> {
    let lowered = Zeroizing::new(phrase.to_lowercase());
    let given: Vec<&str> = lowered.split_whitespace().collect();
    if given.len() != RECOVERY_PHRASE_WORDS {
        return Err(RecoveryPhraseError::WordCount);
    }
    let mut bits = Zeroizing::new([0u8; 33]);
    for (word, text) in given.iter().enumerate() {
        let index = words()
            .position(|known| known == *text)
            .ok_or(RecoveryPhraseError::Invalid)?;
        for offset in 0..11 {
            if (index >> (10 - offset)) & 1 == 1 {
                let bit = word * 11 + offset;
                bits[bit / 8] |= 1 << (7 - bit % 8);
            }
        }
    }
    let mut seed = Zeroizing::new([0u8; 32]);
    seed.copy_from_slice(&bits[..32]);
    if Sha256::digest(seed.as_slice())[0] != bits[32] {
        return Err(RecoveryPhraseError::Invalid);
    }
    Ok(seed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_word_list_is_the_standard_english_list() {
        let list: Vec<&str> = words().collect();
        assert_eq!(list.len(), 2048);
        assert!(list.windows(2).all(|pair| pair[0] < pair[1]));
        assert_eq!(
            hex::encode(Sha256::digest(WORDLIST.as_bytes())),
            "2f5eed53a4727b4bf8880d8f3f199efc90e58503646d9ff8eff3a2ed3b24dbda"
        );
    }
}
