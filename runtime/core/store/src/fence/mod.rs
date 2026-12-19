//! Signed freshness and consuming events for cross-space commits (XSPACE-33..36).
//! The host supplies authenticated space routing, admitted events, and the clock.
//! The basis names a durable batch in a restore generation. A mirror tracks
//! the space partition position covered by that batch.

#![forbid(unsafe_code)]

mod authority;
mod consume;
mod coordinator;

use std::collections::BTreeMap;

use crate::{binding, two_commit::SpaceId};

pub use authority::{
    AuthorityResponder, FenceConfirmation, FenceDependency, FenceRefusal, revocation_writer,
};
pub use consume::{
    AuthorityConsumer, SpendReceipt, SpendRequest, SpendResult, commit_with_spent_authority,
};
pub use coordinator::{FenceCoordinator, ReadMode, Submission, fenced_commit};

/// A failed admission, durable write, or post-sync readback.
#[derive(Debug)]
pub enum FenceError {
    Refused(FenceRefusal),
    MissingConfirmation,
    DuplicateSpace,
    UnexpectedConfirmation,
    UnknownAuthority,
    InvalidSignature,
    GenerationChanged,
    PositionBehind,
    RequestMismatch,
    Expired,
    InvalidSubmission,
    AlreadySpent,
    SigningFailed,
    DispatchFailed,
    Store(binding::Error),
    /// The batch already synced. Resolve its outcome before any retry.
    Readback {
        batch: u64,
        error: binding::Error,
    },
}

impl From<binding::Error> for FenceError {
    fn from(error: binding::Error) -> Self {
        Self::Store(error)
    }
}

impl std::fmt::Display for FenceError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Cross-space fence failed ({self:?})")
    }
}

impl std::error::Error for FenceError {}

/// Native identity operations supplied by the host that owns the signing key.
/// Use `fence_mldsa65!` to bind both operations to the core identity crate.
pub trait FenceIdentity {
    type Key;
    fn did(key: &Self::Key) -> &str;
    /// Returns the public key that `did` is derived from.
    fn public_key(key: &Self::Key) -> Vec<u8>;
    /// Returns the signature alone.
    fn sign(key: &Self::Key, payload: &[u8]) -> Option<Vec<u8>>;
    /// Verifies `signature` with `key`, which has to be the key `did` is
    /// derived from.
    fn verify(did: &str, key: &[u8], payload: &[u8], signature: &[u8]) -> bool;
}

/// Binds the native host's ML-DSA-65 implementation (IDENT-1). Deterministic
/// signatures allow a durable outcome to be returned byte for byte after
/// restart.
#[macro_export]
macro_rules! fence_mldsa65 {
    ($name:ident) => {
        struct $name;
        impl $crate::fence::FenceIdentity for $name {
            type Key = ::commonfabric_core_identity::SigningKey;

            fn did(key: &Self::Key) -> &str {
                key.did().as_str()
            }

            fn public_key(key: &Self::Key) -> Vec<u8> {
                key.public_key().to_vec()
            }

            fn sign(key: &Self::Key, payload: &[u8]) -> Option<Vec<u8>> {
                key.try_sign_bare_deterministic(payload)
                    .ok()
                    .map(|signature| signature.to_vec())
            }

            fn verify(did: &str, key: &[u8], payload: &[u8], signature: &[u8]) -> bool {
                key.try_into().is_ok_and(|key| {
                    ::commonfabric_core_identity::verify_signature(key, payload, signature)
                        .is_ok_and(|signer| signer.as_str() == did)
                })
            }
        }
    };
}

/// Trusted mapping from directory space identifiers to authority DIDs.
pub type AuthorityDids = BTreeMap<SpaceId, String>;

fn label_error(error: crate::labels::Error) -> binding::Error {
    binding::Error::Io(std::io::Error::other(error))
}

/// Frames the common portion of a statement with the expected authority DID.
fn statement(domain: &[u8], did: &str, space: SpaceId, generation: u64, position: u64) -> Vec<u8> {
    let mut bytes = domain.to_vec();
    bytes.extend((did.len() as u64).to_be_bytes());
    bytes.extend(did.as_bytes());
    bytes.extend(space);
    bytes.extend(generation.to_be_bytes());
    bytes.extend(position.to_be_bytes());
    bytes
}
