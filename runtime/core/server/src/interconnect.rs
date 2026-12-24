//! The host's end of the router interconnect, `cf-crrt/1`: one mutually
//! authenticated QUIC connection from each router, carrying one
//! bidirectional stream per routed session.
//!
//! A router authenticates its client's `open`
//! ([`crate::lifecycle::chain::verify_routed_open`]) and opens a stream for
//! each space the client reaches on this host. It starts the stream with a
//! [`StreamOpenHeader`] naming the client's principal, the space and the
//! epoch the router believes the host serves it at. The host serves the
//! stream as one session of that principal acting as itself, confined to
//! that space, and only while its [`InterconnectGate`] admits the space at
//! that epoch. The host trusts the header because only a router holding a
//! certificate from the configured client roots can connect. The streams of
//! one client session share the identifiers the host has sent it, so a
//! client can send a space a reference it received from another space.
//!
//! After the header each direction is a sequence of frames, a `u32`
//! little-endian length and then that many bytes. Towards the host a frame
//! is one CRAB v1 message. Towards the router it is a [`HostMsg`]: a CRAB
//! message, or a refusal of the whole stream, which is the stream's last
//! frame. A CRAB `closing` with the reason `authority` is also a last frame:
//! a delegation of the session is revoked, so the client's whole session is
//! over. The layout is the one `cf-crab-wire`'s `link` module defines on
//! the router.

use std::{
    collections::BTreeMap,
    io,
    net::SocketAddr,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard, PoisonError, Weak},
};

use commonfabric_core_abi::peer;
use commonfabric_core_identity::MlDsa65Did;
use commonfabric_core_protocol::session::{ClientKind, CoreSupport};
use commonfabric_core_store::events::PrincipalId;
use futures_util::future::BoxFuture;
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt},
    sync::watch,
};

pub use crate::protocol::MAX_FRAME_BYTES;
pub use commonfabric_core_store::history::RewindReport;

/// The ALPN protocol of the interconnect.
pub const ALPN: &[u8] = b"cf-crrt/1";

/// The magic and version that start every stream.
pub const STREAM_MAGIC: &[u8; 5] = b"CRRT\x01";

/// The largest frame towards the router: a CRAB message and its tag.
pub const MAX_HOST_FRAME: usize = MAX_FRAME_BYTES + 1;

/// The QUIC application error code with which the host stops reading a
/// stream it refused or could not serve.
pub const REFUSED: u32 = 1;

/// The bytes before a header's space identifier.
const FIXED_HEADER: usize = 62;

const TAG_CRAB: u8 = 0;
const TAG_STALE_EPOCH: u8 = 1;
const TAG_GATE_CLOSED: u8 = 2;

/// Why bytes are not a well-formed interconnect header or frame.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WireError {
    /// The bytes end before the header or frame does.
    Truncated,
    /// The stream does not start with [`STREAM_MAGIC`].
    Magic,
    /// The space is not a canonical space DID.
    Space,
    /// A frame is longer than its direction allows.
    Oversized,
    /// A host frame's tag or refusal is malformed.
    HostFrame,
    /// A header extension is malformed, or its session binding names a key
    /// that is not the principal's.
    Extension,
}

impl std::fmt::Display for WireError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Truncated => "Truncated interconnect header or frame",
            Self::Magic => "Not a `CRRT\\x01` stream",
            Self::Space => "Stream space is not a canonical space DID",
            Self::Oversized => "Oversized interconnect frame",
            Self::HostFrame => "Malformed host frame",
            Self::Extension => "Malformed interconnect header extension",
        })
    }
}

impl std::error::Error for WireError {}

impl From<WireError> for io::Error {
    fn from(error: WireError) -> Self {
        let kind = match error {
            WireError::Truncated => io::ErrorKind::UnexpectedEof,
            _ => io::ErrorKind::InvalidData,
        };
        io::Error::new(kind, error)
    }
}

/// The header extension carrying a [`SessionBinding`].
pub const EXTENSION_BINDING: u8 = 1;
/// The header extension carrying a client ML-DSA-65 proof-of-possession
/// payload proving the client holding the session signer's private key bound
/// the session: either a direct detached signature
/// ([`commonfabric_core_identity::SIGNATURE_LEN`] bytes over
/// [`SessionBinding::proof_bytes`]) or an `OPN1` `Control::Open` proof
/// ([`BINDING_PROOF_OPEN_MAGIC`]).
pub const EXTENSION_BINDING_PROOF: u8 = 2;
/// The header extension carrying the client's [`ClientKind`] (`Engine`
/// capabilities when present; absent means [`ClientKind::Row`]).
pub const EXTENSION_CLIENT_KIND: u8 = 3;
/// The header extension carrying a delegated or scoped session's chain,
/// optional scope, and optional `reads_for` grant ([`SessionDelegation`]).
pub const EXTENSION_DELEGATION: u8 = 4;
/// Magic prefix for an [`EXTENSION_BINDING_PROOF`] carrying the client's
/// signed `Control::Open` proof (`router_did`, `authority`, `challenge_nonce`,
/// `client_nonce`, detached ML-DSA-65 signature).
pub const BINDING_PROOF_OPEN_MAGIC: &[u8; 4] = b"OPN1";
/// Maximum number of format or profile entries in [`EXTENSION_CLIENT_KIND`].
pub const MAX_CLIENT_KIND_ENTRIES: usize = 256;
/// Maximum byte length of a single raw delegation, scope, or `reads_for`
/// entry in [`EXTENSION_DELEGATION`].
pub const MAX_DELEGATION_BYTES: usize = 65_536;
/// The most extensions a header carries, and the largest single extension.
pub const MAX_EXTENSIONS: usize = 8;
pub const MAX_EXTENSION_BYTES: usize = 65_536;
/// The largest encoded [`StreamOpenHeader`] accepted on the wire.
pub const MAX_HEADER_BYTES: usize = 96 * 1024;
const BINDING_BYTES: usize = 2 + 32 + 8 + commonfabric_core_identity::PUBLIC_KEY_LEN;
const BINDING_PROOF_DOMAIN: &[u8] = b"cf-crrt-binding-v1\0";
const OPEN_NONCE_LEN: usize = 16;

/// Raw delegation material carried in [`EXTENSION_DELEGATION`] for a routed
/// delegated or scoped session.
#[derive(Clone, Debug, Default, Eq, Hash, PartialEq)]
pub struct SessionDelegation {
    /// Encoded `Delegation` links (`0..=MAX_DELEGATION_CHAIN_LEN`), ordered
    /// from issuer to session signer. Each carries its issuer's key, as
    /// `Delegation::encode` writes it, where an `open` carries the link
    /// without it.
    pub chain: Vec<Vec<u8>>,
    /// Optional raw encoded `Scope` narrowing the session's authority.
    pub scope: Option<Vec<u8>>,
    /// Optional encoded `ReadDelegation` (`reads_for`) grant, with its
    /// issuer's key as for `chain`.
    pub reads_for: Option<Vec<u8>>,
}

impl SessionDelegation {
    /// Encodes the delegation material into [`EXTENSION_DELEGATION`] wire
    /// format, validating chain length (`<= MAX_DELEGATION_CHAIN_LEN`),
    /// per-entry bounds (`<= MAX_DELEGATION_BYTES`), and total encoded length
    /// (`<= MAX_DELEGATION_BYTES`).
    pub fn encode(&self) -> Result<Vec<u8>, WireError> {
        if self.chain.len() > commonfabric_core_identity::MAX_DELEGATION_CHAIN_LEN {
            return Err(WireError::Extension);
        }
        let mut out = Vec::new();
        out.push(u8::try_from(self.chain.len()).map_err(|_| WireError::Extension)?);
        let push_blob = |out: &mut Vec<u8>, blob: &[u8]| -> Result<(), WireError> {
            if blob.len() > MAX_DELEGATION_BYTES {
                return Err(WireError::Extension);
            }
            let len = u32::try_from(blob.len()).map_err(|_| WireError::Extension)?;
            if out
                .len()
                .checked_add(4)
                .and_then(|n| n.checked_add(blob.len()))
                .is_none_or(|total| total > MAX_DELEGATION_BYTES)
            {
                return Err(WireError::Extension);
            }
            out.extend_from_slice(&len.to_le_bytes());
            out.extend_from_slice(blob);
            Ok(())
        };
        for link in &self.chain {
            push_blob(&mut out, link)?;
        }
        match &self.scope {
            Some(scope) => {
                out.push(1);
                push_blob(&mut out, scope)?;
            }
            None => out.push(0),
        }
        match &self.reads_for {
            Some(reads_for) => {
                out.push(1);
                push_blob(&mut out, reads_for)?;
            }
            None => out.push(0),
        }
        if out.len() > MAX_DELEGATION_BYTES {
            return Err(WireError::Extension);
        }
        Ok(out)
    }

    /// Decodes [`EXTENSION_DELEGATION`] wire bytes, rejecting oversized entries,
    /// invalid flags, and trailing bytes.
    pub fn decode(bytes: &[u8]) -> Result<Self, WireError> {
        if bytes.len() > MAX_DELEGATION_BYTES {
            return Err(WireError::Extension);
        }
        let mut pos = 0usize;
        let take = |pos: &mut usize, n: usize| -> Result<&[u8], WireError> {
            let end = pos.checked_add(n).ok_or(WireError::Extension)?;
            let slice = bytes.get(*pos..end).ok_or(WireError::Extension)?;
            *pos = end;
            Ok(slice)
        };
        let take_blob = |pos: &mut usize| -> Result<Vec<u8>, WireError> {
            let len = u32::from_le_bytes(take(pos, 4)?.try_into().expect("4 bytes")) as usize;
            if len > MAX_DELEGATION_BYTES {
                return Err(WireError::Extension);
            }
            Ok(take(pos, len)?.to_vec())
        };
        let chain_len = usize::from(take(&mut pos, 1)?[0]);
        if chain_len > commonfabric_core_identity::MAX_DELEGATION_CHAIN_LEN {
            return Err(WireError::Extension);
        }
        let mut chain = Vec::with_capacity(chain_len);
        for _ in 0..chain_len {
            chain.push(take_blob(&mut pos)?);
        }
        let scope = match take(&mut pos, 1)?[0] {
            0 => None,
            1 => Some(take_blob(&mut pos)?),
            _ => return Err(WireError::Extension),
        };
        let reads_for = match take(&mut pos, 1)?[0] {
            0 => None,
            1 => Some(take_blob(&mut pos)?),
            _ => return Err(WireError::Extension),
        };
        if pos != bytes.len() {
            return Err(WireError::Extension);
        }
        Ok(Self {
            chain,
            scope,
            reads_for,
        })
    }
}

fn encode_engine_capabilities(core: &CoreSupport) -> Vec<u8> {
    let mut out = Vec::with_capacity(1 + 4 + core.formats.len() * 4 + 4 + core.profiles.len() * 32);
    out.push(1);
    out.extend(
        u32::try_from(core.formats.len())
            .expect("formats length fits in u32")
            .to_le_bytes(),
    );
    for &format in &core.formats {
        out.extend(format.to_le_bytes());
    }
    out.extend(
        u32::try_from(core.profiles.len())
            .expect("profiles length fits in u32")
            .to_le_bytes(),
    );
    for profile in &core.profiles {
        out.extend_from_slice(profile);
    }
    out
}

fn decode_client_kind_extension(bytes: &[u8]) -> Result<ClientKind, WireError> {
    let mut pos = 0usize;
    let take = |pos: &mut usize, n: usize| -> Result<&[u8], WireError> {
        let end = pos.checked_add(n).ok_or(WireError::Extension)?;
        let slice = bytes.get(*pos..end).ok_or(WireError::Extension)?;
        *pos = end;
        Ok(slice)
    };
    if take(&mut pos, 1)?[0] != 1 {
        return Err(WireError::Extension);
    }
    let formats_len = u32::from_le_bytes(take(&mut pos, 4)?.try_into().expect("4 bytes")) as usize;
    if formats_len > MAX_CLIENT_KIND_ENTRIES {
        return Err(WireError::Extension);
    }
    let mut formats = Vec::with_capacity(formats_len);
    for _ in 0..formats_len {
        formats.push(u32::from_le_bytes(
            take(&mut pos, 4)?.try_into().expect("4 bytes"),
        ));
    }
    let profiles_len = u32::from_le_bytes(take(&mut pos, 4)?.try_into().expect("4 bytes")) as usize;
    if profiles_len > MAX_CLIENT_KIND_ENTRIES {
        return Err(WireError::Extension);
    }
    let mut profiles = Vec::with_capacity(profiles_len);
    for _ in 0..profiles_len {
        profiles.push(take(&mut pos, 32)?.try_into().expect("32 bytes"));
    }
    if pos != bytes.len() {
        return Err(WireError::Extension);
    }
    Ok(ClientKind::Engine(CoreSupport { formats, profiles }))
}

