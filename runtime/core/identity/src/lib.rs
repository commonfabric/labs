//! ML-DSA-65 identities for the compiled row core.
//! RULING-PENDING(IDENT-1) RULING-PENDING(IDENT-23)
//! A signature authenticates its signing key. A session determines its
//! acting principal separately when applying delegations (IDENT-4).
//!
//! Bare Wasm hosts supply a cryptographic RNG to
//! [`SigningKey::try_sign_with_rng`]. The `wasm-js` feature enables the
//! native convenience API through Web Crypto and wasm-bindgen.

#![forbid(unsafe_code)]

mod delegation;
mod did;
pub mod jose;
mod recovery_phrase;
pub mod releases;
pub use delegation::*;
pub use recovery_phrase::{
    RECOVERY_PHRASE_WORDS, RecoveryPhraseError, recovery_phrase_from_seed,
    seed_from_recovery_phrase,
};

use fips204::{
    ml_dsa_65,
    traits::{KeyGen, SerDes, Signer, Verifier},
};
use hkdf::Hkdf;
use sha2::Sha256;
use thiserror::Error;
use zeroize::Zeroizing;

pub use commonfabric_core_cose as cose;
pub use did::{
    DID_LEN, MlDsa65Did, PrincipalDigest, did_from_public_key, did_peer2, parse_mldsa65_did,
};

/// RULING-PENDING(IDENT-2) The same identifier type names all principals.
/// The verifier never infers a person's, profile's or service's kind.
pub type MlDsaDid = MlDsa65Did;

/// Length of FIPS 204 `pkEncode` in bytes.
pub const PUBLIC_KEY_LEN: usize = ml_dsa_65::PK_LEN;

/// Length of FIPS 204 `sigEncode` in bytes.
pub const SIGNATURE_LEN: usize = ml_dsa_65::SIG_LEN;

// The encoding of a record and the algorithm agree on both sizes.
const _: () = assert!(PUBLIC_KEY_LEN == cose::KEY_BYTES && SIGNATURE_LEN == cose::SIGNATURE_BYTES);

/// Length in bytes of an old-style proof: the public key followed by the
/// signature.
pub const PRINCIPAL_SIGNATURE_LEN: usize = PUBLIC_KEY_LEN + SIGNATURE_LEN;

/// Maximum number of signed links presented at session opening.
pub const MAX_DELEGATION_CHAIN_LEN: usize = 4;

/// Minimum byte budget for fields carrying a complete `open` (IDENT-23).
/// Five signatures and their keys use 26,305 bytes. Reserve as much again for statements,
/// identifiers and framing, rounding up to a power of two (65,536 bytes).
pub const MIN_FOUR_DELEGATION_OPEN_BYTES: usize =
    (2 * (MAX_DELEGATION_CHAIN_LEN + 1) * (SIGNATURE_LEN + PUBLIC_KEY_LEN)).next_power_of_two();

/// Encoded verification key, FIPS 204 `pkEncode`.
pub type PublicKey = [u8; PUBLIC_KEY_LEN];

/// An old-style proof: a signer's public key followed by its signature, as
/// [`SigningKey::try_sign_hybrid`] makes it.
pub type PrincipalSignature = [u8; PRINCIPAL_SIGNATURE_LEN];

/// An ML-DSA-65 signature alone, FIPS 204 `sigEncode`.
pub type Signature = [u8; SIGNATURE_LEN];

/// Identity failures contain no key material or payload bytes.
#[derive(Clone, Copy, Debug, Eq, Error, PartialEq)]
pub enum IdentityError {
    /// Noncanonical, unauthorized, expired, or revoked statement.
    #[error("invalid delegation or revocation")]
    InvalidDelegation,

    /// Malformed or discontinuous publication or upgrade record.
    #[error("invalid release statement")]
    InvalidStatement,

    /// The identifier failed canonical peer method 3 parsing.
    #[error("invalid ML-DSA-65 DID")]
    InvalidDid,

    /// The proof cannot hold exactly one key and signature.
    #[error("invalid principal signature length")]
    InvalidLength,

    /// The embedded public key belongs to another identifier.
    #[error("principal and signature key differ")]
    KeyMismatch,

