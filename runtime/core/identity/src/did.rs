//! Canonical peer DIDs shared by principals and spaces (IDENT-1).

use std::{fmt, str::FromStr, sync::LazyLock};

use num_bigint::BigUint;
use num_integer::Integer;
use sha2::{Digest, Sha256};

use crate::{IdentityError, PUBLIC_KEY_LEN, PublicKey};

/// Byte length of a canonical ASCII identifier.
pub const DID_LEN: usize = 57;

/// SHA-256 digest carried by a principal's multihash.
pub type PrincipalDigest = [u8; 32];

const PEER2: &str = "did:peer:2";
const PEER3: &str = "did:peer:3z";
const SHA256_HEADER: [u8; 2] = [0x12, 0x20];

/// Canonical wire identifier and its compact representation for lookups.
#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct MlDsa65Did {
    text: String,
    digest: PrincipalDigest,
}

impl MlDsa65Did {
    /// Returns the exact FIPS 204 context as text.
    pub fn as_str(&self) -> &str {
        &self.text
    }

    /// Returns the digest without the multihash header.
    pub fn digest(&self) -> PrincipalDigest {
        self.digest
    }

    /// Returns the compact representation stored in a principal row.
    pub fn to_bytes(&self) -> PrincipalDigest {
        self.digest()
    }

    /// Reconstructs a canonical DID from the digest held in a row.
    pub fn from_digest(digest: PrincipalDigest) -> Self {
        let mut hash = [0; 34];
        hash[..2].copy_from_slice(&SHA256_HEADER);
        hash[2..].copy_from_slice(&digest);
        let mut text = String::with_capacity(DID_LEN);
        text.push_str(PEER3);
        bs58::encode(hash).onto(&mut text).expect("growable string");
        Self { text, digest }
    }
}

impl FromStr for MlDsa65Did {
    type Err = IdentityError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let invalid = IdentityError::InvalidDid;
        if text.len() != DID_LEN || !text.starts_with("did:peer:3zQm") {
            return Err(invalid);
        }
        let mut hash = [0; 34];
        let size = bs58::decode(&text[PEER3.len()..])
            .onto(&mut hash)
            .map_err(|_| invalid)?;
        if size != hash.len() || hash[..2] != SHA256_HEADER {
            return Err(invalid);
        }
        let did = Self::from_digest(hash[2..].try_into().expect("SHA-256 digest"));
        if did.as_str() != text {
            return Err(invalid);
        }
        Ok(did)
    }
}

impl fmt::Display for MlDsa65Did {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl AsRef<str> for MlDsa65Did {
    fn as_ref(&self) -> &str {
        self.as_str()
    }
}

/// Validates a principal or space identifier before extracting its digest.
pub fn parse_mldsa65_did(text: &str) -> Result<PrincipalDigest, IdentityError> {
    Ok(text.parse::<MlDsa65Did>()?.digest())
}

/// Returns the single verification element in peer method 2.
pub fn did_peer2(key: &PublicKey) -> String {
    let mut tagged = [0; PUBLIC_KEY_LEN + 2];
    tagged[..2].copy_from_slice(&[0x91, 0x24]); // Multicodec 0x1211.
    tagged[2..].copy_from_slice(key);
    let mut text = String::from(PEER2);
    text.push_str(".Vz");
    append_tagged_key(&mut text, BigUint::from_bytes_be(&tagged));
    text
}

/// Hashes the peer method 2 suffix beginning at `.V` to produce method 3.
pub fn did_from_public_key(key: &PublicKey) -> MlDsa65Did {
    MlDsa65Did::from_digest(digest_from_public_key(key))
}

/// Returns the identifier digest directly for verification.
pub(super) fn digest_from_public_key(key: &PublicKey) -> PrincipalDigest {
    let long = did_peer2(key);
    Sha256::digest(&long.as_bytes()[PEER2.len()..]).into()
}

const ALPHABET: &[u8; 58] = b"123456789ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz";
const LEAF: usize = 9;

/// Divisors for splitting a tagged key into blocks of 9 × 2^i digits.
static POWERS: LazyLock<Vec<BigUint>> = LazyLock::new(|| {
    let mut powers = Vec::new();
    let mut divisor = BigUint::from(58_u64.pow(LEAF as u32));
    while divisor.bits() <= ((PUBLIC_KEY_LEN + 2) * 8) as u64 {
        let square = &divisor * &divisor;
        powers.push(divisor);
        divisor = square;
    }
    powers
});

/// Encodes the nonzero multicodec prefix and key by balanced division.
/// Only the most significant block can omit leading base58 zero digits.
fn append_tagged_key(text: &mut String, value: BigUint) {
    let mut digits = vec![b'1'; LEAF << POWERS.len()];
    write_digits(value, &POWERS, &mut digits);
    let padded = str::from_utf8(&digits).expect("base58btc alphabet is ASCII");
    text.push_str(padded.trim_start_matches('1'));
}

/// Writes a zero-padded block, splitting on powers of 58^9 so large
/// operands use the recursive division in num-bigint.
fn write_digits(value: BigUint, powers: &[BigUint], digits: &mut [u8]) {
    if value == BigUint::ZERO {
        return;
    }
    if let Some((divisor, rest)) = powers.split_last() {
        let (high, low) = value.div_rem(divisor);
        let (left, right) = digits.split_at_mut(digits.len() / 2);
        write_digits(high, rest, left);
        write_digits(low, rest, right);
    } else {
        let mut n = u64::try_from(value).expect("nine digits fit in a u64");
        for digit in digits.iter_mut().rev() {
            *digit = ALPHABET[(n % 58) as usize];
            n /= 58;
        }
    }
}