/// Structural, cryptographic, and time-validity verification of
/// [`EXTENSION_DELEGATION`] material against `signer_did` and
/// `header_principal`. Revocation policy, deployment duration caps, and the
/// server each delegation names are not checked here; those are enforced
/// during session admission in
/// `Deployment::admit_routed` via `chain::verify_delegated`.
fn verify_delegation_material(
    header_principal: PrincipalId,
    signer_did: &MlDsa65Did,
    delegation: &SessionDelegation,
    time: u64,
) -> Result<(), WireError> {
    let stated = delegation
        .scope
        .as_deref()
        .map(commonfabric_core_identity::Scope::decode)
        .transpose()
        .map_err(|_| WireError::Extension)?;
    if delegation.chain.len() > commonfabric_core_identity::MAX_DELEGATION_CHAIN_LEN {
        return Err(WireError::Extension);
    }
    let links = delegation
        .chain
        .iter()
        .map(|bytes| commonfabric_core_identity::Delegation::decode(bytes))
        .collect::<Result<Vec<_>, _>>()
        .map_err(|_| WireError::Extension)?;
    let authority =
        commonfabric_core_identity::verify_chain(&links, signer_did, stated.as_ref(), time, |_| {
            false
        })
        .map_err(|_| WireError::Extension)?;
    if PrincipalId(authority.principal.digest()) != header_principal {
        return Err(WireError::Extension);
    }
    if let Some(reads_for_bytes) = delegation.reads_for.as_deref() {
        let grant = commonfabric_core_identity::ReadDelegation::decode(reads_for_bytes)
            .map_err(|_| WireError::Extension)?;
        let mut actor = authority.clone();
        actor.principal = authority.issuer.clone();
        actor
            .verify_reads_for(&grant, time, |_| false)
            .map_err(|_| WireError::Extension)?;
    }
    Ok(())
}

/// What a router's client signed its session to (CONN-26), when the
/// router welcomed it with `d52-compact`: the session slot and anchor of
/// the router's handshake, how long a reviewed render stays valid, and the
/// key that signed the `open`. For direct sessions (`EXTENSION_DELEGATION`
/// absent), `public_key`'s digest equals `header.principal`; for delegated
/// sessions (`EXTENSION_DELEGATION` present), `public_key` is the delegate
/// signer key and the delegation chain connects that signer to
/// `header.principal`. The host verifies what the client signs against it,
/// as it would for a client it had welcomed itself.
#[derive(Clone, Eq, Hash, PartialEq)]
pub struct SessionBinding {
    pub slot: u16,
    pub anchor: [u8; 32],
    pub render_validity_ms: u64,
    pub public_key: Box<commonfabric_core_identity::PublicKey>,
}

impl SessionBinding {
    /// Canonical bytes a client signs with its ML-DSA-65 key to prove
    /// possession of `principal`'s private key for this session binding.
    pub fn proof_bytes(&self, principal: PrincipalId) -> Vec<u8> {
        let mut out = Vec::with_capacity(BINDING_PROOF_DOMAIN.len() + 32 + BINDING_BYTES);
        out.extend_from_slice(BINDING_PROOF_DOMAIN);
        out.extend_from_slice(&principal.0);
        out.extend_from_slice(&self.slot.to_le_bytes());
        out.extend_from_slice(&self.anchor);
        out.extend_from_slice(&self.render_validity_ms.to_le_bytes());
        out.extend_from_slice(self.public_key.as_slice());
        out
    }

    /// Produces the detached ML-DSA-65 proof-of-possession signature
    /// (`SIGNATURE_LEN` bytes) carried in [`EXTENSION_BINDING_PROOF`].
    pub fn sign_proof(
        &self,
        key: &commonfabric_core_identity::SigningKey,
    ) -> crate::HostResult<Vec<u8>> {
        let principal = PrincipalId(key.did().digest());
        Ok(key.try_sign_cose(&self.proof_bytes(principal))?.to_vec())
    }

    /// Encodes a client's ML-DSA-65 `Control::Open` proof in `OPN1` format for
    /// [`EXTENSION_BINDING_PROOF`], matching `cf-crab-wire::auth::encode_open_binding_proof`.
    pub fn encode_open_proof(
        router_did: &str,
        authority: &str,
        challenge_nonce: &[u8; OPEN_NONCE_LEN],
        client_nonce: &[u8; OPEN_NONCE_LEN],
        detached_signature: &[u8],
    ) -> Option<Vec<u8>> {
        let router_did_b = router_did.as_bytes();
        let authority_b = authority.as_bytes();
        if router_did_b.is_empty()
            || authority_b.is_empty()
            || detached_signature.len() != commonfabric_core_identity::SIGNATURE_LEN
        {
            return None;
        }
        let router_len = u8::try_from(router_did_b.len()).ok()?;
        let authority_len = u8::try_from(authority_b.len()).ok()?;
        let mut out = Vec::with_capacity(
            BINDING_PROOF_OPEN_MAGIC.len()
                + 2
                + router_did_b.len()
                + authority_b.len()
                + 2 * OPEN_NONCE_LEN
                + commonfabric_core_identity::SIGNATURE_LEN,
        );
        out.extend_from_slice(BINDING_PROOF_OPEN_MAGIC);
        out.push(router_len);
        out.extend_from_slice(router_did_b);
        out.push(authority_len);
        out.extend_from_slice(authority_b);
        out.extend_from_slice(challenge_nonce);
        out.extend_from_slice(client_nonce);
        out.extend_from_slice(detached_signature);
        Some(out)
    }

    /// Returns the signed `authority` if `proof` is a well-formed `OPN1`
    /// `Control::Open` proof, or `None` for direct binding signatures or
    /// malformed payloads.
    pub fn proof_authority(proof: &[u8]) -> Option<&str> {
        parse_open_proof(proof).map(|parsed| parsed.authority)
    }

    /// Verifies a client ML-DSA-65 proof-of-possession payload against
    /// `principal` and `self.public_key`. Accepts either:
    /// - A direct detached signature (`SIGNATURE_LEN` bytes) over
    ///   [`Self::proof_bytes`], or
    /// - An `OPN1` `Control::Open` proof whose recomputed `session_anchor`
    ///   matches `self.anchor` and whose detached signature verifies over
    ///   `commonfabric_core_protocol::lifecycle::open_bytes`.
    pub fn verify_proof(&self, principal: PrincipalId, proof: &[u8]) -> bool {
        if commonfabric_core_identity::did_from_public_key(&self.public_key).digest() != principal.0
        {
            return false;
        }
        // The key is the principal's, as checked above, so a signature that
        // verifies with it is the principal's.
        if proof.len() == commonfabric_core_identity::SIGNATURE_LEN {
            return commonfabric_core_identity::verify_cose(
                &self.public_key,
                &self.proof_bytes(principal),
                proof,
            )
            .is_ok();
        }
        let Some(open) = parse_open_proof(proof) else {
            return false;
        };
        let expected_anchor = commonfabric_core_identity::session_anchor(
            open.router_did,
            &open.challenge_nonce,
            &open.client_nonce,
            &self.public_key,
        );
        if expected_anchor != self.anchor {
            return false;
        }
        let statement = commonfabric_core_protocol::lifecycle::open_bytes(
            &open.challenge_nonce,
            open.router_did,
            open.authority,
        );
        // The signature is the one inside the `COSE_Sign1` of the client's
        // `open`, which covers the `Sig_structure` of the statement.
        commonfabric_core_identity::verify_cose(&self.public_key, &statement, open.detached_sig)
            .is_ok()
    }
}

struct OpenProof<'a> {
    router_did: &'a str,
    authority: &'a str,
    challenge_nonce: [u8; OPEN_NONCE_LEN],
    client_nonce: [u8; OPEN_NONCE_LEN],
    detached_sig: &'a [u8],
}

fn parse_open_proof(proof: &[u8]) -> Option<OpenProof<'_>> {
    let rest = proof.strip_prefix(BINDING_PROOF_OPEN_MAGIC)?;
    let (&router_len, rest) = rest.split_first()?;
    let router_len = usize::from(router_len);
    if router_len == 0 || rest.len() < router_len {
        return None;
    }
    let (router_bytes, rest) = rest.split_at(router_len);
    let router_did = std::str::from_utf8(router_bytes).ok()?;
    // `open_bytes` concatenates `router_did || authority` without a delimiter.
    // Requiring `router_did` to parse as a canonical `MlDsa65Did` fixes its
    // exact byte length and format, preventing a router from shifting a prefix
    // of `authority` into `router_did` while preserving the signed bytes.
    router_did.parse::<MlDsa65Did>().ok()?;
    let (&authority_len, rest) = rest.split_first()?;
    let authority_len = usize::from(authority_len);
    if authority_len == 0 || rest.len() < authority_len {
        return None;
    }
    let (authority_bytes, rest) = rest.split_at(authority_len);
    let authority = std::str::from_utf8(authority_bytes).ok()?;
    if rest.len() != 2 * OPEN_NONCE_LEN + commonfabric_core_identity::SIGNATURE_LEN {
        return None;
    }
    let challenge_nonce: [u8; OPEN_NONCE_LEN] = rest[..OPEN_NONCE_LEN].try_into().ok()?;
    let client_nonce: [u8; OPEN_NONCE_LEN] =
        rest[OPEN_NONCE_LEN..2 * OPEN_NONCE_LEN].try_into().ok()?;
    let detached_sig = &rest[2 * OPEN_NONCE_LEN..];
    Some(OpenProof {
        router_did,
        authority,
        challenge_nonce,
        client_nonce,
        detached_sig,
    })
}

impl std::fmt::Debug for SessionBinding {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SessionBinding")
            .field("slot", &self.slot)
            .field("render_validity_ms", &self.render_validity_ms)
            .finish_non_exhaustive()
    }
}

/// What a router writes at the start of a stream, before any of its
/// client's messages: `CRRT\x01`, the session (16 bytes), the principal
/// (32 bytes), the epoch (`u64` little-endian), the space's DID as a
/// length byte and its UTF-8 text, then the extensions: a count byte and,
/// for each in ascending order of tag, a tag byte, a `u32` little-endian
/// length and that many bytes. A reader keeps an extension whose tag it
/// does not know, to write it again, and acts on none of it.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct StreamOpenHeader {
    /// The router's client session. The host admits an identifier on a
    /// stream if it sent that identifier to the same session, router
    /// certificate, principal, binding and delegation. A router draws it
    /// at random for each client session. Zero names none.
    pub session_id: [u8; 16],
    /// The principal the router verified, acting as itself: the digest its
    /// `did:peer:3` carries, which is SHA-256 of its `did:peer:2` key.
    pub principal: PrincipalId,
    /// The one space the stream acts on, by its canonical DID. The gate
    /// names the space by this text.
    pub space: MlDsa65Did,
    /// The epoch the router believes the host serves the space at.
    pub target_epoch: u64,
    /// A signed session's binding; `None` for an unsigned session.
    pub binding: Option<SessionBinding>,
    /// The extensions this host does not know, by tag.
    pub extensions: BTreeMap<u8, Vec<u8>>,
}

/// Why a routed stream's session binding proof failed verification.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum BindingProofFailure {
    MissingBinding,
    MissingProof,
    InvalidProof,
    InvalidDelegation,
    AuthorityMismatch {
        proof_authority: String,
        expected_authority: String,
    },
}

impl std::fmt::Display for BindingProofFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::MissingBinding => f.write_str("missing session binding"),
            Self::MissingProof => f.write_str("missing session binding proof"),
            Self::InvalidProof => f.write_str("invalid session binding proof"),
            Self::InvalidDelegation => f.write_str("invalid session delegation"),
            Self::AuthorityMismatch {
                proof_authority,
                expected_authority,
            } => write!(
                f,
                "OPN1 binding proof authority mismatch (proof={proof_authority:?}, expected={expected_authority:?})"
            ),
        }
    }
}

/// Normalizes an `authority` string (`host` or `host:port`, including
/// bracketed IPv6 literals) by lowercasing the host and eliding the default
/// HTTPS/WSS port `:443`.
fn normalize_authority(authority: &str) -> Option<(String, Option<u16>)> {
    if authority.is_empty() {
        return None;
    }
    let (host, port) = if authority.starts_with('[') {
        let close = authority.find(']')?;
        let host = &authority[..=close];
        if host.len() <= 2 {
            return None;
        }
        let rest = &authority[close + 1..];
        if rest.is_empty() {
            (host, None)
        } else if let Some(digits) = rest.strip_prefix(':') {
            if digits.is_empty()
                || digits.starts_with('0')
                || !digits.bytes().all(|b| b.is_ascii_digit())
            {
                return None;
            }
            let port = digits.parse::<u16>().ok()?;
            (host, Some(port))
        } else {
            return None;
        }
    } else if let Some((host, digits)) = authority.rsplit_once(':') {
        if host.is_empty()
            || host.contains(':')
            || digits.is_empty()
            || digits.starts_with('0')
            || !digits.bytes().all(|b| b.is_ascii_digit())
        {
            return None;
        }
        let port = digits.parse::<u16>().ok()?;
        (host, Some(port))
    } else {
        (authority, None)
    };
    if host.is_empty() || host.bytes().any(|b| b.is_ascii_whitespace()) {
        return None;
    }
    Some((host.to_ascii_lowercase(), port.filter(|&p| p != 443)))
}

