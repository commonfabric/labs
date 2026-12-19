//! FOLLOW-41 material exchange on an authenticated server connection.
//! The connection identifies the reader. An empty proof denotes public access.

use crate::wire::{Reader, Writer};
use commonfabric_core_ir::bundle::content_hash;

pub const MATERIAL_REQUEST: u8 = 31;
pub const MATERIAL_RESPONSE: u8 = 32;

/// A plan, lock or bundle is addressed by the same SHA-256 digest.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MaterialRequest {
    pub request_id: u32,
    pub generation: u64,
    pub source_space: [u8; 32],
    pub lineage: [u8; 32],
    pub hash: [u8; 32],
    pub viewer_proof: Vec<u8>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MaterialResponse {
    pub request_id: u32,
    pub generation: u64,
    /// None is the uniform FOLLOW-7 refusal, distinct from an empty file.
    pub material: Option<Vec<u8>>,
}

fn correlation(id: &[u8], generation: &[u8]) -> Option<(u32, u64)> {
    let id = u32::from_le_bytes(id.try_into().ok()?);
    (id != 0).then_some((id, u64::from_le_bytes(generation.try_into().ok()?)))
}

impl MaterialRequest {
    pub fn encode(&self) -> Option<Vec<u8>> {
        if self.request_id == 0 {
            return None;
        }
        Writer::message(MATERIAL_REQUEST).tagged(&[
            &self.request_id.to_le_bytes(),
            &self.generation.to_le_bytes(),
            &self.source_space,
            &self.lineage,
            &self.hash,
            &self.viewer_proof,
        ])
    }

    pub fn decode(bytes: &[u8]) -> Option<Self> {
        let (MATERIAL_REQUEST, r) = Reader::message(bytes).ok()? else {
            return None;
        };
        let [id, generation, source, lineage, hash, proof] = r.fields().ok()?;
        let (request_id, generation) = correlation(id, generation)?;
        Some(Self {
            request_id,
            generation,
            source_space: source.try_into().ok()?,
            lineage: lineage.try_into().ok()?,
            hash: hash.try_into().ok()?,
            viewer_proof: proof.to_vec(),
        })
    }

    /// Returns a correlated refusal or verified material. Rejects stale replies.
    pub fn decode_response(&self, bytes: &[u8]) -> Option<MaterialResponse> {
        let reply = MaterialResponse::decode(bytes)?;
        (reply.request_id == self.request_id
            && reply.generation == self.generation
            && reply
                .material
                .as_ref()
                .is_none_or(|b| content_hash(b) == self.hash))
        .then_some(reply)
    }
}

impl MaterialResponse {
    pub fn encode(&self) -> Option<Vec<u8>> {
        if self.request_id == 0 {
            return None;
        }
        Writer::message(MATERIAL_RESPONSE).tagged(&[
            &self.request_id.to_le_bytes(),
            &self.generation.to_le_bytes(),
            &[u8::from(self.material.is_some())],
            self.material.as_deref().unwrap_or_default(),
        ])
    }

    /// Reads framing only. Consumers use MaterialRequest::decode_response.
    pub fn decode(bytes: &[u8]) -> Option<Self> {
        let (MATERIAL_RESPONSE, r) = Reader::message(bytes).ok()? else {
            return None;
        };
        let [id, generation, status, payload] = r.fields().ok()?;
        let (request_id, generation) = correlation(id, generation)?;
        let material = match status {
            [0] if payload.is_empty() => None,
            [1] => Some(payload.to_vec()),
            _ => return None,
        };
        Some(Self {
            request_id,
            generation,
            material,
        })
    }
}