    /// The proof failed FIPS 204 verification.
    #[error("invalid principal signature")]
    InvalidSignature,

    /// The hybrid identity namespace is reserved for binding statements.
    #[error("unsupported identity statement")]
    UnsupportedStatement,

    /// The host could not supply cryptographic randomness.
    #[error("identity randomness unavailable")]
    RandomnessUnavailable,

    /// Signing exhausted the FIPS 204 implementation's attempt limit.
    #[error("ML-DSA-65 signing failed")]
    SigningFailed,

    /// The protected header of a signature, or its key, does not name
    /// ML-DSA-65 and nothing else.
    #[error("unsupported signature algorithm")]
    UnsupportedAlgorithm,
}

/// Derives the FIPS 204 key generation seed ξ from an identity seed.
pub fn derive_xi(seed: &[u8; 32]) -> [u8; 32] {
    derive(seed, b"commonfabric/identity/mldsa65", "")
}

/// Derives an independent identity seed for a UTF-8 name.
pub fn derive_child_seed(seed: &[u8; 32], name: &str) -> [u8; 32] {
    derive(seed, b"commonfabric/identity/derive/", name)
}

/// Derives a 32-byte secret for a UTF-8 label.
pub fn derive_secret(seed: &[u8; 32], label: &str) -> [u8; 32] {
    derive(seed, b"commonfabric/identity/secret/", label)
}

fn derive(seed: &[u8; 32], domain: &[u8], name: &str) -> [u8; 32] {
    let mut result = [0; 32];
    Hkdf::<Sha256>::new(Some(&[]), seed)
        .expand_multi_info(&[domain, name.as_bytes()], &mut result)
        .expect("one SHA-256 block fits HKDF");
    result
}

/// Public key paired with its canonical identifier.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PrincipalKey {
    public_key: PublicKey,
    did: MlDsa65Did,
}

impl PrincipalKey {
    /// Derives the identifier locally from the encoded public key.
    pub fn from_public_key(public_key: PublicKey) -> Self {
        Self {
            did: did_from_public_key(&public_key),
            public_key,
        }
    }

    /// Returns the FIPS 204 public key bytes.
    pub fn public_key(&self) -> &PublicKey {
        &self.public_key
    }

    /// Returns the identifier that names this key.
    pub fn did(&self) -> &MlDsa65Did {
        &self.did
    }
}

/// A local signer, identified by its own public key.
pub struct SigningKey {
    #[cfg(not(target_arch = "wasm32"))]
    redaction: Zeroizing<[u8; 32]>,
    private: Box<ml_dsa_65::PrivateKey>,
    principal_key: PrincipalKey,
}

impl SigningKey {
    /// Generates a fresh signer using the host's random source.
    #[cfg(any(not(target_arch = "wasm32"), feature = "wasm-js"))]
    pub fn generate() -> Result<Self, IdentityError> {
        let seed = random_bytes()?;
        Ok(Self::from_seed(&seed))
    }

    /// Expands an identity seed after deriving ξ by HKDF-SHA-256.
    pub fn from_seed(seed: &[u8; 32]) -> Self {
        let xi = Zeroizing::new(derive_xi(seed));
        let (public, private) = ml_dsa_65::KG::keygen_from_seed(&xi);
        Self {
            #[cfg(not(target_arch = "wasm32"))]
            redaction: Zeroizing::new(derive_secret(seed, "cf-host-redaction-v1")),
            private: Box::new(private),
            principal_key: PrincipalKey::from_public_key(public.into_bytes()),
        }
    }