/// Compares two authorities after normalizing host case and default port `:443`.
pub(crate) fn authorities_match(proof_authority: &str, expected_authority: &str) -> bool {
    match (
        normalize_authority(proof_authority),
        normalize_authority(expected_authority),
    ) {
        (Some(a), Some(b)) => a == b,
        _ => !proof_authority.is_empty() && proof_authority == expected_authority,
    }
}

impl StreamOpenHeader {
    /// Attaches a client ML-DSA-65 proof-of-possession signature
    /// ([`SessionBinding::sign_proof`]) in [`EXTENSION_BINDING_PROOF`].
    pub fn with_binding_proof(mut self, proof: Vec<u8>) -> Self {
        self.extensions.insert(EXTENSION_BINDING_PROOF, proof);
        self
    }

    /// Sets [`EXTENSION_CLIENT_KIND`] for [`ClientKind::Engine`] (no-op /
    /// clears the extension for [`ClientKind::Row`]).
    pub fn with_client_kind(mut self, kind: &ClientKind) -> Self {
        match kind {
            ClientKind::Row => {
                self.extensions.remove(&EXTENSION_CLIENT_KIND);
            }
            ClientKind::Engine(core) => {
                self.extensions
                    .insert(EXTENSION_CLIENT_KIND, encode_engine_capabilities(core));
            }
        }
        self
    }

    /// Decodes [`EXTENSION_CLIENT_KIND`], returning [`ClientKind::Row`] when
    /// absent.
    pub fn client_kind(&self) -> Result<ClientKind, WireError> {
        match self.extensions.get(&EXTENSION_CLIENT_KIND) {
            None => Ok(ClientKind::Row),
            Some(bytes) => decode_client_kind_extension(bytes),
        }
    }

    /// Attaches delegation material in [`EXTENSION_DELEGATION`].
    pub fn with_delegation(mut self, delegation: &SessionDelegation) -> Result<Self, WireError> {
        self.extensions
            .insert(EXTENSION_DELEGATION, delegation.encode()?);
        Ok(self)
    }

    /// Decodes [`EXTENSION_DELEGATION`], returning `Ok(None)` when absent.
    pub fn delegation(&self) -> Result<Option<SessionDelegation>, WireError> {
        match self.extensions.get(&EXTENSION_DELEGATION) {
            None => Ok(None),
            Some(bytes) => SessionDelegation::decode(bytes).map(Some),
        }
    }

    /// Whether this header carries both a [`SessionBinding`] and a verified
    /// client ML-DSA-65 proof-of-possession payload over it (and, when
    /// [`EXTENSION_DELEGATION`] is present, a valid delegation chain connecting
    /// the binding signer key to `self.principal`).
    ///
    /// Note: the [`EXTENSION_DELEGATION`] check performed here is structural,
    /// cryptographic, and time-validity only. Deployment duration caps and
    /// revocation policy are enforced during session admission in
    /// `Deployment::admit_routed` via `chain::verify_delegated`.
    pub fn verify_binding_proof(&self) -> bool {
        let Some(binding) = &self.binding else {
            return false;
        };
        let Some(proof) = self.extensions.get(&EXTENSION_BINDING_PROOF) else {
            return false;
        };
        let signer_did = commonfabric_core_identity::did_from_public_key(&binding.public_key);
        let signer_principal = PrincipalId(signer_did.digest());
        match self.delegation() {
            Err(_) => false,
            Ok(Some(delegation)) => {
                binding.verify_proof(signer_principal, proof)
                    && verify_delegation_material(
                        self.principal,
                        &signer_did,
                        &delegation,
                        crate::lifecycle::now(),
                    )
                    .is_ok()
            }
            Ok(None) => binding.verify_proof(self.principal, proof),
        }
    }

    /// This session's evidence as this server forwards it to another
    /// (XSPACE-17), if it has any. The caller has checked the binding proof
    /// against `authority`.
    pub(crate) fn forwarded(&self, authority: &str) -> Option<peer::ForwardedSession> {
        let binding = self.binding.as_ref()?;
        Some(peer::ForwardedSession {
            principal: self.principal.0,
            binding: peer::Binding {
                slot: binding.slot,
                anchor: binding.anchor,
                render_validity_ms: binding.render_validity_ms,
                public_key: binding.public_key.to_vec(),
            },
            binding_proof: self.extensions.get(&EXTENSION_BINDING_PROOF)?.clone(),
            delegation: self.extensions.get(&EXTENSION_DELEGATION).cloned(),
            authority: authority.to_owned(),
        })
    }

    /// The server that the client signed its `open` to, where the binding
    /// proof is an `OPN1` proof. It is the identity the router's `challenge`
    /// named. The caller has checked the proof, and the router checked that
    /// the client signed the router's own challenge.
    pub(crate) fn opened_on(&self) -> Option<MlDsa65Did> {
        let proof = self.extensions.get(&EXTENSION_BINDING_PROOF)?;
        parse_open_proof(proof)?.router_did.parse().ok()
    }

    /// Verifies the header's binding proof, any [`EXTENSION_DELEGATION`] chain
    /// connecting the binding signer key to `self.principal`, and, when the
    /// proof uses the `OPN1` `Control::Open` format, verifies its authority
    /// against `expected_authority` (normalizing default port `:443` and host
    /// case).
    ///
    /// Note: the [`EXTENSION_DELEGATION`] check performed here is structural,
    /// cryptographic, and time-validity only. Deployment duration caps and
    /// revocation policy are enforced during session admission in
    /// `Deployment::admit_routed` via `chain::verify_delegated`.
    pub(crate) fn check_binding_proof_for_authority(
        &self,
        expected_authority: &str,
    ) -> Result<(), BindingProofFailure> {
        let Some(binding) = &self.binding else {
            return Err(BindingProofFailure::MissingBinding);
        };
        let Some(proof) = self.extensions.get(&EXTENSION_BINDING_PROOF) else {
            return Err(BindingProofFailure::MissingProof);
        };
        let signer_did = commonfabric_core_identity::did_from_public_key(&binding.public_key);
        let signer_principal = PrincipalId(signer_did.digest());
        if let Some(delegation) = self
            .delegation()
            .map_err(|_| BindingProofFailure::InvalidDelegation)?
        {
            if !binding.verify_proof(signer_principal, proof) {
                return Err(BindingProofFailure::InvalidProof);
            }
            verify_delegation_material(
                self.principal,
                &signer_did,
                &delegation,
                crate::lifecycle::now(),
            )
            .map_err(|_| BindingProofFailure::InvalidDelegation)?;
        } else if !binding.verify_proof(self.principal, proof) {
            return Err(BindingProofFailure::InvalidProof);
        }
        if let Some(authority) = SessionBinding::proof_authority(proof)
            && !authorities_match(authority, expected_authority)
        {
            return Err(BindingProofFailure::AuthorityMismatch {
                proof_authority: authority.to_owned(),
                expected_authority: expected_authority.to_owned(),
            });
        }
        Ok(())
    }

    /// Like [`Self::verify_binding_proof`], and when the proof uses the `OPN1`
    /// `Control::Open` format, also requires its signed authority to match
    /// `expected_authority` (normalizing host case and default port `:443`).
    pub fn verify_binding_proof_for_authority(&self, expected_authority: &str) -> bool {
        self.check_binding_proof_for_authority(expected_authority)
            .is_ok()
    }

    pub fn encode(&self) -> Vec<u8> {
        let space = self.space.as_str().as_bytes();
        let mut out = Vec::with_capacity(FIXED_HEADER + space.len());
        out.extend(STREAM_MAGIC);
        out.extend(self.session_id);
        out.extend(self.principal.0);
        out.extend(self.target_epoch.to_le_bytes());
        out.push(u8::try_from(space.len()).expect("A space DID is 57 bytes"));
        out.extend(space);
        let mut extensions = self.extensions.clone();
        if let Some(b) = &self.binding {
            let mut value = Vec::with_capacity(BINDING_BYTES);
            value.extend(b.slot.to_le_bytes());
            value.extend(b.anchor);
            value.extend(b.render_validity_ms.to_le_bytes());
            value.extend(b.public_key.as_slice());
            extensions.insert(EXTENSION_BINDING, value);
        }
        out.push(u8::try_from(extensions.len()).expect("at most MAX_EXTENSIONS"));
        for (tag, value) in extensions {
            out.push(tag);
            out.extend(u32::try_from(value.len()).expect("small").to_le_bytes());
            out.extend(value);
        }
        out
    }

    /// Decodes the header at the start of `bytes`, returning it and its
    /// length.
    pub fn decode(bytes: &[u8]) -> Result<(Self, usize), WireError> {
        let fixed: &[u8; FIXED_HEADER] = bytes
            .get(..FIXED_HEADER)
            .ok_or(WireError::Truncated)?
            .try_into()
            .expect("Fixed header length");
        if &fixed[..5] != STREAM_MAGIC {
            return Err(WireError::Magic);
        }
        let mut end = FIXED_HEADER + usize::from(fixed[61]);
        let space = bytes.get(FIXED_HEADER..end).ok_or(WireError::Truncated)?;
        let space = std::str::from_utf8(space)
            .ok()
            .and_then(|text| text.parse().ok())
            .ok_or(WireError::Space)?;
        let principal = PrincipalId(fixed[21..53].try_into().expect("32 bytes"));
        let take = |end: &mut usize, n: usize| -> Result<&[u8], WireError> {
            let next = end.checked_add(n).ok_or(WireError::Oversized)?;
            if next > MAX_HEADER_BYTES {
                return Err(WireError::Oversized);
            }
            let taken = bytes.get(*end..next).ok_or(WireError::Truncated)?;
            *end = next;
            Ok(taken)
        };
        let count = usize::from(take(&mut end, 1)?[0]);
        if count > MAX_EXTENSIONS {
            return Err(WireError::Extension);
        }
        let mut binding: Option<SessionBinding> = None;
        let mut extensions = BTreeMap::new();
        let mut last = None;
        for _ in 0..count {
            let tag = take(&mut end, 1)?[0];
            let len = u32::from_le_bytes(take(&mut end, 4)?.try_into().expect("4 bytes")) as usize;
            if len > MAX_EXTENSION_BYTES || last.is_some_and(|last| tag <= last) {
                return Err(WireError::Extension);
            }
            last = Some(tag);
            let value = take(&mut end, len)?;
            match tag {
                EXTENSION_BINDING => {
                    if len != BINDING_BYTES {
                        return Err(WireError::Extension);
                    }
                    let public_key: commonfabric_core_identity::PublicKey =
                        value[42..].try_into().expect("a public key");
                    binding = Some(SessionBinding {
                        slot: u16::from_le_bytes(value[..2].try_into().expect("2 bytes")),
                        anchor: value[2..34].try_into().expect("32 bytes"),
                        render_validity_ms: u64::from_le_bytes(
                            value[34..42].try_into().expect("8 bytes"),
                        ),
                        public_key: Box::new(public_key),
                    });
                }
                EXTENSION_CLIENT_KIND => {
                    decode_client_kind_extension(value)?;
                    extensions.insert(tag, value.to_vec());
                }
                EXTENSION_DELEGATION => {
                    SessionDelegation::decode(value)?;
                    extensions.insert(tag, value.to_vec());
                }
                _ => {
                    extensions.insert(tag, value.to_vec());
                }
            }
        }
        let delegation = extensions
            .get(&EXTENSION_DELEGATION)
            .map(|bytes| SessionDelegation::decode(bytes))
            .transpose()?;
        if extensions.contains_key(&EXTENSION_BINDING_PROOF) && binding.is_none() {
            return Err(WireError::Extension);
        }
        if let Some(delegation) = &delegation {
            let Some(b) = &binding else {
                return Err(WireError::Extension);
            };
            let signer_did = commonfabric_core_identity::did_from_public_key(&b.public_key);
            if let Some(proof) = extensions.get(&EXTENSION_BINDING_PROOF)
                && !b.verify_proof(PrincipalId(signer_did.digest()), proof)
            {
                return Err(WireError::Extension);
            }
            verify_delegation_material(
                principal,
                &signer_did,
                delegation,
                crate::lifecycle::now(),
            )?;
        } else if let Some(b) = &binding {
            if commonfabric_core_identity::did_from_public_key(&b.public_key).digest()
                != principal.0
            {
                return Err(WireError::Extension);
            }
            if let Some(proof) = extensions.get(&EXTENSION_BINDING_PROOF)
                && !b.verify_proof(principal, proof)
            {
                return Err(WireError::Extension);
            }
        }
        Ok((
            Self {
                session_id: fixed[5..21].try_into().expect("16 bytes"),
                principal,
                target_epoch: u64::from_le_bytes(fixed[53..61].try_into().expect("8 bytes")),
                space,
                binding,
                extensions,
            },
            end,
        ))
    }

