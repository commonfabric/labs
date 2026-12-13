//! Signed genesis and template-free review on an authenticated CRAB session.
//! The server sequence stays outside the tagged fields on both replies.

use crate::wire::{Reader, Writer};
use commonfabric_core_ir::plan::LineageId;

pub const CREATE: u8 = 26;
pub const CREATED: u8 = 27;
pub const REVIEW: u8 = 28;
pub const NONCE: u8 = 29;

pub use crate::session::PROOF_BYTES;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Genesis {
    pub space_id: [u8; 32],
    pub first_owner: [u8; 32],
    pub root: Option<LineageId>,
    pub created_at_ms: u64,
    pub signature: Vec<u8>,
}

impl Genesis {
    /// Excludes transport correlation and unknown extensions from the signature.
    pub fn signing_bytes(&self) -> Vec<u8> {
        let mut bytes = b"cf-space-genesis/v1\0".to_vec();
        bytes.extend(self.space_id);
        bytes.extend(self.first_owner);
        bytes.push(u8::from(self.root.is_some()));
        if let Some(root) = self.root {
            bytes.extend(root.0);
        }
        bytes.extend(self.created_at_ms.to_le_bytes());
        bytes
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Create {
    pub request_id: u32,
    pub genesis: Genesis,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CreateResult {
    Created {
        space_id: [u8; 32],
        generation: u64,
        space_instance: [u8; 32],
    },
    Refused,
    Busy {
        retry_after_ms: u32,
    },
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Created {
    pub seq: u64,
    pub request_id: u32,
    pub result: CreateResult,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Review {
    pub request_id: u32,
    pub space_id: [u8; 32],
    pub verb_id: u32,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Nonce {
    pub seq: u64,
    pub request_id: u32,
    pub nonce: [u8; 32],
    pub expires_at_ms: u64,
}

fn request(bytes: &[u8]) -> Option<u32> {
    let n = u32::from_le_bytes(bytes.try_into().ok()?);
    (n != 0).then_some(n)
}

fn reply(kind: u8, seq: u64, request_id: u32) -> Option<Writer> {
    if seq == 0 || request_id == 0 {
        return None;
    }
    let mut w = Writer::message(kind);
    w.u64(seq).ok()?;
    Some(w)
}

impl Create {
    pub fn encode(&self) -> Option<Vec<u8>> {
        let g = &self.genesis;
        if self.request_id == 0 || g.signature.len() != PROOF_BYTES {
            return None;
        }
        Writer::message(CREATE).tagged(&[
            &self.request_id.to_le_bytes(),
            &g.space_id,
            &g.first_owner,
            g.root.as_ref().map_or(&[], |r| &r.0),
            &g.created_at_ms.to_le_bytes(),
            &g.signature,
        ])
    }

    pub fn decode(bytes: &[u8]) -> Option<Self> {
        let (CREATE, r) = Reader::message(bytes).ok()? else {
            return None;
        };
        let [id, space, owner, root, time, proof] = r.fields().ok()?;
        if proof.len() != PROOF_BYTES {
            return None;
        }
        Some(Self {
            request_id: request(id)?,
            genesis: Genesis {
                space_id: space.try_into().ok()?,
                first_owner: owner.try_into().ok()?,
                root: if root.is_empty() {
                    None
                } else {
                    Some(LineageId(root.try_into().ok()?))
                },
                created_at_ms: u64::from_le_bytes(time.try_into().ok()?),
                signature: proof.to_vec(),
            },
        })
    }
}

impl Created {
    pub fn encode(&self) -> Option<Vec<u8>> {
        let mut body = Writer::payload();
        match self.result {
            CreateResult::Created {
                space_id,
                generation,
                space_instance,
            } => {
                body.byte(0).ok()?;
                body.bytes(&space_id).ok()?;
                body.u64(generation).ok()?;
                body.bytes(&space_instance).ok()?;
            }
            CreateResult::Refused => body.byte(1).ok()?,
            CreateResult::Busy { retry_after_ms } => {
                body.byte(2).ok()?;
                body.u32(retry_after_ms).ok()?;
            }
        }
        reply(CREATED, self.seq, self.request_id)?
            .tagged(&[&self.request_id.to_le_bytes(), &body.finish()])
    }

    pub fn decode(bytes: &[u8]) -> Option<Self> {
        let (CREATED, mut r) = Reader::message(bytes).ok()? else {
            return None;
        };
        let seq = r.u64().ok()?;
        let [id, result] = r.fields().ok()?;
        let mut body = Reader::payload(result);
        let result = match body.byte().ok()? {
            0 => CreateResult::Created {
                space_id: body.fixed().ok()?,
                generation: body.u64().ok()?,
                space_instance: body.fixed().ok()?,
            },
            1 => CreateResult::Refused,
            2 => CreateResult::Busy {
                retry_after_ms: body.u32().ok()?,
            },
            _ => return None,
        };
        body.finish().ok()?;
        (seq != 0).then_some(Self {
            seq,
            request_id: request(id)?,
            result,
        })
    }
}

impl Review {
    pub fn encode(&self) -> Option<Vec<u8>> {
        if self.request_id == 0 || !matches!(self.verb_id, 1 | 2 | 4..=6) {
            return None;
        }
        Writer::message(REVIEW).tagged(&[
            &self.request_id.to_le_bytes(),
            &self.space_id,
            &self.verb_id.to_le_bytes(),
        ])
    }

    pub fn decode(bytes: &[u8]) -> Option<Self> {
        let (REVIEW, r) = Reader::message(bytes).ok()? else {
            return None;
        };
        let [id, space, verb] = r.fields().ok()?;
        let verb_id = u32::from_le_bytes(verb.try_into().ok()?);
        matches!(verb_id, 1 | 2 | 4..=6).then_some(Self {
            request_id: request(id)?,
            space_id: space.try_into().ok()?,
            verb_id,
        })
    }
}

impl Nonce {
    pub fn encode(&self) -> Option<Vec<u8>> {
        reply(NONCE, self.seq, self.request_id)?.tagged(&[
            &self.request_id.to_le_bytes(),
            &self.nonce,
            &self.expires_at_ms.to_le_bytes(),
        ])
    }

    pub fn decode(bytes: &[u8]) -> Option<Self> {
        let (NONCE, mut r) = Reader::message(bytes).ok()? else {
            return None;
        };
        let seq = r.u64().ok()?;
        let [id, nonce, time] = r.fields().ok()?;
        (seq != 0).then_some(Self {
            seq,
            request_id: request(id)?,
            nonce: nonce.try_into().ok()?,
            expires_at_ms: u64::from_le_bytes(time.try_into().ok()?),
        })
    }
}

#[cfg(not(target_arch = "wasm32"))]
mod event {
    use super::*;
    use commonfabric_core_exec::space_instance::{
        PrincipalId, Review as Gesture, ReviewEvidence, ReviewSurface, Role, SpaceVerb,
        SpaceVerbId, Subject, space_review_signing_bytes,
    };

    pub fn reviewed_verb(id: u32) -> Option<SpaceVerbId> {
        Some(match id {
            1 => SpaceVerbId::Grant,
            2 => SpaceVerbId::Revoke,
            4 => SpaceVerbId::Delete,
            5 => SpaceVerbId::Invite,
            6 => SpaceVerbId::Recover,
            _ => return None,
        })
    }

    /// Evidence carries the exact signed domain and all six fields before the proof.
    pub fn decode_evidence(bytes: &[u8]) -> Option<ReviewEvidence> {
        let (signed, signature) = bytes.split_at_checked(bytes.len().checked_sub(PROOF_BYTES)?)?;
        let mut r = Reader::payload(signed.strip_prefix(b"cf-space-review/v1\0")?);
        let review = Gesture {
            space_id: r.fixed().ok()?,
            verb_id: reviewed_verb(r.u32().ok()?)?,
            args_digest: r.fixed().ok()?,
            nonce: r.fixed().ok()?,
            gesture_time_ms: i64::from_le_bytes(r.fixed().ok()?),
            surface: match r.byte().ok()? {
                1 => ReviewSurface::Shell,
                2 => ReviewSurface::Terminal,
                _ => return None,
            },
        };
        (space_review_signing_bytes(&review) == signed).then(|| ReviewEvidence {
            review,
            signature: signature.to_vec(),
        })
    }

    /// Only canonical ABI arguments may reach a verb that recomputes their digest.
    pub fn space_verb(handler: u32, bytes: &[u8]) -> Option<SpaceVerb<'_>> {
        let mut r = Reader::payload(bytes);
        let count = r.u32().ok()?;
        let verb = if handler == SpaceVerbId::Leave as u32 {
            SpaceVerb::Leave
        } else {
            if count != 1 + u32::from(handler == 1) || r.u32().ok()? != 1 || r.byte().ok()? != 5 {
                return None;
            }
            let len = r.u32().ok()? as usize;
            let key = r.take(len).ok()?;
            let subject = if key.is_empty() {
                Subject::Everyone
            } else {
                Subject::Principal(PrincipalId(key.try_into().ok()?))
            };
            match reviewed_verb(handler)? {
                SpaceVerbId::Grant => {
                    if r.u32().ok()? != 2 || r.byte().ok()? != 7 {
                        return None;
                    }
                    SpaceVerb::Grant(
                        subject,
                        match r.u32().ok()? {
                            0 => Role::Sender,
                            1 => Role::Reader,
                            2 => Role::Writer,
                            3 => Role::Owner,
                            _ => return None,
                        },
                    )
                }
                SpaceVerbId::Revoke => SpaceVerb::Revoke(subject),
                SpaceVerbId::Delete => SpaceVerb::Delete(key.try_into().ok()?),
                _ => return None,
            }
        };
        (verb.arguments() == bytes).then_some(verb)
    }
}

#[cfg(not(target_arch = "wasm32"))]
pub use event::*;

/// Encodes a plan-free projection of the reserved views. The core has already
/// filtered the entire view by role. Each scalar carries the empty label.
pub fn projection(
    view: u32,
    edits: &[commonfabric_core_exec::client::views::Edit],
    delta: bool,
) -> Option<Vec<u8>> {
    use commonfabric_core_exec::client::views::Edit;
    use commonfabric_core_store::schema::Value;
    if edits.len() > 65536 {
        return None;
    }
    let mut w = Writer::payload();
    w.u32(delta.into()).ok()?;
    if delta {
        w.byte(3).ok()?;
    }
    w.u32(1).ok()?;
    w.u32(view).ok()?;
    w.u32(0).ok()?;
    w.len(edits.len()).ok()?;
    let mut first = true;
    let mut label = |w: &mut Writer| -> Option<()> {
        w.u32(0).ok()?;
        if first {
            w.u32(8).ok()?;
            w.u64(0).ok()?;
            first = false;
        }
        Some(())
    };
    for edit in edits {
        match edit {
            Edit::Existence(l) if l == &Default::default() => {
                w.byte(3).ok()?;
                label(&mut w)?;
            }
            Edit::Remove(id) => {
                w.byte(0).ok()?;
                w.bytes(id.as_bytes()).ok()?;
            }
            Edit::Place { id, at } => {
                w.byte(1).ok()?;
                w.bytes(id.as_bytes()).ok()?;
                w.u32(*at).ok()?;
            }
            Edit::Update {
                support: None,
                id,
                label: row,
                fields,
            } => {
                w.byte(2).ok()?;
                w.bytes(id.as_bytes()).ok()?;
                w.byte(row.is_some().into()).ok()?;
                if let Some(l) = row {
                    if l != &Default::default() {
                        return None;
                    }
                    label(&mut w)?;
                }
                w.len(fields.len()).ok()?;
                for (key, column) in fields {
                    w.u32(*key).ok()?;
                    w.byte(column.is_some().into()).ok()?;
                    let Some(column) = column else { continue };
                    if column.wrapped
                        || !column.references.is_empty()
                        || column.labels != [commonfabric_core_kernel::Label::default()]
                    {
                        return None;
                    }
                    w.bytes(&[0, 1]).ok()?;
                    match column.value.as_ref()? {
                        Value::Bool(b) => w.bytes(&[1, (*b).into()]).ok()?,
                        Value::Int(n) => {
                            w.byte(2).ok()?;
                            w.bytes(&n.to_le_bytes()).ok()?;
                        }
                        Value::Bytes(v) => {
                            w.byte(5).ok()?;
                            w.len(v.len()).ok()?;
                            w.bytes(v).ok()?;
                        }
                        Value::Enum(n) => {
                            w.byte(7).ok()?;
                            w.u32(*n).ok()?;
                        }
                        _ => return None,
                    }
                    w.u32(1).ok()?;
                    label(&mut w)?;
                    w.u32(0).ok()?;
                }
            }
            _ => return None,
        }
    }
    Some(w.finish())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(bytes: &[u8]) -> String {
        bytes.iter().map(|b| format!("{b:02x}")).collect()
    }

    #[test]
    fn shared_space_messages() {
        let file: serde_json::Value =
            serde_json::from_str(include_str!("../vectors/messages.json")).unwrap();
        for group in ["accepted", "skipped", "refused"] {
            for v in file["spaces"][group].as_array().unwrap() {
                let s = v["hex"].as_str().unwrap();
                let b = (0..s.len())
                    .step_by(2)
                    .map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap())
                    .collect::<Vec<_>>();
                let canonical = match b[5] {
                    CREATE => Create::decode(&b).and_then(|m| {
                        assert_eq!(hex(&m.genesis.signing_bytes()), v["signing"]);
                        m.encode()
                    }),
                    CREATED => Created::decode(&b).and_then(|m| m.encode()),
                    REVIEW => Review::decode(&b).and_then(|m| m.encode()),
                    NONCE => Nonce::decode(&b).and_then(|m| m.encode()),
                    _ => panic!(),
                };
                if group == "refused" {
                    assert!(canonical.is_none(), "{v}");
                } else {
                    assert_eq!(
                        hex(&canonical.unwrap()),
                        v.get("canonical").unwrap_or(&v["hex"]).as_str().unwrap()
                    );
                }
            }
        }
    }
}
