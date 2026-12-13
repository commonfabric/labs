//! The space journal owns retry decisions. A write-ahead cursor lets the
//! read-only CALL-18 index catch up if the writer stops after settlement.

use super::create::{Live, replace};
use crate::{
    HostResult,
    auth::hex,
    exec_core::Retry,
    lifecycle::now,
    plans::ReviewCrypto,
    protocol::{Disposition, EventMessage, Outcome, ReasonClass, SettledState, call},
    queue::rejected,
};
use commonfabric_core_abi::space::{decode_evidence, space_verb};
use commonfabric_core_exec::space_instance::{AdminError, PrincipalId, Session, SpaceVerbId};
use commonfabric_core_ir::bundle::content_hash;
use serde::{Deserialize, Serialize};
use std::{fs, path::Path};

#[derive(Serialize, Deserialize)]
struct Pending {
    journal_len: u64,
    principal: [u8; 32],
    event: Vec<u8>,
    handler: u32,
    arguments: Vec<u8>,
    target: [u8; 32],
    #[serde(default, skip_serializing_if = "Option::is_none")]
    provenance: Option<serde_json::Value>,
}

#[derive(Serialize, Deserialize)]
struct Cursor {
    position: u64,
    pending: Option<Pending>,
}

pub(super) fn scoped(target: [u8; 32], branch: Option<u64>) -> [u8; 32] {
    branch.map_or(target, |id| {
        content_hash(&[target.as_slice(), &id.to_le_bytes()].concat())
    })
}

pub(super) fn name(key: Retry) -> String {
    format!(
        "receipt-{}",
        hex(&content_hash(
            &[key.principal, key.target, key.event].concat()
        ))
    )
}

fn keyed_admin(handler: u32) -> bool {
    handler == SpaceVerbId::Instantiate as u32 || handler == SpaceVerbId::Merge as u32
}

fn save(path: &Path, position: u64, pending: Option<Pending>) -> HostResult<()> {
    replace(
        &path.join("cursor"),
        &serde_json::to_vec(&Cursor { position, pending })?,
    )
}

fn index(path: &Path, key: Retry, receipt: &call::Outcome) -> HostResult<()> {
    let bytes = call::Response::Settled(receipt.clone())
        .encode()
        .ok_or("Invalid space receipt")?;
    replace(&path.join(name(key)), &bytes)
}

/// Keep only the public write provenance next to a settled event. Never
/// persist signed links, invitation arguments or the session token.
fn proof(peer: &super::Peer, position: u64) -> Option<serde_json::Value> {
    peer.verified.provenance().map(|proof| {
        serde_json::json!({
            "position": position,
            "issuer":proof.issuer.0,
            "principal":peer.verified.principal().digest(),
            "delegations":proof.delegations
        })
    })
}

pub(super) fn provenance(peer: &super::Peer, file: &Path, position: u64) -> HostResult<()> {
    if let Some(record) = proof(peer, position) {
        replace(
            &file.with_extension("provenance"),
            &serde_json::to_vec(&record)?,
        )?;
    }
    Ok(())
}

pub(super) fn checkpoint(path: &Path, position: u64) -> HostResult<()> {
    save(path, position, None)
}

impl Live {
    pub(super) fn recover(&mut self, path: &Path) -> HostResult<()> {
        let cursor: Cursor = match fs::read(path.join("cursor")) {
            Ok(bytes) => serde_json::from_slice(&bytes)?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(e) => return Err(e.into()),
        };
        self.position = cursor.position;
        let Some(p) = cursor.pending else {
            return Ok(());
        };
        if keyed_admin(p.handler) {
            // Reservations and partial replay can grow the journal too.
            // Only a resolved creation or a completed merge settles the call.
            if let Some(receipt) = self.admin_receipt(p.handler, PrincipalId(p.principal), &p.event)
            {
                self.advance(&receipt);
                let key = Retry::new(p.principal, p.target, &p.event);
                if let Some(record) = p.provenance {
                    replace(
                        &path.join(name(key)).with_extension("provenance"),
                        &serde_json::to_vec(&record)?,
                    )?;
                }
                index(path, key, &receipt)?;
            }
            return save(path, self.position, None);
        }
        // SpaceInstance::open truncates torn appends. The single writer
        // cannot have appended anything else after this cursor.
        let length = fs::metadata(&self.journal)?.len();
        if length < p.journal_len {
            return Err("Space journal regressed".into());
        }
        if length > p.journal_len {
            let key = Retry::new(p.principal, p.target, &p.event);
            if self.core.role(PrincipalId(p.principal)).is_none() {
                // A successful leave or self-revocation removed the actor.
                // Only the actor can read the receipt after a later grant.
                self.position += 1;
                replace(
                    &path.join(format!("deferred-{}", name(key))),
                    &serde_json::to_vec(&p)?,
                )?;
            } else {
                let receipt = self.replay(&p)?;
                self.advance(&receipt);
                index(path, key, &receipt)?;
            }
        }
        save(path, self.position, None)
    }