    /// Deployment-local key for opaque CLIENT-89 commitments.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn redaction_key(&self) -> &[u8; 32] {
        &self.redaction
    }

    /// Returns the signer's public identity for provisioning.
    pub fn principal_key(&self) -> &PrincipalKey {
        &self.principal_key
    }

    /// Returns the public key carried in each proof.
    pub fn public_key(&self) -> &PublicKey {
        self.principal_key.public_key()
    }

    /// Returns the signer's identifier, which is derived from its public key.
    pub fn did(&self) -> &MlDsa65Did {
        self.principal_key.did()
    }

    /// Signs with fresh randomness, propagating host and signing errors.
    /// Returns the signature alone: a message carries the key apart from it.
    #[cfg(any(not(target_arch = "wasm32"), feature = "wasm-js"))]
    pub fn try_sign(&self, payload: &[u8]) -> Result<Signature, IdentityError> {
        let randomness = random_bytes()?;
        self.raw_signature(payload, &randomness, &[])
    }

    /// Signs with fresh randomness from a host-supplied cryptographic RNG.
    pub fn try_sign_with_rng(
        &self,
        payload: &[u8],
        rng: &mut (impl fips204::CryptoRng + fips204::RngCore),
    ) -> Result<Signature, IdentityError> {
        let mut bytes = Zeroizing::new([0; 32]);
        rng.try_fill_bytes(&mut bytes[..])
            .map_err(|_| IdentityError::RandomnessUnavailable)?;
        self.raw_signature(payload, &bytes, &[])
    }

    /// Signs reproducibly for protocols requiring byte-identical signatures.
    pub fn try_sign_deterministic(&self, payload: &[u8]) -> Result<Signature, IdentityError> {
        self.raw_signature(payload, &[0; 32], &[])
    }

    /// Signs `statement` as a `COSE_Sign1` does: the signature covers the
    /// `Sig_structure` of a `COSE_Sign1` whose payload is `statement`, so
    /// what is signed names the algorithm. Returns the signature alone, which
    /// [`verify_cose`] checks. A statement that a client or a store reads is
    /// signed this way, whether the `COSE_Sign1` travels with it or not. A
    /// JSON document is signed as a JSON Web Signature instead, and the
    /// handshake between two peers signs its transcript directly. Returns an error for a statement in the reserved
    /// namespace, as [`SigningKey::try_sign`] does: the `Sig_structure`
    /// around the statement would otherwise hide its first bytes from that
    /// check.
    #[cfg(any(not(target_arch = "wasm32"), feature = "wasm-js"))]
    pub fn try_sign_cose(&self, statement: &[u8]) -> Result<Signature, IdentityError> {
        check_payload(statement)?;
        self.try_sign(&cose::to_be_signed(statement))
    }

    /// Signs `statement` and returns the tagged `COSE_Sign1` with a detached
    /// payload, which [`verify_sign1`] checks.
    #[cfg(any(not(target_arch = "wasm32"), feature = "wasm-js"))]
    pub fn try_sign1(&self, statement: &[u8]) -> Result<Vec<u8>, IdentityError> {
        Ok(cose::sign1(&self.try_sign_cose(statement)?))
    }

    /// Makes an old-style proof: one signed in the ML-DSA context of this
    /// key's DID, with the public key ahead of the signature. Every
    /// statement of this runtime is signed under the empty context and
    /// carries its key apart from the signature. A service that still
    /// verifies the old style needs this.
    #[cfg(any(not(target_arch = "wasm32"), feature = "wasm-js"))]
    pub fn try_sign_hybrid(&self, payload: &[u8]) -> Result<PrincipalSignature, IdentityError> {
        let randomness = random_bytes()?;
        self.proof(payload, &randomness, self.did().as_str().as_bytes())
    }

    /// Signs as [`SigningKey::try_sign_hybrid`] does, reproducibly.
    pub fn try_sign_hybrid_deterministic(
        &self,
        payload: &[u8],
    ) -> Result<PrincipalSignature, IdentityError> {
        self.proof(payload, &[0; 32], self.did().as_str().as_bytes())
    }

    /// Every statement of this runtime is signed under the empty ML-DSA
    /// context. The algorithm binds a signature to the key that made it, and
    /// a verifier derives the signer's DID from that key.
    fn raw_signature(
        &self,
        payload: &[u8],
        randomness: &[u8; 32],
        context: &[u8],
    ) -> Result<Signature, IdentityError> {
        check_payload(payload)?;
        self.private
            .try_sign_with_seed(randomness, payload, context)
            .map_err(|_| IdentityError::SigningFailed)
    }

    /// Packages an old-style proof.
    fn proof(
        &self,
        payload: &[u8],
        randomness: &[u8; 32],
        context: &[u8],
    ) -> Result<PrincipalSignature, IdentityError> {
        let signature = self.raw_signature(payload, randomness, context)?;
        let mut proof = [0; PRINCIPAL_SIGNATURE_LEN];
        proof[..PUBLIC_KEY_LEN].copy_from_slice(self.public_key());
        proof[PUBLIC_KEY_LEN..].copy_from_slice(&signature);
        Ok(proof)
    }
}

