//! One-use WebSocket challenges signed by an authorized Ed25519 identity.

use std::{
    collections::{HashMap, HashSet},
    sync::Mutex,
    time::{Duration, Instant},
};

use commonfabric_core_store::events::PrincipalId;
use ed25519_dalek::{Signature, Signer, SigningKey, VerifyingKey};
use serde::{Deserialize, Serialize};

/// The WebSocket subprotocol returned to the client after authentication.
pub const PROTOCOL: &str = "cf-row-v1";

const DOMAIN: &[u8] = b"commonfabric-row-session/v1\0";
const DID_PREFIX: &str = "did:key:";
const ED25519_MULTICODEC: [u8; 2] = [0xed, 0x01];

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
        Some([DOMAIN, server.as_ref(), nonce.as_ref()].concat())
    }

    /// Creates the proof subprotocol offered alongside [PROTOCOL].
    pub fn proof(&self, identity: &SigningKey, expected_server: &str) -> Option<String> {
        let signature = identity.sign(&self.signing_bytes(expected_server)?);
        Some(format!(
            "cf-auth.{}.{}.{}",
            self.nonce,
            key_token(&identity.verifying_key()),
            hex(&signature.to_bytes()),
        ))
    }
}

/// The authorized signers and bounded challenge state of one HTTP server.
pub struct Auth {
    server: String,
    allowed: HashSet<PrincipalId>,
    dev: Vec<SigningKey>,
    pending: Mutex<HashMap<[u8; 32], Instant>>,
    lifetime: Duration,
    max_challenges: usize,
}

impl Auth {
    /// Configures an explicitly provisioned server identity and its signers.
    /// Development signers are freshly generated and never returned to callers.
    pub fn new(
        server: VerifyingKey,
        allowed: impl IntoIterator<Item = VerifyingKey>,
        dev_principals: usize,
        lifetime: Duration,
        max_challenges: usize,
    ) -> Result<Self, getrandom::Error> {
        let dev = (0..dev_principals)
            .map(|_| random_key())
            .collect::<Result<Vec<_>, _>>()?;
        let mut allowed: HashSet<_> = allowed.into_iter().map(principal).collect();
        allowed.extend(dev.iter().map(|key| principal(key.verifying_key())));
        Ok(Self {
            server: did(&server),
            allowed,
            dev,
            pending: Mutex::new(HashMap::new()),
            lifetime,
            max_challenges,
        })
    }

    /// Reports whether local development signing is enabled.
    pub fn development_enabled(&self) -> bool {
        !self.dev.is_empty()
    }

    /// Issues a short-lived challenge from the operating system's random source.
    pub fn challenge(&self) -> Option<Challenge> {
        let mut pending = self.pending.lock().expect("challenge lock");
        let now = Instant::now();
        pending.retain(|_, expires| *expires > now);
        if pending.len() >= self.max_challenges {
            return None;
        }
        let mut nonce = [0; 32];
        getrandom::fill(&mut nonce).ok()?;
        if pending.contains_key(&nonce) {
            return None;
        }
        pending.insert(nonce, now.checked_add(self.lifetime)?);
        Some(Challenge {
            server: self.server.clone(),
            nonce: hex(&nonce),
        })
    }

    /// Signs a fresh challenge with a local development identity.
    pub(crate) fn development_proof(&self, index: usize) -> Option<String> {
        let key = self.dev.get(index)?;
        self.challenge()?.proof(key, &self.server)
    }

    /// Verifies and consumes a proof before the WebSocket is upgraded.
    pub fn authenticate(&self, proof: &str) -> Option<PrincipalId> {
        let mut fields = proof.strip_prefix("cf-auth.")?.split('.');
        let nonce = decode_hex::<32>(fields.next()?)?;
        let key = parse_key_token(fields.next()?)?;
        let signature = Signature::from_bytes(&decode_hex::<64>(fields.next()?)?);
        let identity = principal(key);
        if fields.next().is_some() || !self.allowed.contains(&identity) {
            return None;
        }
        let challenge = Challenge {
            server: self.server.clone(),
            nonce: hex(&nonce),
        };
        let payload = challenge.signing_bytes(&self.server)?;
        {
            let pending = self.pending.lock().expect("challenge lock");
            if *pending.get(&nonce)? <= Instant::now() {
                return None;
            }
        }
        key.verify_strict(&payload, &signature).ok()?;
        let mut pending = self.pending.lock().expect("challenge lock");
        (pending.remove(&nonce)? > Instant::now()).then_some(identity)
    }
}

/// Returns the canonical Ed25519 did:key for a public key.
pub fn did(key: &VerifyingKey) -> String {
    format!("{DID_PREFIX}{}", key_token(key))
}

/// Parses a canonical Ed25519 did:key and rejects weak public keys.
pub fn parse_did(value: &str) -> Option<VerifyingKey> {
    parse_key_token(value.strip_prefix(DID_PREFIX)?)
}

fn key_token(key: &VerifyingKey) -> String {
    let bytes = [ED25519_MULTICODEC.as_slice(), key.as_bytes()].concat();
    format!("z{}", bs58::encode(bytes).into_string())
}

fn parse_key_token(token: &str) -> Option<VerifyingKey> {
    let encoded = token.strip_prefix('z')?;
    if encoded.len() != 47 {
        return None;
    }
    let mut raw = [0; 34];
    if bs58::decode(encoded).onto(&mut raw).ok()? != raw.len() {
        return None;
    }
    let key =
        VerifyingKey::from_bytes(raw.strip_prefix(&ED25519_MULTICODEC)?.try_into().ok()?).ok()?;
    (!key.is_weak()
        && key.to_edwards().compress().as_bytes() == key.as_bytes()
        && key_token(&key) == token)
        .then_some(key)
}

/// Generates an ephemeral Ed25519 key from the operating system's random source.
pub fn random_key() -> Result<SigningKey, getrandom::Error> {
    let mut seed = [0; 32];
    getrandom::fill(&mut seed)?;
    Ok(SigningKey::from_bytes(&seed))
}

fn principal(key: VerifyingKey) -> PrincipalId {
    PrincipalId(key.to_bytes())
}

pub(crate) fn hex(bytes: &[u8]) -> String {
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
