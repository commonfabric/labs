//! Canonical viewer statements use the shared Ed25519 did:key encoding.

use ed25519_dalek::{Signature, VerifyingKey};
use serde::{Deserialize, Serialize};
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Proof {
    viewer: String,
    pub consumer: String,
    pub recipient: String,
    pub source: String,
    pub export: String,
    pub generation: u64,
    expires: u64,
    signature: String,
}

pub(super) fn did(key: &VerifyingKey) -> String {
    let bytes = [&[0xed, 0x01][..], key.as_bytes()].concat();
    format!("did:key:z{}", bs58::encode(bytes).into_string())
}

impl Proof {
    pub(super) fn verify(&self, consumer: &str, source: &str, export: &str) -> Option<&str> {
        let now = SystemTime::now().duration_since(UNIX_EPOCH).ok()?.as_secs();
        if self.consumer != consumer
            || self.source != source
            || self.export != export
            || self.generation == 0
            || self.expires <= now
            || self.expires > now.saturating_add(300)
            || self.recipient.len() > 128
            || self.viewer.len() > 64
            || self.signature.len() > 96
        {
            return None;
        }
        let bytes = bs58::decode(self.viewer.strip_prefix("did:key:z")?)
            .into_vec()
            .ok()?;
        let raw = bytes.strip_prefix(&[0xed, 0x01])?;
        let key = VerifyingKey::from_bytes(raw.try_into().ok()?).ok()?;
        if did(&key) != self.viewer {
            return None;
        }
        let signature =
            Signature::from_slice(&bs58::decode(&self.signature).into_vec().ok()?).ok()?;
        // Both signers encode this ordered tuple as compact UTF-8 JSON.
        let data = serde_json::to_vec(&(
            "cf-row-viewer",
            1,
            &self.viewer,
            &self.consumer,
            &self.recipient,
            &self.source,
            &self.export,
            self.generation,
            self.expires,
        ))
        .ok()?;
        key.verify_strict(&data, &signature).ok()?;
        Some(&self.viewer)
    }
}