#[cfg(any(not(target_arch = "wasm32"), feature = "wasm-js"))]
fn random_bytes() -> Result<Zeroizing<[u8; 32]>, IdentityError> {
    let mut bytes = Zeroizing::new([0; 32]);
    getrandom::fill(&mut bytes[..]).map_err(|_| IdentityError::RandomnessUnavailable)?;
    Ok(bytes)
}

/// Reserves the hybrid identity domain for unsupported statements.
fn check_payload(payload: &[u8]) -> Result<(), IdentityError> {
    if payload.starts_with(b"commonfabric/identity/") {
        return Err(IdentityError::UnsupportedStatement);
    }
    Ok(())
}

/// Counts calls at the cryptographic boundary in isolated measurements.
#[cfg(feature = "measure")]
pub static VERIFICATIONS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// Verifies an old-style proof: one signed in the ML-DSA context of the
/// signer's DID with the public key ahead of the signature, as
/// [`SigningKey::try_sign_hybrid`] makes it. No statement this runtime makes
/// is signed that way. A server verifies one that the earlier version of a
/// record's format stored ([`Form::Earlier`]). Returns the embedded key only
/// after checking it against the DID.
pub fn verify_hybrid_signature(
    did: &str,
    payload: &[u8],
    signature_bytes: &[u8],
) -> Result<PublicKey, IdentityError> {
    let digest = parse_mldsa65_did(did)?;
    let proof: &PrincipalSignature = signature_bytes
        .try_into()
        .map_err(|_| IdentityError::InvalidLength)?;
    check_payload(payload)?;
    let (key, signature) = proof.split_at(PUBLIC_KEY_LEN);
    let key: PublicKey = key.try_into().expect("fixed public key length");
    if did::digest_from_public_key(&key) != digest {
        return Err(IdentityError::KeyMismatch);
    }
    verify_in_context(&key, payload, signature, did.as_bytes())?;
    Ok(key)
}

/// How a signed record is laid out, and what its signature covers.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Form {
    /// A `COSE_Sign1` that carries the statement, and then the signer's key.
    /// The signature is made under the empty context.
    #[default]
    Current,
    /// What the earlier version of the format wrote: the statement under its
    /// earlier purpose, then the signer's key and the signature, which was
    /// made in the ML-DSA context of the signer's identifier. A server reads
    /// one from its own store or from another server's, and takes none that
    /// a client presents.
    Earlier,
}

/// Verifies the signature of a record in `form` over `covered`, with the
/// key that `signer` has to be derived from.
pub(crate) fn verify_record(
    form: Form,
    signer: &MlDsa65Did,
    key: &PublicKey,
    covered: &[u8],
    signature: &[u8],
) -> Result<(), IdentityError> {
    match form {
        Form::Current => {
            // The key travels apart from the signed bytes, so it has to be
            // the one the signer's identifier is derived from.
            if did_from_public_key(key) != *signer {
                return Err(IdentityError::KeyMismatch);
            }
            verify_signature(key, covered, signature)?;
        }
        Form::Earlier => {
            verify_hybrid_signature(signer.as_str(), covered, &[&key[..], signature].concat())?;
        }
    }
    Ok(())
}

/// Says once that this process read a record of the earlier version, which
/// is verified as that version was signed.
pub(crate) fn note_earlier() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        eprintln!(
            "warning: read statements that an earlier build stored, signed in the ML-DSA \
             context of their signers' identifiers, and verified them that way"
        );
    });
}

/// Reports why a record was refused, where the reason is that an earlier
/// build wrote it: in an earlier version, signed in the ML-DSA context of
/// its signer's identifier. The record stays refused.
pub fn warn_old_style(record: &str) {
    eprintln!(
        "Refused {record}: an earlier build signed it in the ML-DSA context of its signer's identifier"
    );
}