    /// A completed append guarantees an existing core receipt. Redelivery
    /// checks the live role and returns that receipt before checking evidence.
    fn replay(&mut self, p: &Pending) -> HostResult<call::Outcome> {
        let verb = space_verb(p.handler, &p.arguments).ok_or("Invalid pending verb")?;
        let session = Session {
            principal: PrincipalId(p.principal),
            session_signing_key: [0; 32],
            acts_for: true,
        };
        Ok(self
            .core
            .invoke(&ReviewCrypto, session, &p.event, verb, None, 0)?)
    }

    fn admin_receipt(
        &self,
        handler: u32,
        actor: PrincipalId,
        event: &[u8],
    ) -> Option<call::Outcome> {
        let (space, result) = if handler == SpaceVerbId::Merge as u32 {
            let (space, outcomes) = self.core.merge_receipt(actor, event)?;
            (space, super::admin::merge_value(outcomes))
        } else {
            let (created, space) = self.core.creation_receipt(actor, event)?;
            (
                space,
                call::Value::Bytes(created.instance_id.as_bytes().to_vec()),
            )
        };
        Some(call::Outcome {
            event: Some(event.to_vec()),
            request: None,
            generation: self.generation,
            disposition: Disposition::Committed {
                positions: call::Positions { space, user: None },
                result: call::Shown::Value(result),
                minted: vec![],
            },
        })
    }

    fn advance(&mut self, receipt: &call::Outcome) {
        if let Disposition::Committed { positions, .. } = receipt.disposition {
            self.position = self.position.max(positions.space);
        }
    }

