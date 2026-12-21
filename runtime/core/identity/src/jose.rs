//! The JSON Web Signature (RFC 7515) that a JSON document of the runtime
//! carries, and the JSON Web Key (RFC 7517) of its signer.
//!
//! A document holds the members of the flattened JSON serialization beside
//! its own: `protected`, `header` and `signature`. The payload is detached
//! (RFC 7515, Appendix F): each document says which bytes its signature
//! covers, and a reader rebuilds them. The protected header holds the
//! algorithm alone, ML-DSA-65 (RFC 9964), so the signed bytes name it. The
//! signer's key is the `jwk` member of `header`, which the signature does
//! not cover, with its required members alone.
//!
//! A reader here accepts base64url only as [`base64url`] writes it, and a
//! protected header only as [`PROTECTED`] spells it, so a signature has one
//! sequence of characters.

use crate::{IdentityError, MlDsa65Did, PublicKey, SIGNATURE_LEN, verify_signature};

/// `{"alg":"ML-DSA-65"}` in base64url: the protected header.
pub const PROTECTED: &str = "eyJhbGciOiJNTC1EU0EtNjUifQ";
/// The `kty` of an ML-DSA key (RFC 9964).
pub const KEY_TYPE: &str = "AKP";
/// The `alg` of ML-DSA-65 (RFC 9964).
pub const ALGORITHM: &str = "ML-DSA-65";

const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";

/// Writes `bytes` in base64url without padding (RFC 7515, Section 2).
pub fn base64url(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let group = chunk
            .iter()
            .fold(0u32, |group, &byte| group << 8 | u32::from(byte))
            << (8 * (3 - chunk.len()));
        for index in 0..=chunk.len() {
            out.push(ALPHABET[(group >> (18 - 6 * index) & 63) as usize] as char);
        }
    }
    out
}

/// Returns the bytes of exactly what [`base64url`] writes.
pub fn read_base64url(text: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(text.len() / 4 * 3 + 2);
    for chunk in text.as_bytes().chunks(4) {
        let mut group = 0u32;
        for character in chunk {
            group = group << 6 | ALPHABET.iter().position(|c| c == character)? as u32;
        }
        group <<= 6 * (4 - chunk.len());
        out.extend(&group.to_be_bytes()[1..chunk.len()]);
    }
    // Padding, a lone trailing character, and bits past the last byte each
    // spell the same bytes another way.
    (base64url(&out) == text).then_some(out)
}

/// Returns the JWS Signing Input of `payload` under [`PROTECTED`], which is
/// what the signature covers.
pub fn to_be_signed(payload: &[u8]) -> Vec<u8> {
    format!("{PROTECTED}.{}", base64url(payload)).into_bytes()
}

/// The members of a public key's JSON Web Key (RFC 9964), in the order of
/// their names.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Jwk {
    /// `alg`.
    pub alg: &'static str,
    /// `kty`.
    pub kty: &'static str,
    /// `pub`.
    pub public: String,
}

/// Returns the JSON Web Key of `key`, which a document carries as the `jwk`
/// of its `header`.
pub fn jwk(key: &PublicKey) -> Jwk {
    Jwk {
        alg: ALGORITHM,
        kty: KEY_TYPE,
        public: base64url(key),
    }
}

/// Signs `payload` and returns the `signature` member.
#[cfg(any(not(target_arch = "wasm32"), feature = "wasm-js"))]
pub fn sign(key: &crate::SigningKey, payload: &[u8]) -> Result<String, IdentityError> {
    Ok(base64url(&key.try_sign(&to_be_signed(payload))?))
}

/// The members of a document's signature, as the document holds them.
#[derive(Clone, Copy, Debug)]
pub struct Jws<'a> {
    /// `protected`.
    pub protected: &'a str,
    /// `kty` of `header.jwk`.
    pub key_type: &'a str,
    /// `alg` of `header.jwk`.
    pub algorithm: &'a str,
    /// `pub` of `header.jwk`.
    pub public_key: &'a str,
    /// `signature`.
    pub signature: &'a str,
}

impl Jws<'_> {
    /// Verifies the signature over `payload` and returns the identifier of
    /// the key in `header.jwk`. The protected header and the key both have
    /// to name ML-DSA-65.
    pub fn verify(&self, payload: &[u8]) -> Result<MlDsa65Did, IdentityError> {
        if self.protected != PROTECTED || self.key_type != KEY_TYPE || self.algorithm != ALGORITHM {
            return Err(IdentityError::UnsupportedAlgorithm);
        }
        let key: PublicKey = read_base64url(self.public_key)
            .and_then(|key| key.try_into().ok())
            .ok_or(IdentityError::InvalidLength)?;
        let signature = read_base64url(self.signature)
            .filter(|signature| signature.len() == SIGNATURE_LEN)
            .ok_or(IdentityError::InvalidLength)?;
        verify_signature(&key, &to_be_signed(payload), &signature)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_base64url_without_padding() {
        // The examples of RFC 4648, Section 10, without their padding.
        for (bytes, text) in [
            (&b""[..], ""),
            (b"f", "Zg"),
            (b"fo", "Zm8"),
            (b"foo", "Zm9v"),
            (b"foob", "Zm9vYg"),
            (b"fooba", "Zm9vYmE"),
            (b"foobar", "Zm9vYmFy"),
            (&[0xfb, 0xff, 0xfe], "-__-"),
        ] {
            assert_eq!(base64url(bytes), text);
            assert_eq!(read_base64url(text).as_deref(), Some(bytes));
        }
    }

    #[test]
    fn reads_no_other_spelling_of_base64url() {
        // Padding, the other alphabet, white space, a lone character, and
        // bits past the last byte.
        for text in ["Zg==", "+//+", "Zm 9v", "Zm9v\n", "Zm9vY", "Zh", "Zm9"] {
            assert_eq!(read_base64url(text), None, "{text}");
        }
    }

    #[test]
    fn writes_the_signing_input_rfc_7515_defines() {
        assert_eq!(
            read_base64url(PROTECTED).unwrap(),
            format!(r#"{{"alg":"{ALGORITHM}"}}"#).into_bytes()
        );
        assert_eq!(
            to_be_signed(b"foo"),
            format!("{PROTECTED}.Zm9v").into_bytes()
        );
        assert_eq!(to_be_signed(b""), format!("{PROTECTED}.").into_bytes());
    }
}