    /// Reads a header from the start of a stream.
    pub async fn read(r: &mut (impl AsyncRead + Unpin)) -> io::Result<Self> {
        let mut bytes = vec![0; FIXED_HEADER];
        r.read_exact(&mut bytes).await?;
        if &bytes[..5] != STREAM_MAGIC {
            return Err(WireError::Magic.into());
        }
        bytes.resize(FIXED_HEADER + usize::from(bytes[61]) + 1, 0);
        r.read_exact(&mut bytes[FIXED_HEADER..]).await?;
        let count = usize::from(*bytes.last().expect("the count"));
        if count > MAX_EXTENSIONS {
            return Err(WireError::Extension.into());
        }
        for _ in 0..count {
            let at = bytes.len();
            if at + 5 > MAX_HEADER_BYTES {
                return Err(WireError::Oversized.into());
            }
            bytes.resize(at + 5, 0);
            r.read_exact(&mut bytes[at..]).await?;
            let len = u32::from_le_bytes(bytes[at + 1..].try_into().expect("4 bytes")) as usize;
            if len > MAX_EXTENSION_BYTES {
                return Err(WireError::Extension.into());
            }
            if at
                .checked_add(5)
                .and_then(|n| n.checked_add(len))
                .is_none_or(|total| total > MAX_HEADER_BYTES)
            {
                return Err(WireError::Oversized.into());
            }
            bytes.resize(at + 5 + len, 0);
            r.read_exact(&mut bytes[at + 5..]).await?;
        }
        Ok(Self::decode(&bytes)?.0)
    }
}

/// Why a gate refuses a stream or a write. It mirrors the write gate of the
/// control plane that places spaces on hosts.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum GateRefusal {
    /// The stream's epoch is older than the host's for the space.
    StaleEpoch { current: u64 },
    /// The host's gate for the space is closed: it is not the space's
    /// active owner, the space is sealed for a transition, or the host has
    /// no view of it at all.
    GateClosed { current: Option<u64> },
}

impl std::fmt::Display for GateRefusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::StaleEpoch { current } => write!(f, "Stale epoch: the host serves {current}"),
            Self::GateClosed { current: Some(at) } => write!(f, "Gate closed at epoch {at}"),
            Self::GateClosed { current: None } => f.write_str("Gate closed: no view of the space"),
        }
    }
}

impl std::error::Error for GateRefusal {}

/// A frame from the host to the router.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum HostMsg {
    /// One CRAB v1 message.
    Crab(Vec<u8>),
    /// The host refused the whole stream; nothing follows.
    Refused(GateRefusal),
}

impl HostMsg {
    /// The tag byte, then the CRAB message, or the refusal's epoch
    /// (`u64` little-endian), preceded for `GateClosed` by 0 for none or 1.
    pub fn encode(&self) -> Vec<u8> {
        match self {
            Self::Crab(message) => [&[TAG_CRAB], message.as_slice()].concat(),
            Self::Refused(GateRefusal::StaleEpoch { current }) => {
                [[TAG_STALE_EPOCH].as_slice(), &current.to_le_bytes()].concat()
            }
            Self::Refused(GateRefusal::GateClosed { current: None }) => vec![TAG_GATE_CLOSED, 0],
            Self::Refused(GateRefusal::GateClosed {
                current: Some(current),
            }) => [[TAG_GATE_CLOSED, 1].as_slice(), &current.to_le_bytes()].concat(),
        }
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, WireError> {
        let epoch = |b: &[u8]| {
            b.try_into()
                .map(u64::from_le_bytes)
                .map_err(|_| WireError::HostFrame)
        };
        let refused = |r| Ok(Self::Refused(r));
        match bytes {
            [TAG_CRAB, message @ ..] => Ok(Self::Crab(message.to_vec())),
            [TAG_STALE_EPOCH, rest @ ..] => refused(GateRefusal::StaleEpoch {
                current: epoch(rest)?,
            }),
            [TAG_GATE_CLOSED, 0] => refused(GateRefusal::GateClosed { current: None }),
            [TAG_GATE_CLOSED, 1, rest @ ..] => refused(GateRefusal::GateClosed {
                current: Some(epoch(rest)?),
            }),
            _ => Err(WireError::HostFrame),
        }
    }
}

/// Writes one frame.
pub async fn write_frame(w: &mut (impl AsyncWrite + Unpin), payload: &[u8]) -> io::Result<()> {
    let len = u32::try_from(payload.len()).map_err(|_| WireError::Oversized)?;
    w.write_all(&len.to_le_bytes()).await?;
    w.write_all(payload).await
}

/// Reads one frame of at most `max` bytes, or `None` at a clean end of
/// the stream between frames.
pub async fn read_frame(
    r: &mut (impl AsyncRead + Unpin),
    max: usize,
) -> io::Result<Option<Vec<u8>>> {
    let mut len = [0u8; 4];
    let mut got = 0;
    while got < len.len() {
        match r.read(&mut len[got..]).await? {
            0 if got == 0 => return Ok(None),
            0 => return Err(WireError::Truncated.into()),
            n => got += n,
        }
    }
    let len = u32::from_le_bytes(len) as usize;
    if len > max {
        return Err(WireError::Oversized.into());
    }
    let mut payload = vec![0; len];
    r.read_exact(&mut payload).await?;
    Ok(Some(payload))
}

/// A gate guard backing a [`WritePermit`].
///
/// The default [`finish`](Self::finish) succeeds and drops the guard. A host
/// gate that must re-verify lease validity after a write is durable (and
/// before acknowledging the write to a client) implements `finish` to return
/// a [`GateRefusal`] instead.
pub trait WriteGuard: Send {
    fn finish(self: Box<Self>) -> Result<(), GateRefusal> {
        Ok(())
    }
}

struct DropGuard<T: Send + 'static>(T);

impl<T: Send + 'static> WriteGuard for DropGuard<T> {}

/// A gate's admission of one write, held until the write has committed,
/// failed or been abandoned. Holds whatever guard the gate counts by, and
/// drops it with itself unless finalized with [`finish`](Self::finish).
#[must_use = "dropping a permit tells the gate that its write has settled"]
pub struct WritePermit(Option<Box<dyn WriteGuard>>);

impl WritePermit {
    /// Wraps a drop-only guard whose [`finish`](Self::finish) always succeeds.
    pub fn new(guard: impl Send + 'static) -> Self {
        Self(Some(Box::new(DropGuard(guard))))
    }

    /// Wraps a [`WriteGuard`] whose [`finish`](WriteGuard::finish) reports
    /// whether the committed write may be acknowledged.
    pub fn with_guard(guard: impl WriteGuard + 'static) -> Self {
        Self(Some(Box::new(guard)))
    }

    /// Consumes the permit and asks its gate guard whether the write may be
    /// acknowledged.
    pub fn finish(mut self) -> Result<(), GateRefusal> {
        match self.0.take() {
            Some(guard) => guard.finish(),
            None => Ok(()),
        }
    }
}

impl std::fmt::Debug for WritePermit {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("WritePermit")
    }
}

/// Where a space currently lives according to the host's [`InterconnectGate`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SpaceLocation {
    /// This host owns (or is actively opening/moving) the space.
    Here,
    /// Another host in the cluster owns the space.
    Elsewhere,
    /// The space exists in the cluster (e.g. parked, down, or recovering) but
    /// is not active on any host.
    Parked,
    /// The gate does not know (default / single-host / unpopulated feed).
    #[default]
    Unknown,
}

/// Decides whether this host may act on a space. A server that accepts
/// routers holds one gate for every path to its spaces: a routed stream is
/// admitted at its epoch, and everything else at whatever epoch the host
/// serves the space.
///
/// Admission and refusal are ordered: once a gate refuses a space, every
/// write it admitted there holds a [`WritePermit`] until it settles. A host
/// therefore seals the space, awaits [`drained`](Self::drained), and then
/// takes its final cut, after which nothing commits.
pub trait InterconnectGate: Send + Sync + 'static {
    /// Whether a stream at `epoch` may stay open on `space`, a canonical
    /// space DID. The answer admits nothing.
    fn check(&self, space: &str, epoch: u64) -> Result<(), GateRefusal>;

    /// Admits one request of a stream at `epoch` on `space`.
    fn admit_write(&self, space: &str, epoch: u64) -> Result<WritePermit, GateRefusal>;

    /// Admits one write to `space` that no routed stream carries, such as a
    /// request on the session socket or a connector's response.
    fn admit_local(&self, space: &str) -> Result<WritePermit, GateRefusal>;

    /// Changes whenever the gate's answer or [`space_location`](Self::space_location)
    /// for `space` may have changed, so an idle stream is refused, deferred
    /// local work re-checks promptly and views of `space` follow its move.
    /// Implementations that override `space_location` must signal
    /// `changes(space)` whenever its value changes. Its sender lives as long as
    /// the gate.
    fn changes(&self, space: &str) -> watch::Receiver<()>;

    /// Resolves once no admitted write to `space` is outstanding. It means
    /// something only while the gate refuses the space, since an open gate
    /// goes on admitting.
    fn drained<'a>(&'a self, space: &str) -> BoxFuture<'a, ()>;

    /// Whether the host knows `space` exists on another host in the cluster
    /// even while this host's gate has no view of it (`GateClosed { current: None }`).
    /// Retained for compatibility; new implementations should override
    /// [`space_location`](Self::space_location) so the server can distinguish
    /// spaces owned elsewhere from spaces that exist in the cluster (e.g.
    /// parked or activating here).
    fn known_remote(&self, _space: &str) -> bool {
        false
    }

    /// Where `space` (a canonical space DID) lives in the cluster, if known.
    ///
    /// - [`SpaceLocation::Here`], [`SpaceLocation::Elsewhere`], and
    ///   [`SpaceLocation::Parked`] all indicate the space exists in the
    ///   cluster, so Home reads refuse with retryable `Busy` rather than
    ///   serving an absent-Home fallback when the space is not open locally.
    /// - Only [`SpaceLocation::Elsewhere`] indicates another host owns the
    ///   space, allowing deferred local work to stop waiting after
    ///   [`admit_local`](Self::admit_local) returns
    ///   [`GateRefusal::GateClosed`] with `current: None`.
    ///
    /// When a space leaves this host, this must return its new location before
    /// the gate forgets the space. With [`SpaceLocation::Unknown`], readers on
    /// other servers are refused as if the space did not exist, and hide its
    /// values for at least a [`LEASE`](crate::peer_protocol::consumer::LEASE).
    fn space_location(&self, space: &str) -> SpaceLocation {
        if self.known_remote(space) {
            SpaceLocation::Elsewhere
        } else {
            SpaceLocation::Unknown
        }
    }
}

/// An [`InterconnectGate`] the operator sets directly, one space at a time.
/// Epochs only grow, including across [`forget`](Self::forget).
#[derive(Default)]
pub struct GateTable(Mutex<BTreeMap<String, GateSlot>>);

struct GateSlot {
    /// Whether the gate is open, and the epoch the host serves the space
    /// at; `None` while the host has no view of the space.
    view: Option<(bool, u64)>,
    /// The newest epoch the gate has opened at.
    high_water: u64,
    changed: watch::Sender<()>,
    /// How many permits are outstanding.
    writes: watch::Sender<usize>,
}

impl Default for GateSlot {
    fn default() -> Self {
        Self {
            view: None,
            high_water: 0,
            changed: watch::Sender::new(()),
            writes: watch::Sender::new(0),
        }
    }
}

impl GateSlot {
    fn closed(&self) -> GateRefusal {
        GateRefusal::GateClosed {
            current: self.view.map(|(_, current)| current),
        }
    }

    fn check(&self, epoch: u64) -> Result<(), GateRefusal> {
        match self.view {
            Some((true, current)) if current == epoch => Ok(()),
            Some((_, current)) if current > epoch => Err(GateRefusal::StaleEpoch { current }),
            _ => Err(self.closed()),
        }
    }

    fn admit(&self) -> WritePermit {
        struct Counted(watch::Sender<usize>);
        impl Drop for Counted {
            fn drop(&mut self) {
                self.0.send_modify(|writes| *writes -= 1);
            }
        }
        self.writes.send_modify(|writes| *writes += 1);
        WritePermit::new(Counted(self.writes.clone()))
    }
}

