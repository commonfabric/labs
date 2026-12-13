//! One-use WebSocket challenges signed by an authorized ML-DSA-65 identity.

use std::{
    collections::{BTreeMap, HashSet},
    net::{Ipv4Addr, Ipv6Addr},
    time::{Duration, Instant},
};

use axum::http::uri::Authority;
use commonfabric_core_exec::roles::{SpaceRoles, role};
use commonfabric_core_identity::{
    IdentityError, MlDsa65Did, PRINCIPAL_SIGNATURE_LEN, SigningKey, verify_principal_signature,
};
use commonfabric_core_store::events::PrincipalId;
use serde::{Deserialize, Serialize};
use tokio::sync::Semaphore;

/// The WebSocket subprotocol selected before the authentication exchange.
pub const PROTOCOL: &str = "cf-row-v1";

const DOMAIN: &[u8] = b"commonfabric-row-session/v1\0";

/// A challenge and the server identity to which the proof must be bound.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Challenge {
    pub server: String,
    pub nonce: String,
}

impl Challenge {
    /// Returns the bytes to sign after checking the server identity.
    pub fn signing_bytes(&self, expected_server: &str) -> Option<Vec<u8>> {
        if self.server != expected_server {
            return None;
        }
        let server = parse_did(expected_server)?;
        let nonce = decode_hex::<32>(&self.nonce)?;
        Some([DOMAIN, server.digest().as_slice(), nonce.as_ref()].concat())
    }

    /// Creates the signed proof sent in the WebSocket's authentication exchange.
    pub fn proof(&self, identity: &SigningKey, expected_server: &str) -> Option<String> {
        let signature = identity
            .try_sign(&self.signing_bytes(expected_server)?)
            .ok()?;
        Some(format!(
            "cf-auth.{}.{}.{}",
            self.nonce,
            identity.did(),
            hex(&signature),
        ))
    }
}

/// The authorized signers and bounded challenge state of one HTTP server.
pub struct Auth {
    server: String,
    signers: SpaceRoles,
    spaces: BTreeMap<[u8; 32], SpaceRoles>,
    dev: Vec<SigningKey>,
    pub(crate) dev_origins: BTreeMap<String, Authority>,
    pub(crate) deployment: Option<crate::lifecycle::Deployment>,
    pub(crate) peers: Option<std::sync::Arc<crate::peers::PeerPool>>,
    pending: Semaphore,
    lifetime: Duration,
}

impl Auth {
    /// Configures an explicitly provisioned server identity and its signers.
    /// Development signers are freshly generated and never returned to callers.
    pub fn new(
        server: MlDsa65Did,
        allowed: impl IntoIterator<Item = MlDsa65Did>,
        dev_principals: usize,
        lifetime: Duration,
        max_challenges: usize,
    ) -> Result<Self, IdentityError> {
        let dev = (0..dev_principals)
            .map(|_| SigningKey::generate())
            .collect::<Result<Vec<_>, _>>()?;
        let mut allowed: HashSet<_> = allowed.into_iter().map(principal).collect();
        allowed.extend(dev.iter().map(|key| PrincipalId(key.did().digest())));
        Ok(Self {
            server: server.to_string(),
            signers: SpaceRoles::provisioned(allowed),
            spaces: BTreeMap::new(),
            dev,
            dev_origins: BTreeMap::new(),
            deployment: None,
            peers: None,
            pending: Semaphore::new(max_challenges),
            lifetime,
        })
    }

    /// Binds binary sessions to the provisioned deployment DID.
    pub fn with_sessions(
        mut self,
        key: SigningKey,
        config: crate::lifecycle::SessionConfig,
    ) -> crate::HostResult<Self> {
        if key.did().as_str() != self.server {
            return Err("Deployment signer does not match server DID".into());
        }
        self.deployment = Some(crate::lifecycle::Deployment::new(key, config)?);
        Ok(self)
    }

    /// Returns the operator handle for this deployment.
    pub fn sessions(&self) -> Option<crate::lifecycle::Sessions> {
        Some(self.deployment.as_ref()?.sessions.clone())
    }

