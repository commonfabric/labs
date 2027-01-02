//! Signed genesis and review on an authenticated CRAB session.
//! The server sequence stays outside the tagged fields on both replies.

use crate::wire::{Reader, Writer};

/// Durable positions for a space and the viewer's optional user partition.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Positions {
    pub space: u64,
    pub user: Option<u64>,
}
use commonfabric_core_ir::plan::LineageId;

pub const CREATE: u8 = 26;
pub const CREATED: u8 = 27;
pub const REVIEW: u8 = 28;
pub const NONCE: u8 = 29;

pub use crate::session::{PUBLIC_KEY_BYTES, SIGNATURE_BYTES};

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Genesis {
    pub space_id: [u8; 32],
    pub first_owner: [u8; 32],
    pub root: Option<LineageId>,
    pub created_at_ms: u64,
    /// The space's public key, which `space_id` is the digest of. The
    /// signature does not cover it.
    pub space_key: Vec<u8>,
    /// A `COSE_Sign1` that [`crate::cose::sign1`] wrote, whose signature
    /// that key made. Its payload is detached: it is
    /// [`Genesis::signing_bytes`].
    pub signature: Vec<u8>,
}

impl Genesis {
    /// Excludes transport correlation and unknown extensions from the signature.
    pub fn signing_bytes(&self) -> Vec<u8> {
        self.terms(b"cf-space-genesis/v2\0")
    }

    /// Returns the same terms under the purpose of the earlier version. A
    /// server that registered a space under that version knows the space by
    /// the digest of these bytes. No signature over them is accepted.
    pub fn earlier_signing_bytes(&self) -> Vec<u8> {
        self.terms(b"cf-space-genesis/v1\0")
    }

    fn terms(&self, purpose: &[u8]) -> Vec<u8> {
        let mut bytes = purpose.to_vec();
        bytes.extend(self.space_id);
        bytes.extend(self.first_owner);
        bytes.push(u8::from(self.root.is_some()));
        if let Some(root) = self.root {
            bytes.extend(root.0);
        }
        bytes.extend(self.created_at_ms.to_le_bytes());
        bytes
    }

    /// Signs these terms with the space's key, and records the key and the
    /// signature.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn sign(
        &mut self,
        key: &commonfabric_core_identity::SigningKey,
    ) -> Result<(), commonfabric_core_identity::IdentityError> {
        self.signature = key.try_sign1(&self.signing_bytes())?;
        self.space_key = key.public_key().to_vec();
        Ok(())
    }

    /// Verifies the signature with the space's key, which has to be the key
    /// `space_id` is the digest of, and returns that key.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn verify(
        &self,
    ) -> Result<commonfabric_core_identity::PublicKey, commonfabric_core_identity::IdentityError>
    {
        use commonfabric_core_identity::IdentityError;
        let key = self
            .space_key
            .as_slice()
            .try_into()
            .map_err(|_| IdentityError::InvalidLength)?;
        let signer =
            commonfabric_core_identity::verify_sign1(&key, &self.signing_bytes(), &self.signature)?;
        if signer.digest() != self.space_id {
            return Err(IdentityError::KeyMismatch);
        }
        Ok(key)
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
    /// The number of an answer that this build does not know. The space may exist.
    Unknown(u8),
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
        if self.request_id == 0
            || crate::cose::read_sign1(&g.signature).is_none()
            || g.space_key.len() != PUBLIC_KEY_BYTES
        {
            return None;
        }
        Writer::message(CREATE).tagged(&[
            &self.request_id.to_le_bytes(),
            &g.space_id,
            &g.first_owner,
            g.root.as_ref().map_or(&[], |r| &r.0),
            &g.created_at_ms.to_le_bytes(),
            &g.signature,
            &g.space_key,
        ])
    }

    pub fn decode(bytes: &[u8]) -> Option<Self> {
        let (CREATE, r) = Reader::message(bytes).ok()? else {
            return None;
        };
        let [id, space, owner, root, time, signature, key] = r.fields().ok()?;
        if crate::cose::read_sign1(signature).is_none() || key.len() != PUBLIC_KEY_BYTES {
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
                space_key: key.to_vec(),
                signature: signature.to_vec(),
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
            CreateResult::Unknown(_) => return None,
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
            number => {
                body = Reader::payload(&[]);
                CreateResult::Unknown(number)
            }
        };
        body.finish().ok()?;
        (seq != 0).then_some(Self {
            seq,
            request_id: request(id)?,
            result,
        })
    }
}