impl GateTable {
    /// Opens `space` at `epoch`.
    ///
    /// # Panics
    ///
    /// If `epoch` is older than one the table has ever opened `space` at.
    pub fn open(&self, space: &str, epoch: u64) {
        self.slot(space, |slot| {
            let newest = slot.high_water;
            assert!(
                epoch >= newest,
                "Gate epochs only grow: {epoch} after {newest}"
            );
            slot.high_water = epoch;
            slot.view = Some((true, epoch));
            slot.changed.send_replace(());
        });
    }

    /// Closes `space` at its current epoch.
    pub fn seal(&self, space: &str) {
        self.slot(space, |slot| {
            if let Some((open, _)) = &mut slot.view {
                *open = false;
            }
            slot.changed.send_replace(());
        });
    }

    /// Forgets `space`: the host no longer has any view of it. The table
    /// still refuses to reopen it at an older epoch.
    pub fn forget(&self, space: &str) {
        self.slot(space, |slot| {
            slot.view = None;
            slot.changed.send_replace(());
        });
    }

    /// Notifies waiters on [`changes`](InterconnectGate::changes) for `space`
    /// without altering its open/closed gate state (for example when a host's
    /// placement feed learns `space` moved to [`SpaceLocation::Elsewhere`]).
    ///
    /// Only signals an existing slot so updates for spaces nobody is watching
    /// never allocate unbounded entries in the table.
    pub fn notify_changed(&self, space: &str) {
        if let Some(slot) = self.slots().get(space) {
            slot.changed.send_replace(());
        }
    }

    /// How many admitted writes to `space` have not settled.
    pub fn in_flight(&self, space: &str) -> usize {
        self.slots()
            .get(space)
            .map_or(0, |slot| *slot.writes.borrow())
    }

    fn slots(&self) -> MutexGuard<'_, BTreeMap<String, GateSlot>> {
        // A refused `open` panics before it changes its slot, so a poisoned
        // table still holds a whole answer for every space.
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn slot<T>(&self, space: &str, act: impl FnOnce(&mut GateSlot) -> T) -> T {
        act(self.slots().entry(space.to_owned()).or_default())
    }

    /// Answers for `space` from its slot. Clients choose the spaces they ask
    /// about, so a space without a slot is refused without adding one.
    fn ask<T>(
        &self,
        space: &str,
        answer: impl FnOnce(&GateSlot) -> Result<T, GateRefusal>,
    ) -> Result<T, GateRefusal> {
        self.slots()
            .get(space)
            .map_or(Err(GateRefusal::GateClosed { current: None }), answer)
    }
}

impl InterconnectGate for GateTable {
    fn check(&self, space: &str, epoch: u64) -> Result<(), GateRefusal> {
        self.ask(space, |slot| slot.check(epoch))
    }

    fn admit_write(&self, space: &str, epoch: u64) -> Result<WritePermit, GateRefusal> {
        self.ask(space, |slot| slot.check(epoch).map(|()| slot.admit()))
    }

    fn admit_local(&self, space: &str) -> Result<WritePermit, GateRefusal> {
        self.ask(space, |entry| match entry.view {
            Some((true, _)) => Ok(entry.admit()),
            _ => Err(entry.closed()),
        })
    }

    fn changes(&self, space: &str) -> watch::Receiver<()> {
        self.slot(space, |slot| slot.changed.subscribe())
    }

    fn drained<'a>(&'a self, space: &str) -> BoxFuture<'a, ()> {
        let writes = self.slots().get(space).map(|slot| slot.writes.subscribe());
        Box::pin(async move {
            if let Some(mut writes) = writes {
                // The table keeps every slot, so the sender outlives the wait.
                let _ = writes.wait_for(|writes| *writes == 0).await;
            }
        })
    }
}

/// CNSA 2.0 Level 5 certificate and handshake signature verification
/// algorithms (`ECDSA_P384_SHA384` and `ML_DSA_87` only).
fn cnsa_signature_algorithms() -> rustls::crypto::WebPkiSupportedAlgorithms {
    use rustls::{
        SignatureScheme,
        crypto::aws_lc_rs,
        pki_types::{SignatureVerificationAlgorithm, alg_id},
    };
    static ALGS: std::sync::OnceLock<rustls::crypto::WebPkiSupportedAlgorithms> =
        std::sync::OnceLock::new();
    *ALGS.get_or_init(|| {
        let defaults = aws_lc_rs::default_provider().signature_verification_algorithms;
        let allowed = |alg: &&dyn SignatureVerificationAlgorithm| {
            let pk = alg.public_key_alg_id();
            let sig = alg.signature_alg_id();
            (pk == alg_id::ECDSA_P384 && sig == alg_id::ECDSA_SHA384)
                || (pk == alg_id::ML_DSA_87 && sig == alg_id::ML_DSA_87)
        };
        let all: &'static [&'static dyn SignatureVerificationAlgorithm] = Box::leak(
            defaults
                .all
                .iter()
                .copied()
                .filter(allowed)
                .collect::<Vec<_>>()
                .into_boxed_slice(),
        );
        let mapping: &'static [(
            SignatureScheme,
            &'static [&'static dyn SignatureVerificationAlgorithm],
        )] = Box::leak(
            defaults
                .mapping
                .iter()
                .filter_map(|&(scheme, algs)| {
                    if !matches!(
                        scheme,
                        SignatureScheme::ECDSA_NISTP384_SHA384 | SignatureScheme::ML_DSA_87
                    ) {
                        return None;
                    }
                    let kept: Vec<&'static dyn SignatureVerificationAlgorithm> =
                        algs.iter().copied().filter(allowed).collect();
                    (!kept.is_empty()).then(|| (scheme, &*Box::leak(kept.into_boxed_slice())))
                })
                .collect::<Vec<_>>()
                .into_boxed_slice(),
        );
        rustls::crypto::WebPkiSupportedAlgorithms { all, mapping }
    })
}

/// aws-lc-rs restricted to CNSA 2.0 Level 5: key exchange
/// `SECP384R1MLKEM1024` or `MLKEM1024` only, `TLS13_AES_256_GCM_SHA384`
/// first, and certificate signature verification restricted to
/// `ECDSA_P384_SHA384` and `ML_DSA_87`.
///
/// `TLS13_AES_128_GCM_SHA256` stays in the list, second, only because
/// QUIC protects its Initial packets with it (RFC 9001 section 5.2, under
/// keys anyone can derive from the client's connection ID) and rustls
/// makes no QUIC connection without it among the provider's suites. That
/// also makes it negotiable, so [`server_config`] never lets it be chosen:
/// the server picks by its own order, and refuses a `ClientHello` that
/// does not offer AES-256.
pub fn crypto_provider() -> Arc<rustls::crypto::CryptoProvider> {
    use rustls::crypto::aws_lc_rs;
    Arc::new(rustls::crypto::CryptoProvider {
        cipher_suites: vec![
            aws_lc_rs::cipher_suite::TLS13_AES_256_GCM_SHA384,
            aws_lc_rs::cipher_suite::TLS13_AES_128_GCM_SHA256,
        ],
        kx_groups: vec![
            aws_lc_rs::kx_group::SECP384R1MLKEM1024,
            aws_lc_rs::kx_group::MLKEM1024,
        ],
        signature_verification_algorithms: cnsa_signature_algorithms(),
        ..aws_lc_rs::default_provider()
    })
}

/// The server's certificate, given only to a `ClientHello` that offers
/// `TLS13_AES_256_GCM_SHA384`: any other is refused with
/// `access_denied`, before a suite is chosen.
#[derive(Debug)]
struct OffersAes256(Arc<rustls::sign::CertifiedKey>);

impl rustls::server::ResolvesServerCert for OffersAes256 {
    fn resolve(
        &self,
        hello: rustls::server::ClientHello<'_>,
    ) -> Option<Arc<rustls::sign::CertifiedKey>> {
        hello
            .cipher_suites()
            .contains(&rustls::CipherSuite::TLS13_AES_256_GCM_SHA384)
            .then(|| self.0.clone())
    }
}

/// Transport settings: the per-stream and per-connection receive windows
/// bound what one stream can have in flight, and so the memory one stalled
/// session can pin.
pub fn transport(
    stream_window: u32,
    connection_window: u32,
    max_streams: u32,
) -> quinn::TransportConfig {
    let mut transport = quinn::TransportConfig::default();
    transport
        .stream_receive_window(quinn::VarInt::from_u32(stream_window))
        .receive_window(quinn::VarInt::from_u32(connection_window))
        .max_concurrent_bidi_streams(quinn::VarInt::from_u32(max_streams))
        .max_concurrent_uni_streams(quinn::VarInt::from_u32(0));
    transport
}

/// The host's server configuration: TLS 1.3 with [`ALPN`], always
/// `TLS13_AES_256_GCM_SHA384` and [`crypto_provider`]'s key exchange,
/// requiring a client certificate that chains to `client_roots`, since the
/// host trusts the header each stream starts with.
pub fn server_config(
    chain: Vec<rustls::pki_types::CertificateDer<'static>>,
    key: rustls::pki_types::PrivateKeyDer<'static>,
    client_roots: rustls::RootCertStore,
    transport: quinn::TransportConfig,
) -> crate::HostResult<quinn::ServerConfig> {
    let verifier = rustls::server::WebPkiClientVerifier::builder_with_provider(
        Arc::new(client_roots),
        crypto_provider(),
    )
    .build()?;
    let provider = crypto_provider();
    let certified = rustls::sign::CertifiedKey::from_der(chain, key, &provider)?;
    let mut tls = rustls::ServerConfig::builder_with_provider(provider)
        .with_protocol_versions(&[&rustls::version::TLS13])?
        .with_client_cert_verifier(verifier)
        .with_cert_resolver(Arc::new(OffersAes256(Arc::new(certified))));
    tls.alpn_protocols = vec![ALPN.to_vec()];
    // AES-256 first, whatever the client prefers.
    tls.ignore_client_order = true;
    let crypto = quinn::crypto::rustls::QuicServerConfig::try_from(tls)?;
    let mut config = quinn::ServerConfig::with_crypto(Arc::new(crypto));
    config.transport_config(Arc::new(transport));
    Ok(config)
}

/// A bound interconnect endpoint and the gate that every path to the
/// server's spaces answers to. A server given one with
/// [`crate::auth::Auth::with_interconnect`] accepts routers on it until
/// shutdown.
pub struct Interconnect {
    pub(crate) endpoint: quinn::Endpoint,
    pub(crate) gate: Arc<dyn InterconnectGate>,
    pub(crate) spaces: SpaceControl,
    pub(crate) require_session_binding: bool,
}

impl Interconnect {
    /// Binds `address` with `config`. Needs a Tokio runtime.
    pub fn bind(
        address: SocketAddr,
        config: quinn::ServerConfig,
        gate: Arc<dyn InterconnectGate>,
    ) -> io::Result<Self> {
        Ok(Self {
            endpoint: quinn::Endpoint::server(config, address)?,
            gate,
            spaces: SpaceControl::default(),
            require_session_binding: false,
        })
    }

    /// Requires every routed stream header to carry a client
    /// [`SessionBinding`], refusing unsigned routed streams when `required`
    /// is `true`.
    pub fn require_session_binding(mut self, required: bool) -> Self {
        self.require_session_binding = required;
        self
    }

    pub fn local_addr(&self) -> io::Result<SocketAddr> {
        self.endpoint.local_addr()
    }

    /// Acts on the spaces of the server that accepts this interconnect.
    pub fn spaces(&self) -> SpaceControl {
        self.spaces.clone()
    }
}

/// A router, as its connection's verified certificate identifies it.
#[derive(Clone)]
pub(crate) struct ConnectedRouter {
    /// Its name in logs: the leaf certificate's Subject Common Name (CN) when
    /// present, otherwise a `sha256:` fingerprint. Several routers can have
    /// the same one.
    pub(crate) name: String,
    /// The SHA-256 of the leaf certificate, which tells routers apart.
    pub(crate) certificate: [u8; 32],
}

/// The router at the other end of `connection`.
pub(crate) fn connected_router(connection: &quinn::Connection) -> Option<ConnectedRouter> {
    let certs = connection
        .peer_identity()?
        .downcast::<Vec<rustls::pki_types::CertificateDer<'static>>>()
        .ok()?;
    let leaf = certs.first()?;
    let certificate = commonfabric_core_identity::sha256(leaf.as_ref());
    let name = cert_common_name(leaf.as_ref())
        .map(|cn| sanitize_audit_identity(&cn))
        .unwrap_or_else(|| format!("sha256:{}", crate::auth::hex(&certificate[..8])));
    Some(ConnectedRouter { name, certificate })
}

fn sanitize_audit_identity(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        if ch.is_control() {
            for escaped in ch.escape_default() {
                out.push(escaped);
            }
        } else {
            out.push(ch);
        }
    }
    out
}