    /// Loads the operator's raw 32-byte seed outside the static asset tree.
    pub(crate) fn provision(self, static_dir: &std::path::Path) -> crate::HostResult<Self> {
        if self.deployment.is_some() {
            return Ok(self);
        }
        let Some(file) = std::env::var_os("CF_ROW_SIGNING_SEED_FILE") else {
            return Ok(self);
        };
        let path = std::fs::canonicalize(file)?;
        if path.starts_with(static_dir) {
            return Err("Deployment seed must be outside the static asset tree".into());
        }
        let seed: [u8; 32] = std::fs::read(path)?
            .try_into()
            .map_err(|_| "Expected a 32-byte deployment seed")?;
        let config = crate::lifecycle::SessionConfig {
            authority: std::env::var("CF_ROW_AUTHORITY").ok(),
            ..Default::default()
        };
        self.with_sessions(SigningKey::from_seed(&seed), config)
    }

    /// Supplies founding principals for spaces without a durable ACL.
    pub fn with_pattern_owners(
        mut self,
        owners: BTreeMap<String, String>,
    ) -> crate::HostResult<Self> {
        for (space, did) in owners {
            let id = space_digest(&space).ok_or("Invalid pattern owner space ID")?;
            let owner = principal(parse_did(&did).ok_or("Invalid pattern owner DID")?);
            if role(owner, &self.signers).is_none() {
                return Err("Pattern owner must be an authorized principal".into());
            }
            if self
                .spaces
                .insert(id, self.signers.clone().with_owner(owner))
                .is_some()
            {
                return Err("Duplicate pattern owner space ID".into());
            }
        }
        Ok(self)
    }

    pub(crate) fn pattern_space(&self, space: &[u8]) -> SpaceRoles {
        self.spaces.get(space).unwrap_or(&self.signers).clone()
    }

    pub(crate) fn signers(&self) -> &SpaceRoles {
        &self.signers
    }

    /// Adds exact browser origins for loopback-proxied development sessions.
    pub fn with_dev_origins(mut self, origins: Vec<String>) -> crate::HostResult<Self> {
        for (index, origin) in origins.into_iter().enumerate() {
            let authority = dev_authority(&origin).ok_or_else(|| {
                format!(
                    "Invalid development origin #{} in dev_origins or --dev-origin. \
                     Expected http://host or https://host with an optional port and \
                     no wildcard, credentials, path, query or fragment",
                    index + 1
                )
            })?;
            self.dev_origins.insert(origin, authority);
        }
        Ok(self)
    }

    /// Returns the identities provisioned for this space.
    pub fn principals(&self) -> Vec<PrincipalId> {
        self.signers.principals()
    }

    /// Returns the development signers in selector order.
    pub fn viewers(&self) -> Vec<String> {
        self.dev.iter().map(|key| key.did().to_string()).collect()
    }

    /// Reports whether local development signing is enabled.
    pub fn development_enabled(&self) -> bool {
        !self.dev.is_empty()
    }

    /// Issues a short-lived challenge owned by the upgrading connection.
    pub(crate) fn challenge(&self) -> Option<PendingChallenge<'_>> {
        let permit = self.pending.try_acquire().ok()?;
        let mut nonce = [0; 32];
        getrandom::fill(&mut nonce).ok()?;
        Some(PendingChallenge {
            message: Challenge {
                server: self.server.clone(),
                nonce: hex(&nonce),
            },
            expires: Instant::now().checked_add(self.lifetime)?,
            _permit: permit,
        })
    }

    /// Signs the challenge supplied by a same-origin development tab.
    pub(crate) fn development_proof(&self, index: usize, challenge: &Challenge) -> Option<String> {
        challenge.proof(self.dev.get(index)?, &self.server)
    }

    /// Verifies and consumes the connection's challenge.
    pub(crate) fn authenticate(
        &self,
        challenge: PendingChallenge<'_>,
        proof: &str,
    ) -> Option<PrincipalId> {
        let mut fields = proof.strip_prefix("cf-auth.")?.split('.');
        if fields.next()? != challenge.message.nonce || Instant::now() >= challenge.expires {
            return None;
        }
        let key = parse_did(fields.next()?)?;
        let proof = fields.next()?;
        let identity = PrincipalId(key.digest());
        if fields.next().is_some() || role(identity, &self.signers).is_none() {
            return None;
        }
        let payload = challenge.message.signing_bytes(&self.server)?;
        let signature = decode_hex::<PRINCIPAL_SIGNATURE_LEN>(proof)?;
        verify_principal_signature(key.as_str(), &payload, &signature).ok()?;
        (Instant::now() < challenge.expires).then_some(identity)
    }
}