/// CLIENT-90 identifies one rendered event in a template's traversal order.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct TemplateReview {
    pub owning_row: [u8; 32],
    pub template_hash: [u8; 32],
    pub action_node: u32,
    pub positions: Positions,
}

impl Review {
    /// A grant proposed before creation carries the signed genesis as its target.
    pub fn decode_creation(bytes: &[u8]) -> Option<Create> {
        let (REVIEW, r) = Reader::message(bytes).ok()? else {
            return None;
        };
        let [id, space, verb, target] = r.fields().ok()?;
        let create = Create::decode(target)?;
        (request(id)? == create.request_id
            && space == create.genesis.space_id
            && verb == 1u32.to_le_bytes())
        .then_some(create)
    }

    pub fn encode_template(&self, instance: [u8; 32], action: TemplateReview) -> Option<Vec<u8>> {
        if self.request_id == 0 {
            return None;
        }
        let mut target = instance.to_vec();
        target.extend(action.owning_row);
        target.extend(action.template_hash);
        target.extend(action.action_node.to_le_bytes());
        target.extend(action.positions.space.to_le_bytes());
        if let Some(user) = action.positions.user {
            target.extend(user.to_le_bytes());
        }
        Writer::message(REVIEW).tagged(&[
            &self.request_id.to_le_bytes(),
            &self.space_id,
            &self.verb_id.to_le_bytes(),
            &target,
        ])
    }

    pub fn decode_pattern(bytes: &[u8]) -> Option<(Self, [u8; 32], Option<TemplateReview>)> {
        let (REVIEW, r) = Reader::message(bytes).ok()? else {
            return None;
        };
        let [id, space, verb, target] = r.fields().ok()?;
        let mut r = Reader::payload(target);
        let instance = r.take(32).ok()?.try_into().ok()?;
        let action = if r.remaining().is_empty() {
            None
        } else {
            let owning_row = r.take(32).ok()?.try_into().ok()?;
            let template_hash = r.take(32).ok()?.try_into().ok()?;
            let action_node = r.u32().ok()?;
            let space = r.u64().ok()?;
            let user = if r.remaining().is_empty() {
                None
            } else {
                Some(r.u64().ok()?)
            };
            r.finish().ok()?;
            Some(TemplateReview {
                owning_row,
                template_hash,
                action_node,
                positions: Positions { space, user },
            })
        };
        Some((
            Self {
                request_id: request(id)?,
                space_id: space.try_into().ok()?,
                verb_id: u32::from_le_bytes(verb.try_into().ok()?),
            },
            instance,
            action,
        ))
    }

    /// A pattern review includes its instance so its verb ID cannot be
    /// mistaken for a reserved space verb.
    pub fn encode_pattern(&self, instance: [u8; 32]) -> Option<Vec<u8>> {
        if self.request_id == 0 {
            return None;
        }
        Writer::message(REVIEW).tagged(&[
            &self.request_id.to_le_bytes(),
            &self.space_id,
            &self.verb_id.to_le_bytes(),
            &instance,
        ])
    }