/// Extracts the Subject Common Name (`2.5.4.3`) from a DER-encoded X.509
/// certificate, if present and valid UTF-8.
pub(crate) fn cert_common_name(der: &[u8]) -> Option<String> {
    fn read_tlv(input: &[u8]) -> Option<(u8, &[u8], &[u8])> {
        let (&tag, rest) = input.split_first()?;
        let (&first, mut rest) = rest.split_first()?;
        let len = if first & 0x80 == 0 {
            usize::from(first)
        } else {
            let count = usize::from(first & 0x7f);
            if count == 0 || count > 4 || rest.len() < count {
                return None;
            }
            let mut len = 0usize;
            for &byte in &rest[..count] {
                len = (len << 8) | usize::from(byte);
            }
            rest = &rest[count..];
            len
        };
        if rest.len() < len {
            return None;
        }
        let (value, tail) = rest.split_at(len);
        Some((tag, value, tail))
    }

    const SEQ: u8 = 0x30;
    const SET: u8 = 0x31;
    const OID: u8 = 0x06;
    const CN_OID: &[u8] = &[0x55, 0x04, 0x03]; // 2.5.4.3

    let (tag, cert, _) = read_tlv(der)?;
    if tag != SEQ {
        return None;
    }
    let (tag, mut tbs, _) = read_tlv(cert)?;
    if tag != SEQ {
        return None;
    }
    // Optional [0] EXPLICIT version
    if tbs.first() == Some(&0xa0) {
        let (_, _, rest) = read_tlv(tbs)?;
        tbs = rest;
    }
    // Skip serialNumber, signature, issuer, validity
    for _ in 0..4 {
        let (_, _, rest) = read_tlv(tbs)?;
        tbs = rest;
    }
    let (tag, mut subject, _) = read_tlv(tbs)?;
    if tag != SEQ {
        return None;
    }
    while !subject.is_empty() {
        let (tag, mut rdn, rest) = read_tlv(subject)?;
        subject = rest;
        if tag != SET {
            continue;
        }
        while !rdn.is_empty() {
            let (tag, atv, rest) = read_tlv(rdn)?;
            rdn = rest;
            if tag != SEQ {
                continue;
            }
            let (oid_tag, oid_val, after_oid) = read_tlv(atv)?;
            if oid_tag == OID && oid_val == CN_OID {
                let (val_tag, val, _) = read_tlv(after_oid)?;
                if matches!(val_tag, 0x0c | 0x13 | 0x14 | 0x16) {
                    return std::str::from_utf8(val).ok().map(ToOwned::to_owned);
                }
            }
        }
    }
    None
}

/// Acts on the spaces of the server that accepts an [`Interconnect`], from
/// when it starts serving them ([`attached`](Self::attached)) until it
/// stops. Every clone acts on the same server.
#[derive(Clone)]
pub struct SpaceControl(Arc<watch::Sender<Option<Weak<crate::directory::Shared>>>>);

impl Default for SpaceControl {
    fn default() -> Self {
        Self(Arc::new(watch::Sender::new(None)))
    }
}

impl SpaceControl {
    /// The server serves its spaces: the first directory to attach is the
    /// one this acts on.
    pub(crate) fn attach(&self, directory: &Arc<crate::directory::Shared>) {
        self.0.send_if_modified(|attached| {
            let first = attached.is_none();
            if first {
                *attached = Some(Arc::downgrade(directory));
            }
            first
        });
    }

    /// Resolves once the server has started serving its spaces (at once if
    /// it has), so that the other methods can act on them; never if it
    /// fails to start.
    pub async fn attached(&self) {
        let mut attached = self.0.subscribe();
        // The sender lives as long as `self`.
        let _ = attached.wait_for(Option::is_some).await;
    }

    /// Closes every file the server holds open for `space`, a canonical
    /// space DID, leaving its database checkpointed, so that the space's
    /// own files hold all of it: its record, its data directory and its
    /// restore journal.
    ///
    /// Only for a space the gate refuses. Eviction waits until
    /// [`drained`](InterconnectGate::drained), and then until the space's
    /// writer is free. The server forgets the space as if it had exited:
    /// the next request the gate admits reopens it from its files,
    /// recovering it first if it had effects still to deliver, and any
    /// session subscribed to it must subscribe again.
    pub async fn evict_space(&self, space: &str) -> crate::HostResult<()> {
        let (directory, id) = self.resolve(space)?;
        directory.evict(id).await
    }

    /// Keeps the files of `space`, a canonical space DID, under `root`
    /// instead of the server's own root: the space's record, data
    /// directory and restore journal, in `root`'s own `records`, `data` and
    /// `restore` trees (created if missing), laid out as under the server's
    /// root. `root` must be an existing directory, not a symlink, such as
    /// the mountpoint of the space's own dataset; the server's own files
    /// (its catalog among them) stay under its root.
    ///
    /// Only for a space that is not open: one never opened, or
    /// [evicted](Self::evict_space). The next request the gate admits
    /// opens it from `root`, recovering it first if it had effects still to
    /// deliver. A mount reads the revocations in the space's files and ends
    /// each session whose delegation they revoke. At the root the space has
    /// already, a mount does nothing else.
    pub async fn mount_space(&self, space: &str, root: PathBuf) -> crate::HostResult<()> {
        let (directory, id) = self.resolve(space)?;
        directory.mount(id, &root).await
    }

    /// Undoes [`mount_space`](Self::mount_space): the server holds no file
    /// of `space`, and keeps none under the root it was mounted at. Only
    /// for a space the gate refuses and that is not open (evict it first).
    /// Unmounting a space that has no root of its own is a no-op.
    pub async fn unmount_space(&self, space: &str) -> crate::HostResult<()> {
        let (directory, id) = self.resolve(space)?;
        directory.unmount(id).await
    }

    fn resolve(
        &self,
        space: &str,
    ) -> crate::HostResult<(Arc<crate::directory::Shared>, crate::directory::SpaceId)> {
        let id = space_id(space)?;
        let directory = self
            .0
            .borrow()
            .as_ref()
            .ok_or("The interconnect's server has not started")?
            .upgrade()
            .ok_or("The interconnect's server has stopped")?;
        Ok((directory, id))
    }
}

/// Rewinds the rows of `space`, a canonical space DID, to their state as
/// of `target_ms` (milliseconds since the Unix epoch), in its files under
/// `root`: a root of its own, as [`SpaceControl::mount_space`] takes, or a
/// server's root, which holds many spaces' files in the same trees. The
/// rewind is one forward batch, stamped now, that writes every relation
/// back to the latest batch no later than `target_ms`, or to the oldest
/// retained one ([`RewindReport::floor_hit`]); grants, policies, plans and
/// pending effects stay as they are
/// ([`rewind_to_timestamp_ms`](commonfabric_core_store::history::rewind_to_timestamp_ms)).
/// A server stamps each batch with its wall clock to the second, so batches
/// within one second fall on the same side of any `target_ms`.
///
/// Offline: only for files no server holds, such as a copy restored from a
/// snapshot, before a server serves them. A space a server has open is
/// refused by its store's lock. The files are left closed and checkpointed,
/// with the restore journal in step, ready to serve.
pub fn rewind_space_root(
    root: &Path,
    space: &str,
    target_ms: i64,
) -> crate::HostResult<RewindReport> {
    let now = i64::try_from(crate::lifecycle::now())?;
    crate::directory::rewind_files(root, space_id(space)?, target_ms, now)
}

/// The identifier of `space`, a canonical space DID.
fn space_id(space: &str) -> crate::HostResult<crate::directory::SpaceId> {
    Ok(space
        .parse::<MlDsa65Did>()
        .ok()
        .filter(|did| did.as_str() == space)
        .ok_or("Not a canonical space DID")?
        .digest())
}

#[cfg(test)]
mod authority_tests {
    use super::*;
    use commonfabric_core_identity::SigningKey;

    fn make_opn1_header(authority: &str) -> StreamOpenHeader {
        let client_key = SigningKey::from_seed(&[1; 32]);
        let router_did = SigningKey::from_seed(&[98; 32]).did().to_string();
        let challenge_nonce = [0x41u8; OPEN_NONCE_LEN];
        let client_nonce = [0x42u8; OPEN_NONCE_LEN];
        let anchor = commonfabric_core_identity::session_anchor(
            &router_did,
            &challenge_nonce,
            &client_nonce,
            client_key.public_key(),
        );
        let binding = SessionBinding {
            slot: 1,
            anchor,
            render_validity_ms: 60_000,
            public_key: Box::new(*client_key.public_key()),
        };
        let statement = commonfabric_core_protocol::lifecycle::open_bytes(
            &challenge_nonce,
            &router_did,
            authority,
        );
        let detached = &client_key.try_sign_cose(&statement).unwrap();
        let proof = SessionBinding::encode_open_proof(
            &router_did,
            authority,
            &challenge_nonce,
            &client_nonce,
            detached,
        )
        .unwrap();
        StreamOpenHeader {
            session_id: [1; 16],
            principal: PrincipalId(client_key.did().digest()),
            space: MlDsa65Did::from_digest(SigningKey::from_seed(&[10; 32]).did().digest()),
            target_epoch: 1,
            binding: Some(binding),
            extensions: BTreeMap::new(),
        }
        .with_binding_proof(proof)
    }

    #[test]
    fn opn1_authority_normalizes_default_port_and_rejects_mismatches() {
        // Portless proof matches host configured with `:443` and vice versa.
        let portless = make_opn1_header("router.example.com");
        assert!(portless.verify_binding_proof_for_authority("router.example.com"));
        assert!(portless.verify_binding_proof_for_authority("router.example.com:443"));
        assert!(portless.verify_binding_proof_for_authority("ROUTER.EXAMPLE.COM:443"));

        let with_443 = make_opn1_header("router.example.com:443");
        assert!(with_443.verify_binding_proof_for_authority("router.example.com"));
        assert!(with_443.verify_binding_proof_for_authority("router.example.com:443"));

        // Bracketed IPv6 default port normalization.
        let ipv6 = make_opn1_header("[::1]");
        assert!(ipv6.verify_binding_proof_for_authority("[::1]:443"));
        assert!(!ipv6.verify_binding_proof_for_authority("[::1]:8443"));

        // Non-default port mismatches are rejected.
        assert!(!portless.verify_binding_proof_for_authority("router.example.com:8443"));
        assert!(!with_443.verify_binding_proof_for_authority("router.example.com:8443"));
        let with_8443 = make_opn1_header("router.example.com:8443");
        assert!(with_8443.verify_binding_proof_for_authority("router.example.com:8443"));
        assert!(!with_8443.verify_binding_proof_for_authority("router.example.com:443"));
        assert!(!with_8443.verify_binding_proof_for_authority("router.example.com"));

        // Different hostnames are rejected with explicit AuthorityMismatch reason.
        assert_eq!(
            portless.check_binding_proof_for_authority("other.example.com:443"),
            Err(BindingProofFailure::AuthorityMismatch {
                proof_authority: "router.example.com".to_owned(),
                expected_authority: "other.example.com:443".to_owned(),
            })
        );
        // Leading-zero port does not alias `:443`.
        assert!(!portless.verify_binding_proof_for_authority("router.example.com:0443"));
    }

    #[test]
    fn gate_table_notify_changed_wakes_waiters_without_allocating_unwatched_slots() {
        let table = GateTable::default();
        // Calling notify_changed for an unwatched space does not allocate a slot.
        table.notify_changed("did:cf:unwatched");
        assert!(table.slots().is_empty());

        // Watching a space allocates its slot; notify_changed wakes the watcher
        // without altering open/closed state.
        let rx = table.changes("did:cf:watched");
        assert!(!rx.has_changed().unwrap());
        assert_eq!(
            table.admit_local("did:cf:watched").unwrap_err(),
            GateRefusal::GateClosed { current: None }
        );
        table.notify_changed("did:cf:watched");
        assert!(rx.has_changed().unwrap());
        assert_eq!(
            table.admit_local("did:cf:watched").unwrap_err(),
            GateRefusal::GateClosed { current: None }
        );
    }

    fn make_delegated_opn1_header(
        header_principal: PrincipalId,
        signer_key: &SigningKey,
        authority: &str,
        delegation: &SessionDelegation,
        client_kind: &ClientKind,
    ) -> StreamOpenHeader {
        let router_did = SigningKey::from_seed(&[98; 32]).did().to_string();
        let challenge_nonce = [0x41u8; OPEN_NONCE_LEN];
        let client_nonce = [0x42u8; OPEN_NONCE_LEN];
        let anchor = commonfabric_core_identity::session_anchor(
            &router_did,
            &challenge_nonce,
            &client_nonce,
            signer_key.public_key(),
        );
        let binding = SessionBinding {
            slot: 1,
            anchor,
            render_validity_ms: 60_000,
            public_key: Box::new(*signer_key.public_key()),
        };
        let statement = commonfabric_core_protocol::lifecycle::open_bytes(
            &challenge_nonce,
            &router_did,
            authority,
        );
        let detached = &signer_key.try_sign_cose(&statement).unwrap();
        let proof = SessionBinding::encode_open_proof(
            &router_did,
            authority,
            &challenge_nonce,
            &client_nonce,
            detached,
        )
        .unwrap();
        StreamOpenHeader {
            session_id: [7; 16],
            principal: header_principal,
            space: MlDsa65Did::from_digest(SigningKey::from_seed(&[10; 32]).did().digest()),
            target_epoch: 1,
            binding: Some(binding),
            extensions: BTreeMap::new(),
        }
        .with_binding_proof(proof)
        .with_client_kind(client_kind)
        .with_delegation(delegation)
        .unwrap()
    }