/// Parses the authority alone so a trailing slash cannot become an implicit path.
fn dev_authority(origin: &str) -> Option<Authority> {
    let raw = origin
        .strip_prefix("https://")
        .or_else(|| origin.strip_prefix("http://"))?;
    if raw.contains(['@', '*']) {
        return None;
    }
    let authority = raw.parse::<Authority>().ok()?;
    let host = authority.host();
    let suffix = raw.strip_prefix(host)?;
    if !suffix.is_empty() {
        let port = suffix.strip_prefix(':')?;
        if !port.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        port.parse::<u16>().ok()?;
    }
    if let Some(ip) = host.strip_prefix('[') {
        ip.strip_suffix(']')?.parse::<Ipv6Addr>().ok()?;
    } else {
        let name = host.strip_suffix('.').unwrap_or(host);
        if name.bytes().all(|b| b.is_ascii_digit() || b == b'.') {
            name.parse::<Ipv4Addr>().ok()?;
        } else if name.len() > 253
            || !name.split('.').all(|label| {
                (1..=63).contains(&label.len())
                    && !label.starts_with('-')
                    && !label.ends_with('-')
                    && label
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'-')
            })
        {
            return None;
        }
    }
    Some(authority)
}

/// One pending authentication attempt and its bounded handshake slot.
pub(crate) struct PendingChallenge<'a> {
    pub message: Challenge,
    pub expires: Instant,
    _permit: tokio::sync::SemaphorePermit<'a>,
}

/// Formats the compact identifier retained in a principal row.
pub fn did(digest: &[u8; 32]) -> String {
    MlDsa65Did::from_digest(*digest).to_string()
}

/// Parses the canonical identifier of a signing key or server.
pub fn parse_did(value: &str) -> Option<MlDsa65Did> {
    value.parse().ok()
}

/// Accepts a canonical space DID or the storage configuration's hex digest.
pub fn space_digest(value: &str) -> Option<[u8; 32]> {
    parse_did(value)
        .map(|id| id.digest())
        .or_else(|| decode_hex(value))
}

/// Independent entropy for an ephemeral space or an identity seed.
pub struct KeySeed([u8; 32]);

impl KeySeed {
    /// Consumes the seed for use as the space's local HMAC secret.
    pub fn to_bytes(self) -> [u8; 32] {
        self.0
    }

    /// Derives the public identifier of an ephemeral signer.
    pub fn verifying_key(&self) -> MlDsa65Did {
        SigningKey::from_seed(&self.0).did().clone()
    }
}

/// Obtains a fresh seed from the operating system.
pub fn random_key() -> Result<KeySeed, getrandom::Error> {
    let mut seed = [0; 32];
    getrandom::fill(&mut seed)?;
    Ok(KeySeed(seed))
}

fn principal(key: MlDsa65Did) -> PrincipalId {
    PrincipalId(key.digest())
}

/// Encodes a storage digest or a challenge field as lowercase hex.
pub fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write;
    let mut result = String::with_capacity(2 * bytes.len());
    for byte in bytes {
        write!(&mut result, "{byte:02x}").expect("format into string");
    }
    result
}

pub(crate) fn decode_hex<const N: usize>(text: &str) -> Option<[u8; N]> {
    let bytes = text.as_bytes();
    if bytes.len() != 2 * N {
        return None;
    }
    let mut output = [0; N];
    for (pair, byte) in bytes.chunks_exact(2).zip(&mut output) {
        *byte = digit(pair[0])? << 4 | digit(pair[1])?;
    }
    Some(output)
}

fn digit(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_pending_challenge_requires_its_own_signed_nonce() {
        let server = SigningKey::from_seed(&[1; 32]).did().clone();
        let identity = SigningKey::from_seed(&[2; 32]);
        let auth = Auth::new(
            server.clone(),
            [identity.did().clone()],
            0,
            Duration::from_secs(30),
            2,
        )
        .unwrap();
        let expected_server = server.to_string();
        let first = auth.challenge().unwrap();
        let second = auth.challenge().unwrap();
        let proof = first.message.proof(&identity, &expected_server).unwrap();
        assert_eq!(auth.authenticate(second, &proof), None);
        assert_eq!(
            auth.authenticate(first, &proof),
            Some(principal(identity.did().clone()))
        );
    }
}
