//! Public mirror exchange over the same authenticated transport as direct reads.

use commonfabric_core_kernel::Label;
use commonfabric_row_server::public_mirror::{
    Basis, Claims, Message, Mirror, PublicBinding, Rows, Update,
};
use ed25519_dalek::{SigningKey, VerifyingKey};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    sync::Arc,
    time::{SystemTime, UNIX_EPOCH},
};

use super::{Proof, Response};

pub(super) const SKEW: u64 = 1;
const LIFETIME: u64 = 4;
const META: &str = "metadata";

pub(super) fn now() -> Option<u64> {
    Some(SystemTime::now().duration_since(UNIX_EPOCH).ok()?.as_secs())
}

pub(super) fn binding(proof: &Proof, source_space: &str) -> Option<PublicBinding> {
    let selection = serde_json::to_vec(&proof.select).ok()?;
    let parameters = Sha256::digest(selection).into();
    let mirror = Sha256::digest(serde_json::to_vec(proof).ok()?).into();
    Some(PublicBinding {
        source: proof.source.clone(),
        space: source_space.to_owned(),
        generation: proof.generation,
        resource: proof.export.clone(),
        grantee: proof.consumer.clone(),
        viewer: proof.viewer().to_owned(),
        mirror,
        parameters,
    })
}

pub(super) struct Offered {
    binding: PublicBinding,
    position: u64,
    rows: Rows,
}

pub(super) fn lease(
    proof: &Proof,
    source_space: &str,
    signer: &SigningKey,
    projection: Option<Value>,
    since: Option<u64>,
    cache: &mut Option<Offered>,
) -> Option<Response> {
    let now = now()?;
    let binding = binding(proof, source_space)?;
    let (position, update, status, offered) = if let Some(mut value) = projection {
        let object = value.as_object_mut()?;
        let position = object.get("position")?.as_u64()?;
        let label: Label = serde_json::from_value(object.get("label")?.clone()).ok()?;
        if label != Label::default() || object.get("generation")?.as_u64()? != proof.generation {
            return None;
        }
        let serde_json::Value::Array(ordered) = object.remove("rows")? else {
            return None;
        };
        let mut rows: Rows = ordered
            .into_iter()
            .enumerate()
            .map(|(index, value)| (format!("row-{index:08}"), value))
            .collect();
        rows.insert(META.to_owned(), value);
        let update = if let Some(previous) = cache.as_ref().filter(|prior| {
            prior.binding == binding && Some(prior.position) == since && prior.position <= position
        }) {
            if previous.position == position && previous.rows == rows {
                Update::Heartbeat
            } else if previous.position < position {
                let mut edits = std::collections::BTreeMap::new();
                for (key, value) in &rows {
                    if previous.rows.get(key) != Some(value) {
                        edits.insert(key.clone(), Some(value.clone()));
                    }
                }
                for key in previous.rows.keys().filter(|key| !rows.contains_key(*key)) {
                    edits.insert(key.clone(), None);
                }
                Update::Delta {
                    base: previous.position,
                    edits,
                }
            } else {
                return None;
            }
        } else {
            Update::Snapshot(rows.clone())
        };
        (
            position,
            update,
            200,
            Some(Offered {
                binding: binding.clone(),
                position,
                rows,
            }),
        )
    } else {
        (0, Update::Revoke, 403, None)
    };
    let signed = Claims {
        binding,
        basis: Basis { term: 1, position },
        until: proof.expires().min(now.saturating_add(LIFETIME)),
        update,
    }
    .sign(signer, &Label::default())
    .ok()?;
    *cache = offered;
    Some(Response {
        version: 1,
        status,
        result: json!({"kind":"mirror","lease":signed}),
    })
}

pub(super) fn confirmation(
    proof: &Proof,
    source_space: &str,
    position: u64,
    signer: &SigningKey,
) -> Option<Response> {
    let now = now()?;
    let basis = Basis { term: 1, position };
    let signed = Claims {
        binding: binding(proof, source_space)?,
        basis,
        until: proof.expires().min(now.saturating_add(LIFETIME)),
        update: Update::Confirm { relied_on: basis },
    }
    .sign(signer, &Label::default())
    .ok()?;
    Some(Response {
        version: 1,
        status: 200,
        result: json!({"kind":"confirmation","lease":signed}),
    })
}

/// A source proof already semantically verified by the mirror and ready for
/// the target writer's deadline and persisted generation checks.
pub(crate) struct Confirmed {
    pub(crate) source: String,
    pub(crate) resource: String,
    pub(crate) generation: i64,
    pub(crate) position: u64,
    until: u64,
}

impl Confirmed {
    pub(crate) fn fresh(&self) -> bool {
        now().is_some_and(|now| now.saturating_add(SKEW) < self.until)
    }
}

pub(super) struct Held {
    pub(super) binding: PublicBinding,
    pub(super) watch: Arc<()>,
    pub(super) last_used: tokio::time::Instant,
    pub(super) revoked: bool,
    mirror: Mirror,
}

impl Held {
    pub(super) fn new(binding: PublicBinding, key: VerifyingKey) -> Self {
        Self {
            mirror: Mirror::new(binding.clone(), key, SKEW),
            binding,
            watch: Arc::new(()),
            last_used: tokio::time::Instant::now(),
            revoked: false,
        }
    }

    pub(super) fn receive(&mut self, response: Response) -> Option<()> {
        let message: Message =
            serde_json::from_value(response.result.get("lease")?.clone()).ok()?;
        let revoked = matches!(message.claims.update, Update::Revoke);
        if (revoked && response.status != 403) || (!revoked && response.status != 200) {
            return None;
        }
        self.mirror.receive(message, now()?).ok()?;
        self.revoked |= revoked;
        Some(())
    }

    pub(super) fn expire_rows(&mut self) -> bool {
        now().is_some_and(|now| self.mirror.expire(now))
    }

    pub(super) fn read(&mut self) -> Option<Response> {
        self.last_used = tokio::time::Instant::now();
        if self.revoked {
            return Some(Response {
                version: 1,
                status: 403,
                result: json!({"kind":"refused"}),
            });
        }
        let (_, rows) = self.mirror.read(now()?).ok()?;
        let mut value = rows.get(META)?.clone();
        value["rows"] = json!(
            rows.iter()
                .filter_map(|(key, value)| (key != META).then_some(value))
                .collect::<Vec<_>>()
        );
        Some(Response {
            version: 1,
            status: 200,
            result: value,
        })
    }

    pub(super) fn confirm(&mut self, response: Response, position: u64) -> Option<Confirmed> {
        if self.revoked || response.status != 200 {
            return None;
        }
        let message: Message =
            serde_json::from_value(response.result.get("lease")?.clone()).ok()?;
        let basis = self
            .mirror
            .confirm(&message, Basis { term: 1, position }, now()?)
            .ok()?;
        Some(Confirmed {
            source: self.binding.source.clone(),
            resource: self.binding.resource.clone(),
            generation: self.binding.generation.try_into().ok()?,
            position: basis.position,
            until: message.claims.until,
        })
    }

    pub(super) fn release(&mut self) {
        self.mirror.release();
    }
}