    #[test]
    fn client_kind_extension_round_trip_and_validation() {
        let base = make_opn1_header("router.example.com");
        assert!(!base.extensions.contains_key(&EXTENSION_CLIENT_KIND));
        assert_eq!(base.client_kind(), Ok(ClientKind::Row));

        // Row is a no-op and inserts no extension tag.
        let row = base.clone().with_client_kind(&ClientKind::Row);
        assert!(!row.extensions.contains_key(&EXTENSION_CLIENT_KIND));
        assert_eq!(row.client_kind(), Ok(ClientKind::Row));

        // Engine round-trips cleanly.
        let engine = ClientKind::Engine(CoreSupport {
            formats: vec![1, 2],
            profiles: vec![
                commonfabric_core_verify::BOOTSTRAP_EXECUTION_PROFILE.0,
                [0xAB; 32],
            ],
        });
        let with_engine = base.clone().with_client_kind(&engine);
        assert!(with_engine.extensions.contains_key(&EXTENSION_CLIENT_KIND));
        assert_eq!(with_engine.client_kind(), Ok(engine.clone()));
        let encoded = with_engine.encode();
        let (decoded, len) = StreamOpenHeader::decode(&encoded).unwrap();
        assert_eq!(len, encoded.len());
        assert_eq!(decoded, with_engine);
        assert_eq!(decoded.client_kind(), Ok(engine));

        // Setting Row removes a previously attached Engine extension.
        let cleared = with_engine.with_client_kind(&ClientKind::Row);
        assert!(!cleared.extensions.contains_key(&EXTENSION_CLIENT_KIND));
        assert_eq!(cleared.client_kind(), Ok(ClientKind::Row));

        // Malformed payloads are rejected by both `client_kind()` and `decode()`.
        let mut valid_engine_bytes = encode_engine_capabilities(&CoreSupport {
            formats: vec![1],
            profiles: vec![[0x11; 32]],
        });
        let mut trailing = valid_engine_bytes.clone();
        trailing.push(0);
        let mut truncated = valid_engine_bytes.clone();
        truncated.pop();
        valid_engine_bytes[0] = 2; // invalid tag byte
        let mut wrong_zero = encode_engine_capabilities(&CoreSupport {
            formats: vec![],
            profiles: vec![],
        });
        wrong_zero[0] = 0;
        let too_many_formats = encode_engine_capabilities(&CoreSupport {
            formats: vec![1; MAX_CLIENT_KIND_ENTRIES + 1],
            profiles: vec![],
        });
        let too_many_profiles = encode_engine_capabilities(&CoreSupport {
            formats: vec![1],
            profiles: vec![[0; 32]; MAX_CLIENT_KIND_ENTRIES + 1],
        });

        for bad in [
            vec![],
            wrong_zero,
            valid_engine_bytes,
            trailing,
            truncated,
            too_many_formats,
            too_many_profiles,
        ] {
            let mut h = base.clone();
            h.extensions.insert(EXTENSION_CLIENT_KIND, bad);
            assert_eq!(h.client_kind(), Err(WireError::Extension));
            assert_eq!(
                StreamOpenHeader::decode(&h.encode()),
                Err(WireError::Extension)
            );
        }
    }

    #[test]
    fn delegation_extension_round_trip_and_opn1_verification() {
        use commonfabric_core_identity::{
            Covered, Delegation, Kind, ReadDelegation, ReadsFor, Role as Ceiling, Scope,
        };

        let person_key = SigningKey::from_seed(&[21; 32]);
        let persona_key = SigningKey::from_seed(&[22; 32]);
        let device_key = SigningKey::from_seed(&[23; 32]);
        let now_ms = crate::lifecycle::now();

        let rep = Delegation::issue(
            &persona_key,
            device_key.did().clone(),
            Some(SigningKey::from_seed(&[98; 32]).did().clone()),
            Kind::Represents,
            Scope::ALL,
            now_ms.saturating_sub(1_000),
            Some(now_ms + 3_600_000),
        )
        .unwrap()
        .encode()
        .unwrap();
        let reads_for = ReadDelegation::issue(
            &person_key,
            persona_key.did().clone(),
            Some(SigningKey::from_seed(&[98; 32]).did().clone()),
            ReadsFor,
            Scope {
                spaces: Covered::Only(vec![person_key.did().clone()]),
                role: Ceiling::Reader,
                verbs: Covered::Only(vec![]),
                reads: None,
                further: false,
            },
            now_ms.saturating_sub(1_000),
            Some(now_ms + 3_600_000),
        )
        .unwrap()
        .encode()
        .unwrap();

        let delegation = SessionDelegation {
            chain: vec![rep.clone()],
            scope: None,
            reads_for: Some(reads_for.clone()),
        };
        let engine = ClientKind::Engine(CoreSupport {
            formats: vec![1],
            profiles: vec![commonfabric_core_verify::BOOTSTRAP_EXECUTION_PROFILE.0],
        });
        let header = make_delegated_opn1_header(
            PrincipalId(persona_key.did().digest()),
            &device_key,
            "router.example.com",
            &delegation,
            &engine,
        );

        let encoded = header.encode();
        assert!(
            encoded.len() <= MAX_HEADER_BYTES,
            "encoded header {} bytes exceeds MAX_HEADER_BYTES {}",
            encoded.len(),
            MAX_HEADER_BYTES
        );
        let (decoded, len) = StreamOpenHeader::decode(&encoded).unwrap();
        assert_eq!(len, encoded.len());
        assert_eq!(decoded, header);
        assert_eq!(decoded.client_kind(), Ok(engine.clone()));
        assert_eq!(decoded.delegation(), Ok(Some(delegation)));
        assert!(decoded.verify_binding_proof());
        assert_eq!(
            decoded.check_binding_proof_for_authority("router.example.com:443"),
            Ok(())
        );
        assert_eq!(
            decoded.check_binding_proof_for_authority("other.example.com"),
            Err(BindingProofFailure::AuthorityMismatch {
                proof_authority: "router.example.com".to_owned(),
                expected_authority: "other.example.com".to_owned(),
            })
        );

        // A full 4-link Represents chain + scope + reads_for stays well within
        // MAX_EXTENSION_BYTES (64 KiB) and MAX_HEADER_BYTES (96 KiB).
        let hop1 = SigningKey::from_seed(&[31; 32]);
        let hop2 = SigningKey::from_seed(&[32; 32]);
        let hop3 = SigningKey::from_seed(&[33; 32]);
        let hop4 = SigningKey::from_seed(&[34; 32]);
        let chain4 = vec![
            Delegation::issue(
                &persona_key,
                hop1.did().clone(),
                Some(SigningKey::from_seed(&[98; 32]).did().clone()),
                Kind::Represents,
                Scope::ALL,
                now_ms.saturating_sub(1_000),
                Some(now_ms + 3_600_000),
            )
            .unwrap()
            .encode()
            .unwrap(),
            Delegation::issue(
                &hop1,
                hop2.did().clone(),
                Some(SigningKey::from_seed(&[98; 32]).did().clone()),
                Kind::Represents,
                Scope::ALL,
                now_ms.saturating_sub(1_000),
                Some(now_ms + 3_600_000),
            )
            .unwrap()
            .encode()
            .unwrap(),
            Delegation::issue(
                &hop2,
                hop3.did().clone(),
                Some(SigningKey::from_seed(&[98; 32]).did().clone()),
                Kind::Represents,
                Scope::ALL,
                now_ms.saturating_sub(1_000),
                Some(now_ms + 3_600_000),
            )
            .unwrap()
            .encode()
            .unwrap(),
            Delegation::issue(
                &hop3,
                hop4.did().clone(),
                Some(SigningKey::from_seed(&[98; 32]).did().clone()),
                Kind::Represents,
                Scope::ALL,
                now_ms.saturating_sub(1_000),
                Some(now_ms + 3_600_000),
            )
            .unwrap()
            .encode()
            .unwrap(),
        ];
        let scope_bytes = Scope {
            spaces: Covered::All,
            role: Ceiling::Writer,
            verbs: Covered::All,
            reads: None,
            further: false,
        }
        .encode()
        .unwrap();
        let del4 = SessionDelegation {
            chain: chain4,
            scope: Some(scope_bytes),
            reads_for: Some(reads_for),
        };
        assert!(del4.encode().unwrap().len() <= MAX_EXTENSION_BYTES);
        let h4 = make_delegated_opn1_header(
            PrincipalId(persona_key.did().digest()),
            &hop4,
            "router.example.com",
            &del4,
            &engine,
        );
        let enc4 = h4.encode();
        assert!(enc4.len() <= MAX_HEADER_BYTES);
        let (dec4, len4) = StreamOpenHeader::decode(&enc4).unwrap();
        assert_eq!(len4, enc4.len());
        assert_eq!(dec4, h4);
        assert!(dec4.verify_binding_proof_for_authority("router.example.com"));
    }