    pub(super) fn settle(
        &mut self,
        path: &Path,
        peer: &super::Peer,
        m: &EventMessage,
        branch: Option<u64>,
        pool: &crate::compile::CompilePool,
    ) -> HostResult<Outcome> {
        if m.plan.is_some_and(|hash| hash != super::views::plan().0)
            || m.owning_row.is_some()
            || !m.dependencies.is_empty()
            || m.client_event_id.len() < 16
            || !matches!(m.session_values.as_slice(), [] | [0, 0, 0, 0])
        {
            return Ok(rejected(ReasonClass::Invalid));
        }
        let Some(target) = m.outcome_target() else {
            return Ok(rejected(ReasonClass::Invalid));
        };
        let session = peer.session;
        let key = Retry::new(session.principal.0, target, &m.client_event_id);
        if m.handler == 6 || m.handler >= 9 {
            let target = scoped(target, branch);
            let key = Retry::new(session.principal.0, target, &m.client_event_id);
            if let SettledState::Found(mut receipt) = self.lookup(path, key)? {
                receipt.event = Some(m.client_event_id.clone());
                return Ok(Outcome::Receipt(Box::new(receipt)));
            }
            if branch.is_none() && keyed_admin(m.handler) {
                if let Some(receipt) =
                    self.admin_receipt(m.handler, session.principal, &m.client_event_id)
                {
                    index(path, key, &receipt)?;
                    return Ok(Outcome::Receipt(Box::new(receipt)));
                }
                // Retain only the lookup key and public provenance.
                save(
                    path,
                    self.position,
                    Some(Pending {
                        journal_len: fs::metadata(&self.journal)?.len(),
                        principal: session.principal.0,
                        event: m.client_event_id.clone(),
                        handler: m.handler,
                        arguments: vec![],
                        provenance: proof(peer, self.position + 1),
                        target,
                    }),
                )?;
            }
            let disposition = match self.admin(peer, m, branch, pool) {
                Ok(value) => {
                    let position = if let Some(id) = branch {
                        self.branch(peer, id).ok_or("Missing branch")?.event_count as u64
                    } else {
                        self.position += 1;
                        self.position
                    };
                    Disposition::Committed {
                        positions: call::Positions {
                            space: position,
                            user: None,
                        },
                        result: call::Shown::Value(value),
                        minted: vec![],
                    }
                }
                Err(AdminError::Store(e)) => return Err(e.into()),
                Err(AdminError::History(commonfabric_core_store::history::Error::Store(e))) => {
                    return Err(e.into());
                }
                Err(err) => {
                    let class = match err {
                        AdminError::Refused(c) => c,
                        AdminError::Save(r) => r.class(),
                        _ => ReasonClass::Guard,
                    };
                    Disposition::Refused {
                        reason: call::Reason::new(class),
                    }
                }
            };
            let receipt = call::Outcome {
                event: Some(m.client_event_id.clone()),
                request: None,
                generation: self.generation,
                disposition,
            };
            if let Disposition::Committed { positions, .. } = &receipt.disposition {
                provenance(peer, &path.join(name(key)), positions.space)?;
            }
            index(path, key, &receipt)?;
            if branch.is_none() {
                save(path, self.position, None)?;
            }
            return Ok(Outcome::Receipt(Box::new(receipt)));
        }
        if branch.is_some() {
            return Ok(rejected(ReasonClass::Policy));
        }
        let evidence = m.evidence.as_deref().and_then(decode_evidence);
        let Some(verb) = space_verb(m.handler, &m.arguments) else {
            return Ok(rejected(ReasonClass::Invalid));
        };
        // The invitation journal stores its own durable retry decisions.
        // A write-ahead copy of the wire arguments would retain raw secrets.
        if matches!(m.handler, 5 | 7 | 8) {
            let receipt = self.core.invoke(
                &ReviewCrypto,
                session,
                &m.client_event_id,
                verb,
                evidence.as_ref(),
                now() as i64,
            )?;
            if receipt.generation != 0
                || matches!(receipt.disposition, Disposition::Committed { .. })
            {
                self.advance(&receipt);
                index(path, key, &receipt)?;
                save(path, self.position, None)?;
            }
            return Ok(Outcome::Receipt(Box::new(receipt)));
        }
        let pending = Pending {
            journal_len: fs::metadata(&self.journal)?.len(),
            principal: session.principal.0,
            event: m.client_event_id.clone(),
            handler: m.handler,
            arguments: m.arguments.clone(),
            provenance: None,
            target,
        };
        save(path, self.position, Some(pending))?;
        let receipt = self.core.invoke(
            &ReviewCrypto,
            session,
            &m.client_event_id,
            verb,
            evidence.as_ref(),
            now() as i64,
        )?;
        self.advance(&receipt);
        if !self.core.deleted() {
            let key = Retry::new(session.principal.0, target, &m.client_event_id);
            index(path, key, &receipt)?;
        }
        save(path, self.position, None)?;
        Ok(Outcome::Receipt(Box::new(receipt)))
    }

    pub(super) fn lookup(&mut self, path: &Path, key: Retry) -> HostResult<SettledState> {
        let receipt = match fs::read(path.join(name(key))) {
            Ok(bytes) => {
                let Some(call::Response::Settled(receipt)) =
                    call::Response::decode(Some(key.event.to_vec()), &bytes)
                else {
                    return Err("Invalid saved receipt".into());
                };
                receipt
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                let file = path.join(format!("deferred-{}", name(key)));
                if !file.try_exists()? {
                    return Ok(SettledState::NotRecorded {
                        trimmed_before_ms: 0,
                    });
                }
                let p: Pending = serde_json::from_slice(&fs::read(&file)?)?;
                let receipt = self.replay(&p)?;
                index(path, key, &receipt)?;
                fs::remove_file(file)?;
                receipt
            }
            Err(e) => return Err(e.into()),
        };
        Ok(SettledState::Found(receipt))
    }
}