/// Computes SHA-256 over a canonical interaction transcript.
pub fn sha256(bytes: &[u8]) -> [u8; 32] {
    use sha2::Digest;
    Sha256::digest(bytes).into()
}

/// SPACE-1 compact route for a full space identifier.
pub fn space_digest(space_id: &[u8]) -> [u8; 32] {
    sha256(&[b"cf-space-id-v2\0".as_slice(), space_id].concat())
}

/// CONN-26 binds a connection challenge to the authenticated device key.
pub fn session_anchor(
    server_did: &str,
    challenge: &[u8; 16],
    client: &[u8; 16],
    key: &PublicKey,
) -> [u8; 32] {
    sha256(
        &[
            b"cf-session-v2\0".as_slice(),
            server_did.as_bytes(),
            challenge,
            client,
            key,
        ]
        .concat(),
    )
}

/// HMAC-SHA256 truncated to its first 128 bits for transport and span tokens.
pub fn mac128(key: &[u8; 32], bytes: &[u8]) -> [u8; 16] {
    // RFC 5869 Extract is exactly HMAC(salt, input).
    let (tag, _) = Hkdf::<Sha256>::extract(Some(key), bytes);
    tag[..16].try_into().unwrap()
}

/// Verifies a key-indexed session signature with the authenticated slot's
/// key. The signature covers the `Sig_structure` of a `COSE_Sign1` whose
/// detached payload is `payload`, so what is signed names the algorithm.
pub fn verify_indexed(
    key: &PublicKey,
    expected_slot: u16,
    slot: u16,
    payload: &[u8],
    signature: &[u8],
) -> Result<(), IdentityError> {
    if slot != expected_slot {
        return Err(IdentityError::KeyMismatch);
    }
    verify_cose(key, payload, signature)?;
    Ok(())
}

/// Verifies what [`SigningKey::try_sign_cose`] made: a signature over the
/// `Sig_structure` of a `COSE_Sign1` whose payload is `statement`. Returns
/// the identifier of the key. Returns an error for a statement in the
/// reserved namespace.
pub fn verify_cose(
    key: &PublicKey,
    statement: &[u8],
    signature: &[u8],
) -> Result<MlDsa65Did, IdentityError> {
    check_payload(statement)?;
    verify_signature(key, &cose::to_be_signed(statement), signature)
}

/// Verifies what [`SigningKey::try_sign1`] made: a tagged `COSE_Sign1` with
/// a detached payload, over `statement`. Returns the identifier of the key.
pub fn verify_sign1(
    key: &PublicKey,
    statement: &[u8],
    sign1: &[u8],
) -> Result<MlDsa65Did, IdentityError> {
    let signature = cose::read_sign1(sign1).ok_or(IdentityError::InvalidSignature)?;
    verify_cose(key, statement, signature)
}

/// Returns the thumbprint of `key` (RFC 9679): the SHA-256 digest of its
/// `COSE_Key` with the required members alone. It names a key where a message
/// refers to one without carrying it. A principal's identifier is a different
/// digest of the same key, which [`did_from_public_key`] returns.
pub fn key_thumbprint(key: &PublicKey) -> [u8; 32] {
    sha256(&cose::cose_key(key))
}

/// Verifies a raw signature with a key that travels apart from it, and
/// returns that key's identifier.
pub fn verify_signature(
    key: &PublicKey,
    payload: &[u8],
    signature: &[u8],
) -> Result<MlDsa65Did, IdentityError> {
    verify_in_context(key, payload, signature, &[])?;
    Ok(did_from_public_key(key))
}

fn verify_in_context(
    key: &PublicKey,
    payload: &[u8],
    signature: &[u8],
    context: &[u8],
) -> Result<(), IdentityError> {
    check_payload(payload)?;
    let signature = signature
        .try_into()
        .map_err(|_| IdentityError::InvalidLength)?;
    let public =
        ml_dsa_65::PublicKey::try_from_bytes(*key).map_err(|_| IdentityError::InvalidSignature)?;
    #[cfg(feature = "measure")]
    VERIFICATIONS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    if !public.verify(payload, signature, context) {
        return Err(IdentityError::InvalidSignature);
    }
    Ok(())
}