    pub fn encode(&self) -> Option<Vec<u8>> {
        if self.request_id == 0 || !matches!(self.verb_id, 1 | 2 | 4 | 5) {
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
        let [Some(id), Some(space), Some(verb), None] = r.optional_fields().ok()? else {
            return None;
        };
        let verb_id = u32::from_le_bytes(verb.try_into().ok()?);
        matches!(verb_id, 1 | 2 | 4 | 5).then_some(Self {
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
    use commonfabric_core_store::schema::admin::{
        PrincipalId, Review as Gesture, ReviewSurface, Role, SignedReview, SpaceVerb, SpaceVerbId,
        Subject, space_review_signing_bytes,
    };

    pub fn reviewed_verb(id: u32) -> Option<SpaceVerbId> {
        Some(match id {
            1 => SpaceVerbId::Grant,
            2 => SpaceVerbId::Revoke,
            4 => SpaceVerbId::Delete,
            5 => SpaceVerbId::Invite,
            _ => return None,
        })
    }

    /// Evidence is a `COSE_Sign1` that carries the exact signed domain and
    /// all six fields, and then the signer's key.
    pub fn decode_evidence(bytes: &[u8]) -> Option<SignedReview> {
        let crate::cose::SignedRecord {
            statement: signed,
            signature,
            key,
        } = crate::cose::SignedRecord::read(bytes)?;
        let mut r = Reader::payload(signed.strip_prefix(b"cf-space-review/v2\0")?);
        let review = Gesture {
            space_id: r.fixed().ok()?,
            verb_id: reviewed_verb(r.u32().ok()?)?,
            args_digest: r.fixed().ok()?,
            nonce: r.fixed().ok()?,
            gesture_time_ms: i64::from_le_bytes(r.fixed().ok()?),
            surface: match r.byte().ok()? {
                1 => ReviewSurface::Shell,
                2 => ReviewSurface::Terminal,
                // RULING-PENDING(SPACE-25) Q22 covers native space verbs only.
                3 => ReviewSurface::Native,
                _ => return None,
            },
        };
        (space_review_signing_bytes(&review) == signed).then(|| SignedReview {
            review,
            key: key.to_vec(),
            signature: signature.to_vec(),
        })
    }

    use commonfabric_core_store::schema::Value;
    use commonfabric_core_store::schema::admin::Invite;
    use std::collections::BTreeMap;

    /// Reserved events carry a sorted record of permanent field IDs.
    pub fn arguments(fields: &BTreeMap<u32, Value>) -> Option<Vec<u8>> {
        let mut w = Writer::payload();
        w.len(fields.len()).ok()?;
        for (id, value) in fields {
            w.u32(*id).ok()?;
            crate::payload::server::values(&mut w, value, 0).ok()?;
        }
        Some(w.finish())
    }

    pub fn read_arguments(bytes: &[u8]) -> Option<BTreeMap<u32, Value>> {
        let mut r = Reader::payload(bytes);
        let mut fields = BTreeMap::new();
        for _ in 0..r.count(65536, 5).ok()? {
            let id = r.u32().ok()?;
            if fields.last_key_value().is_some_and(|(n, _)| *n >= id) {
                return None;
            }
            fields.insert(id, crate::payload::stored(&mut r, 0).ok()?);
        }
        r.finish().ok()?;
        Some(fields)
    }

    /// The secret travels only in the request. The core hashes it when
    /// reconstructing the reviewed terms.
    pub fn invitation_arguments(verb: SpaceVerb<'_>) -> Option<Vec<u8>> {
        let (id, secret) = match verb {
            SpaceVerb::Invite(m) => {
                let mut fields = BTreeMap::from([
                    (1, Value::Bytes(m.id.to_vec())),
                    (2, Value::Enum(m.role as u32)),
                    (4, Value::Int(m.max_uses.into())),
                    (5, Value::Int(m.expires_at_ms)),
                    (6, Value::Bytes(m.note.as_bytes().to_vec())),
                ]);
                if let Some(p) = m.addressee {
                    fields.insert(3, Value::Bytes(p.0.to_vec()));
                }
                if let Some(secret) = m.secret {
                    fields.insert(7, Value::Bytes(secret.to_vec()));
                }
                if let Some(name) = m.space_name {
                    fields.insert(8, Value::Bytes(name.as_bytes().to_vec()));
                }
                if let Some(name) = m.inviter_name {
                    fields.insert(9, Value::Bytes(name.as_bytes().to_vec()));
                }
                return arguments(&fields);
            }
            SpaceVerb::Redeem(id, secret) => (id, secret),
            SpaceVerb::Withdraw(id) => (id, None),
            _ => return None,
        };
        let mut fields = BTreeMap::from([(1, Value::Bytes(id.to_vec()))]);
        if let Some(secret) = secret {
            fields.insert(2, Value::Bytes(secret.to_vec()));
        }
        arguments(&fields)
    }

    fn octets<'a>(r: &mut Reader<'a>) -> Option<&'a [u8]> {
        if r.byte().ok()? != 5 {
            return None;
        }
        let len = r.u32().ok()? as usize;
        r.take(len).ok()
    }

    pub fn preview(bytes: &[u8]) -> Option<([u8; 16], Option<&[u8]>)> {
        let mut r = Reader::payload(bytes);
        let n = r.u32().ok()?;
        let id = octets(&mut r)?.try_into().ok()?;
        let secret = match n {
            1 => None,
            2 => Some(octets(&mut r)?),
            _ => return None,
        };
        r.finish().ok()?;
        Some((id, secret))
    }

    fn invitation(handler: u32, bytes: &[u8]) -> Option<SpaceVerb<'_>> {
        let mut r = Reader::payload(bytes);
        let count = r.u32().ok()?;
        if r.u32().ok()? != 1 {
            return None;
        }
        let id = octets(&mut r)?.try_into().ok()?;
        let verb = match handler {
            5 => {
                if r.u32().ok()? != 2 || r.byte().ok()? != 7 {
                    return None;
                }
                let role = match r.u32().ok()? {
                    1 => Role::Reader,
                    2 => Role::Writer,
                    3 => Role::Owner,
                    _ => return None,
                };
                let mut next = r.u32().ok()?;
                let addressee = if next == 3 {
                    let p = PrincipalId(octets(&mut r)?.try_into().ok()?);
                    next = r.u32().ok()?;
                    Some(p)
                } else {
                    None
                };
                if next != 4 || r.byte().ok()? != 2 {
                    return None;
                }
                let max_uses = r.u64().ok()?.try_into().ok()?;
                if r.u32().ok()? != 5 || r.byte().ok()? != 2 {
                    return None;
                }
                let expires_at_ms = i64::from_le_bytes(r.fixed().ok()?);
                if r.u32().ok()? != 6 {
                    return None;
                }
                let note = std::str::from_utf8(octets(&mut r)?).ok()?;
                let (mut secret, mut space_name, mut inviter_name) = (None, None, None);
                while !r.remaining().is_empty() {
                    match r.u32().ok()? {
                        7 if secret.is_none() => secret = Some(octets(&mut r)?),
                        8 if space_name.is_none() => {
                            space_name = Some(std::str::from_utf8(octets(&mut r)?).ok()?)
                        }
                        9 if inviter_name.is_none() => {
                            inviter_name = Some(std::str::from_utf8(octets(&mut r)?).ok()?)
                        }
                        _ => return None,
                    }
                }
                SpaceVerb::Invite(Invite {
                    id,
                    role,
                    addressee,
                    max_uses,
                    expires_at_ms,
                    note,
                    space_name,
                    inviter_name,
                    secret,
                })
            }
            7 => SpaceVerb::Withdraw(id),
            8 => SpaceVerb::Redeem(
                id,
                if count == 2 && r.u32().ok()? == 2 {
                    Some(octets(&mut r)?)
                } else {
                    None
                },
            ),
            _ => return None,
        };
        (invitation_arguments(verb)? == bytes).then_some(verb)
    }

    /// Only canonical ABI arguments may reach a verb that recomputes their digest.
    pub fn space_verb(handler: u32, bytes: &[u8]) -> Option<SpaceVerb<'_>> {
        if matches!(handler, 5 | 7 | 8) {
            return invitation(handler, bytes);
        }
        let mut r = Reader::payload(bytes);
        let count = r.u32().ok()?;
        let verb = if handler == SpaceVerbId::Leave as u32 {
            SpaceVerb::Leave
        } else {
            let conditional = handler == SpaceVerbId::Delete as u32 && count == 2;
            if count != 1 + u32::from(handler == 1 || conditional)
                || r.u32().ok()? != 1
                || r.byte().ok()? != 5
            {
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
                SpaceVerbId::Delete if conditional => {
                    if r.u32().ok()? != 2 || r.byte().ok()? != 1 {
                        return None;
                    }
                    SpaceVerb::DeleteWithGuard {
                        space: key.try_into().ok()?,
                        only_if_unshared: crate::payload::boolean(&mut r).ok()?,
                    }
                }
                SpaceVerbId::Delete => SpaceVerb::Delete(key.try_into().ok()?),
                _ => return None,
            }
        };
        (verb.arguments() == bytes).then_some(verb)
    }
}

#[cfg(not(target_arch = "wasm32"))]
pub use event::*;

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(bytes: &[u8]) -> String {
        bytes.iter().map(|b| format!("{b:02x}")).collect()
    }

    #[test]
    fn shared_space_messages() {
        let file: serde_json::Value =
            serde_json::from_str(include_str!("../../abi/vectors/messages.json")).unwrap();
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