    #[test]
    fn delegation_extension_rejects_forged_expired_wrong_principal_and_malformed() {
        use commonfabric_core_identity::{
            Covered, Delegation, Kind, ReadDelegation, ReadsFor, Role as Ceiling, Scope,
        };

        let person_key = SigningKey::from_seed(&[41; 32]);
        let persona_key = SigningKey::from_seed(&[42; 32]);
        let device_key = SigningKey::from_seed(&[43; 32]);
        let other_key = SigningKey::from_seed(&[44; 32]);
        let now_ms = crate::lifecycle::now();

        let valid_rep = Delegation::issue(
            &persona_key,
            device_key.did().clone(),
            Some(SigningKey::from_seed(&[98; 32]).did().clone()),
            Kind::Represents,
            Scope::ALL,
            now_ms.saturating_sub(1_000),
            Some(now_ms + 3_600_000),
        )
        .unwrap()
        .encode()
        .unwrap();

        // 1. Forged delegation signature.
        let mut forged_rep = valid_rep.clone();
        *forged_rep.last_mut().unwrap() ^= 1;
        let forged_header = make_delegated_opn1_header(
            PrincipalId(persona_key.did().digest()),
            &device_key,
            "router.example.com",
            &SessionDelegation {
                chain: vec![forged_rep],
                scope: None,
                reads_for: None,
            },
            &ClientKind::Row,
        );
        assert!(!forged_header.verify_binding_proof());
        assert_eq!(
            forged_header.check_binding_proof_for_authority("router.example.com"),
            Err(BindingProofFailure::InvalidDelegation)
        );
        assert_eq!(
            StreamOpenHeader::decode(&forged_header.encode()),
            Err(WireError::Extension)
        );

        // 2. Expired delegation.
        let expired_rep = Delegation::issue(
            &persona_key,
            device_key.did().clone(),
            Some(SigningKey::from_seed(&[98; 32]).did().clone()),
            Kind::Represents,
            Scope::ALL,
            now_ms.saturating_sub(10_000),
            Some(now_ms.saturating_sub(1_000)),
        )
        .unwrap()
        .encode()
        .unwrap();
        let expired_header = make_delegated_opn1_header(
            PrincipalId(persona_key.did().digest()),
            &device_key,
            "router.example.com",
            &SessionDelegation {
                chain: vec![expired_rep],
                scope: None,
                reads_for: None,
            },
            &ClientKind::Row,
        );
        assert!(!expired_header.verify_binding_proof());
        assert_eq!(
            expired_header.check_binding_proof_for_authority("router.example.com"),
            Err(BindingProofFailure::InvalidDelegation)
        );
        assert_eq!(
            StreamOpenHeader::decode(&expired_header.encode()),
            Err(WireError::Extension)
        );

        // 3. Wrong header.principal (device DID instead of persona DID).
        let wrong_principal = make_delegated_opn1_header(
            PrincipalId(device_key.did().digest()),
            &device_key,
            "router.example.com",
            &SessionDelegation {
                chain: vec![valid_rep.clone()],
                scope: None,
                reads_for: None,
            },
            &ClientKind::Row,
        );
        assert!(!wrong_principal.verify_binding_proof());
        assert_eq!(
            wrong_principal.check_binding_proof_for_authority("router.example.com"),
            Err(BindingProofFailure::InvalidDelegation)
        );
        assert_eq!(
            StreamOpenHeader::decode(&wrong_principal.encode()),
            Err(WireError::Extension)
        );

        // 4. Wrong binding signer key (other_key instead of device_key).
        let wrong_signer = make_delegated_opn1_header(
            PrincipalId(persona_key.did().digest()),
            &other_key,
            "router.example.com",
            &SessionDelegation {
                chain: vec![valid_rep.clone()],
                scope: None,
                reads_for: None,
            },
            &ClientKind::Row,
        );
        assert!(!wrong_signer.verify_binding_proof());
        assert_eq!(
            wrong_signer.check_binding_proof_for_authority("router.example.com"),
            Err(BindingProofFailure::InvalidDelegation)
        );
        assert_eq!(
            StreamOpenHeader::decode(&wrong_signer.encode()),
            Err(WireError::Extension)
        );

        // 5. Empty SessionDelegation cannot bypass binding.public_key != header.principal.
        let empty_bypass = make_delegated_opn1_header(
            PrincipalId(persona_key.did().digest()),
            &device_key,
            "router.example.com",
            &SessionDelegation::default(),
            &ClientKind::Row,
        );
        assert!(!empty_bypass.verify_binding_proof());
        assert_eq!(
            StreamOpenHeader::decode(&empty_bypass.encode()),
            Err(WireError::Extension)
        );

        // 6. Expired reads_for grant is rejected.
        let expired_reads_for = ReadDelegation::issue(
            &person_key,
            persona_key.did().clone(),
            Some(SigningKey::from_seed(&[98; 32]).did().clone()),
            ReadsFor,
            Scope {
                spaces: Covered::Only(vec![person_key.did().clone()]),
                role: Ceiling::Reader,
                verbs: Covered::Only(vec![]),
                reads: None,
                further: false,
            },
            now_ms.saturating_sub(10_000),
            Some(now_ms.saturating_sub(1_000)),
        )
        .unwrap()
        .encode()
        .unwrap();
        let bad_reads_for = make_delegated_opn1_header(
            PrincipalId(persona_key.did().digest()),
            &device_key,
            "router.example.com",
            &SessionDelegation {
                chain: vec![valid_rep.clone()],
                scope: None,
                reads_for: Some(expired_reads_for),
            },
            &ClientKind::Row,
        );
        assert!(!bad_reads_for.verify_binding_proof());
        assert_eq!(
            StreamOpenHeader::decode(&bad_reads_for.encode()),
            Err(WireError::Extension)
        );

        // 7. Truncated / malformed EXTENSION_DELEGATION wire encodings never fall back,
        //    and SessionDelegation::encode validates bounds without panicking.
        let valid_bytes = SessionDelegation {
            chain: vec![valid_rep],
            scope: None,
            reads_for: None,
        }
        .encode()
        .unwrap();
        let mut trailing = valid_bytes.clone();
        trailing.push(0);
        let mut truncated = valid_bytes.clone();
        truncated.pop();
        assert_eq!(
            SessionDelegation {
                chain: vec![vec![1]; commonfabric_core_identity::MAX_DELEGATION_CHAIN_LEN + 1],
                scope: None,
                reads_for: None,
            }
            .encode(),
            Err(WireError::Extension)
        );
        assert_eq!(
            SessionDelegation {
                chain: vec![vec![0; MAX_DELEGATION_BYTES + 1]],
                scope: None,
                reads_for: None,
            }
            .encode(),
            Err(WireError::Extension)
        );
        assert_eq!(
            SessionDelegation {
                chain: vec![vec![0; 40_000], vec![0; 40_000]],
                scope: None,
                reads_for: None,
            }
            .encode(),
            Err(WireError::Extension)
        );
        let mut too_long_chain =
            vec![(commonfabric_core_identity::MAX_DELEGATION_CHAIN_LEN + 1) as u8];
        for _ in 0..=commonfabric_core_identity::MAX_DELEGATION_CHAIN_LEN {
            too_long_chain.extend(1u32.to_le_bytes());
            too_long_chain.push(1);
        }
        too_long_chain.extend([0, 0]);
        for bad in [
            vec![],
            vec![0, 2, 0], // invalid has_scope flag
            vec![0, 0, 2], // invalid has_reads_for flag
            trailing,
            truncated,
            too_long_chain,
        ] {
            let mut h = make_opn1_header("router.example.com");
            h.extensions.insert(EXTENSION_DELEGATION, bad);
            assert_eq!(h.delegation(), Err(WireError::Extension));
            assert!(!h.verify_binding_proof());
            assert_eq!(
                h.check_binding_proof_for_authority("router.example.com"),
                Err(BindingProofFailure::InvalidDelegation)
            );
            assert_eq!(
                StreamOpenHeader::decode(&h.encode()),
                Err(WireError::Extension)
            );
        }
    }

    #[test]
    fn admit_routed_accepts_delegated_engine_session_and_enforces_revocation_and_policy() {
        use commonfabric_core_abi::session::Closing;
        use commonfabric_core_identity::{
            Covered, Delegation, Kind, ReadDelegation, ReadsFor, Role as Ceiling, Scope, Target,
        };

        let server_key = SigningKey::from_seed(&[50; 32]);
        let person_key = SigningKey::from_seed(&[51; 32]);
        let persona_key = SigningKey::from_seed(&[52; 32]);
        let device_key = SigningKey::from_seed(&[53; 32]);
        let agent_key = SigningKey::from_seed(&[54; 32]);
        let deployment = crate::lifecycle::Deployment::new(
            server_key,
            crate::lifecycle::SessionConfig::default(),
        )
        .unwrap();
        let now_ms = crate::lifecycle::now();

        let rep = Delegation::issue(
            &persona_key,
            device_key.did().clone(),
            Some(SigningKey::from_seed(&[98; 32]).did().clone()),
            Kind::Represents,
            Scope::ALL,
            now_ms.saturating_sub(1_000),
            Some(now_ms + 3_600_000),
        )
        .unwrap();
        let reads_for = ReadDelegation::issue(
            &person_key,
            persona_key.did().clone(),
            Some(SigningKey::from_seed(&[98; 32]).did().clone()),
            ReadsFor,
            Scope {
                spaces: Covered::Only(vec![person_key.did().clone()]),
                role: Ceiling::Reader,
                verbs: Covered::Only(vec![]),
                reads: None,
                further: false,
            },
            now_ms.saturating_sub(1_000),
            Some(now_ms + 3_600_000),
        )
        .unwrap();
        let delegation = SessionDelegation {
            chain: vec![rep.encode().unwrap()],
            scope: None,
            reads_for: Some(reads_for.encode().unwrap()),
        };
        let engine = ClientKind::Engine(CoreSupport {
            formats: vec![1],
            profiles: vec![commonfabric_core_verify::BOOTSTRAP_EXECUTION_PROFILE.0],
        });
        let header = make_delegated_opn1_header(
            PrincipalId(persona_key.did().digest()),
            &device_key,
            "router.example.com",
            &delegation,
            &engine,
        );
        assert_eq!(
            header.check_binding_proof_for_authority("router.example.com"),
            Ok(())
        );

        let lease = deployment
            .admit_routed(
                header.principal,
                header.binding.as_ref(),
                true,
                Some(&delegation),
                &engine,
                "router.example.com",
                Some("router.test".to_owned()),
                header.opened_on().as_ref(),
                true,
            )
            .expect("valid delegated Engine session must be admitted");
        assert!(lease.engine);
        assert!(lease.signed);
        let verified = lease.verified().unwrap();
        assert_eq!(verified.principal(), persona_key.did());
        assert_eq!(
            verified.access_principal(),
            PrincipalId(persona_key.did().digest())
        );
        assert_eq!(verified.signer(), device_key.did());
        assert!(!verified.acts_for());
        assert_eq!(
            verified.reader(&person_key.did().digest()),
            Some(PrincipalId(person_key.did().digest()))
        );
        drop(lease);

        // The client opened its session on another server, or on none that the
        // proof names.
        for server in [Some(person_key.did()), None] {
            assert_eq!(
                deployment
                    .admit_routed(
                        header.principal,
                        header.binding.as_ref(),
                        true,
                        Some(&delegation),
                        &engine,
                        "router.example.com",
                        None,
                        server,
                        true,
                    )
                    .err(),
                Some(Closing::Authority)
            );
        }

        // Delegated sessions require a verified binding even when require_binding is false.
        assert_eq!(
            deployment
                .admit_routed(
                    header.principal,
                    None,
                    false,
                    Some(&delegation),
                    &engine,
                    "router.example.com",
                    None,
                    header.opened_on().as_ref(),
                    false,
                )
                .err(),
            Some(Closing::Authority)
        );
        assert_eq!(
            deployment
                .admit_routed(
                    header.principal,
                    header.binding.as_ref(),
                    false,
                    Some(&delegation),
                    &engine,
                    "router.example.com",
                    None,
                    header.opened_on().as_ref(),
                    false,
                )
                .err(),
            Some(Closing::Authority)
        );

        // Engine clients lacking format 1 or BOOTSTRAP_EXECUTION_PROFILE are rejected.
        for unsupported_engine in [
            ClientKind::Engine(CoreSupport {
                formats: vec![2],
                profiles: vec![commonfabric_core_verify::BOOTSTRAP_EXECUTION_PROFILE.0],
            }),
            ClientKind::Engine(CoreSupport {
                formats: vec![1],
                profiles: vec![[0xAA; 32]],
            }),
        ] {
            assert_eq!(
                deployment
                    .admit_routed(
                        header.principal,
                        header.binding.as_ref(),
                        true,
                        Some(&delegation),
                        &unsupported_engine,
                        "router.example.com",
                        None,
                        header.opened_on().as_ref(),
                        true,
                    )
                    .err(),
                Some(Closing::Features)
            );
        }

        // Wrong header.principal is rejected by admit_routed even if caller bypassed decode.
        assert_eq!(
            deployment
                .admit_routed(
                    PrincipalId(device_key.did().digest()),
                    header.binding.as_ref(),
                    true,
                    Some(&delegation),
                    &engine,
                    "router.example.com",
                    None,
                    header.opened_on().as_ref(),
                    true,
                )
                .err(),
            Some(Closing::Authority)
        );

        // ActsFor chain: Control::Welcome.principal is the agent; access_principal is the person.
        let acts_for = Delegation::issue(
            &person_key,
            agent_key.did().clone(),
            Some(SigningKey::from_seed(&[98; 32]).did().clone()),
            Kind::ActsFor,
            Scope::ALL,
            now_ms.saturating_sub(1_000),
            Some(now_ms + 60_000),
        )
        .unwrap();
        let acts_for_del = SessionDelegation {
            chain: vec![acts_for.encode().unwrap()],
            scope: None,
            reads_for: None,
        };
        let acts_for_header = make_delegated_opn1_header(
            PrincipalId(agent_key.did().digest()),
            &agent_key,
            "router.example.com",
            &acts_for_del,
            &ClientKind::Row,
        );
        let acts_lease = deployment
            .admit_routed(
                acts_for_header.principal,
                acts_for_header.binding.as_ref(),
                true,
                Some(&acts_for_del),
                &ClientKind::Row,
                "router.example.com",
                None,
                acts_for_header.opened_on().as_ref(),
                true,
            )
            .expect("valid ActsFor session must be admitted");
        assert!(!acts_lease.engine);
        let acts_verified = acts_lease.verified().unwrap();
        assert_eq!(acts_verified.principal(), agent_key.did());
        assert_eq!(
            acts_verified.access_principal(),
            PrincipalId(person_key.did().digest())
        );
        assert!(acts_verified.acts_for());
        drop(acts_lease);

        // A delegation that names this host is refused where the client's
        // proof names no server.
        let here = Delegation::issue(
            &person_key,
            agent_key.did().clone(),
            Some(deployment.key.did().clone()),
            Kind::ActsFor,
            Scope::ALL,
            now_ms.saturating_sub(1_000),
            Some(now_ms + 60_000),
        )
        .unwrap();
        let here = SessionDelegation {
            chain: vec![here.encode().unwrap()],
            scope: None,
            reads_for: None,
        };
        let admit = |server| {
            deployment.admit_routed(
                acts_for_header.principal,
                acts_for_header.binding.as_ref(),
                true,
                Some(&here),
                &ClientKind::Row,
                "router.example.com",
                None,
                server,
                true,
            )
        };
        assert_eq!(admit(None).err(), Some(Closing::Authority));
        drop(admit(Some(deployment.key.did())).expect("the proof names this host"));

        // Revoking the persona -> device delegation rejects admission immediately.
        deployment
            .config
            .delegations
            .as_ref()
            .unwrap()
            .revocations
            .record(persona_key.did(), &Target::Id(rep.id))
            .unwrap();
        assert_eq!(
            deployment
                .admit_routed(
                    header.principal,
                    header.binding.as_ref(),
                    true,
                    Some(&delegation),
                    &engine,
                    "router.example.com",
                    None,
                    header.opened_on().as_ref(),
                    true,
                )
                .err(),
            Some(Closing::Authority)
        );
    }
}
