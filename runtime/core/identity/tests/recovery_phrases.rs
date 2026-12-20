//! Checks the shared recovery-phrase vectors, which the shell's TypeScript
//! encoding also reads, against the Rust encoding.

use commonfabric_core_identity::{
    RecoveryPhraseError, SigningKey, recovery_phrase_from_seed, seed_from_recovery_phrase,
};
use serde::Deserialize;

const FIXTURE: &[u8] = include_bytes!("vectors/recovery-phrases.json");

#[derive(Deserialize)]
struct Vectors {
    encodings: Vec<Encoding>,
    accepted: Vec<Accepted>,
    refused: Vec<Refused>,
}

#[derive(Deserialize)]
struct Encoding {
    seed: String,
    phrase: String,
    did: String,
}

#[derive(Deserialize)]
struct Accepted {
    phrase: String,
    seed: String,
}

#[derive(Deserialize)]
struct Refused {
    phrase: String,
    reason: String,
}

fn vectors() -> Vectors {
    serde_json::from_slice(FIXTURE).expect("recovery phrase vectors")
}

fn seed(hex: &str) -> [u8; 32] {
    hex::decode(hex).unwrap().try_into().unwrap()
}

#[test]
fn every_seed_encodes_to_its_phrase_and_back_to_the_same_identity() {
    let vectors = vectors();
    assert!(vectors.encodings.len() >= 6);
    for encoding in vectors.encodings {
        let bytes = seed(&encoding.seed);
        assert_eq!(*recovery_phrase_from_seed(&bytes), encoding.phrase);
        let decoded = seed_from_recovery_phrase(&encoding.phrase).unwrap();
        assert_eq!(*decoded, bytes);
        assert_eq!(SigningKey::from_seed(&decoded).did().as_str(), encoding.did);
    }
}

#[test]
fn case_and_whitespace_around_the_words_do_not_change_the_seed() {
    for accepted in vectors().accepted {
        assert_eq!(
            *seed_from_recovery_phrase(&accepted.phrase).unwrap(),
            seed(&accepted.seed)
        );
    }
}

#[test]
fn a_wrong_count_an_unknown_word_or_a_bad_checksum_is_refused_without_the_input() {
    let refused = vectors().refused;
    assert!(refused.iter().any(|r| r.reason == "word-count"));
    assert!(refused.iter().any(|r| r.reason == "invalid"));
    for case in refused {
        let error = seed_from_recovery_phrase(&case.phrase).unwrap_err();
        let expected = match case.reason.as_str() {
            "word-count" => RecoveryPhraseError::WordCount,
            "invalid" => RecoveryPhraseError::Invalid,
            other => panic!("unknown reason {other}"),
        };
        assert_eq!(error, expected, "{:?}", case.phrase);
        // The two messages are fixed, so neither can quote a word given.
        assert!(
            [
                "Enter all 24 recovery words.",
                "Invalid recovery phrase. Check the words and their order."
            ]
            .contains(&error.to_string().as_str())
        );
    }
}
