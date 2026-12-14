//! Trusted shell actions. Only the deployment can endorse an exact template
//! and plan. Reviews are session-local and die with the signing connection.

use super::{Peer, create::Live};
use crate::{auth::hex, lifecycle::now, plans::ReviewCrypto, protocol::EventMessage};
use commonfabric_core_abi::space::{Nonce, Review};
use commonfabric_core_exec::{cfc::ReviewTarget, client};
use commonfabric_core_ir::plan::{PlanHash, Scope, VerbId, atom_kind};
use commonfabric_core_kernel::trusted::{
    self, Action, Binding, NonceRecord, Refusal, ReviewState, SignedGesture, Transaction, Values,
};
use serde::Deserialize;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Surface {
    pub plan: String,
    pub verb: u32,
    pub template: String,
    pub action: String,
    pub purpose: String,
    /// Text holes in field order. Each field must match the signed input.
    pub inputs: std::collections::BTreeMap<u32, String>,
}

impl Surface {
    pub fn matches(&self, plan: PlanHash, verb: u32) -> bool {
        self.plan == hex(&plan.0) && self.verb == verb
    }
}

impl Live {
    pub(super) fn review_pattern(
        &self,
        peer: &Peer,
        m: &Review,
        instance: [u8; 32],
        surfaces: &[Surface],
    ) -> Option<Vec<u8>> {
        let installed = self.instance_plan(peer, instance, None)?;
        let surface = surfaces
            .iter()
            .find(|s| s.matches(installed.hash, m.verb_id))?;
        let verb = installed.plan.interface.verbs.get(&VerbId(m.verb_id))?;
        let name = String::from_utf16(&verb.name.current.to_utf16()).ok()?;
        if peer.session.acts_for
            || !peer
                .verified
                .permits(installed.plan.header.lineage.0, &name)
            || peer.access(self)? < crate::describe::verb_role(&installed.plan, verb.handler)
        {
            return None;
        }
        let mut owning_row = instance;
        if installed
            .plan
            .policies
            .values()
            .any(|p| p.condition(atom_kind::UI_ACTION).is_some())
        {
            let mut policy = client::BrowserPolicy {
                instance,
                ..Default::default()
            };
            super::application::bind_inputs(
                &installed.plan,
                installed.lock.as_deref(),
                &mut policy,
                &Default::default(),
                &mut Vec::new(),
                &commonfabric_core_kernel::LabelDictionary::new().public(),
            )?;
            if let Some((relation, contract)) =
                ReviewTarget::resolve(&installed.plan, verb.handler, |input| {
                    policy.inputs.get(&input).cloned()
                })
                .ok()?
            {
                if surface.action != contract.action
                    || surface.template != ReviewTarget::template_hash(verb.handler, &contract)
                {
                    return None;
                }
                let partition = if installed.plan.relations[&relation].scope == Scope::PerSpace {
                    0
                } else {
                    u32::from_le_bytes(peer.session.principal.0[..4].try_into().ok()?).max(1)
                };
                owning_row = *client::session_key(instance, relation, partition)
                    .id
                    .as_bytes();
            }
        }
        let issued_at = now();
        let expires_at = issued_at.checked_add(60_000)?;
        let mut nonce = [0; 32];
        getrandom::fill(&mut nonce).ok()?;
        let instance = hex(&instance);
        let record = NonceRecord {
            session: hex(&peer.id),
            principal_key: peer.session.session_signing_key,
            claim_class: m.verb_id,
            nonce: hex(&nonce),
            issued_at,
            expires_at,
            owning_row: hex(&owning_row),
            instance,
            plan_hash: surface.plan.clone(),
            template_hash: surface.template.clone(),
            action_node: surface.action.clone(),
            positions: [(
                "space".into(),
                self.reader
                    .borrow_mut()
                    .read(|s| Ok(s.image_positions()?.space_position))
                    .ok()?,
            )]
            .into(),
            disclosed_bindings: Values::new(),
        };
        let mut reviews = peer.reviews.lock().ok()?;
        reviews.retain(|_, r| r.expires_at >= issued_at);
        if reviews.len() >= 64 {
            return None;
        }
        reviews.insert(record.nonce.clone(), record);
        Nonce {
            seq: 1,
            request_id: m.request_id,
            nonce,
            expires_at_ms: expires_at,
        }
        .encode()
    }
}

pub(super) fn verify_gesture(
    reader: &mut commonfabric_core_store::binding::Reader,
    peer: &Peer,
    m: &EventMessage,
    surface: Option<&Surface>,
    session: &mut commonfabric_core_exec::cfc::Session,
    target: Option<ReviewTarget>,
) -> Result<Option<[u8; 32]>, Refusal> {
    if m.evidence.is_none() && surface.is_none() && target.is_none() {
        return Ok(None);
    }
    let surface = surface.ok_or(Refusal::Endorsement)?;
    if peer.session.acts_for || m.owning_row.is_some() {
        return Err(Refusal::Session);
    }
    let signed: SignedGesture =
        serde_json::from_slice(m.evidence.as_deref().ok_or(Refusal::Missing)?)
            .map_err(|_| Refusal::Missing)?;
    let evidence: trusted::Evidence =
        serde_json::from_str(&signed.payload).map_err(|_| Refusal::Missing)?;
    let owning_row = peer
        .reviews
        .lock()
        .map_err(|_| Refusal::Commit)?
        .get(&evidence.nonce)
        .ok_or(Refusal::Session)?
        .owning_row
        .clone();
    let reviewer = hex(&peer.id);
    let instance = hex(&m.instance);
    let position = reader
        .read(|s| Ok(s.image_positions()?.space_position))
        .map_err(|_| Refusal::Commit)?;
    let mut tx = Approval {
        peer,
        surface,
        position,
        arguments: &m.arguments,
    };
    let request = trusted::Request {
        session: &reviewer,
        key: &peer.session.session_signing_key,
        instance: &instance,
        owning_row: &owning_row,
        action_node: &surface.action,
        now: now(),
        gesture: Some(&signed),
        presence: None,
    };
    if let Some(target) = target {
        session.verify_review(&ReviewCrypto, &mut tx, request, target)?;
    } else {
        trusted::commit(&ReviewCrypto, &mut tx, request)?;
    }
    Ok(Some(
        crate::auth::decode_hex(&evidence.nonce).ok_or(Refusal::Missing)?,
    ))
}

struct Approval<'a> {
    peer: &'a Peer,
    surface: &'a Surface,
    position: u64,
    arguments: &'a [u8],
}

impl Transaction for Approval<'_> {
    fn review(&self, nonce: &str) -> Option<NonceRecord> {
        self.peer
            .reviews
            .lock()
            .ok()?
            .get(nonce)
            .filter(|r| r.claim_class == self.surface.verb)
            .cloned()
    }
    fn current(&self, _: &NonceRecord) -> Option<ReviewState> {
        let s = self.surface;
        Some(ReviewState {
            plan_hash: s.plan.clone(),
            template_hash: s.template.clone(),
            action_node: s.action.clone(),
            positions: [("space".into(), self.position)].into(),
            disclosed_bindings: Values::new(),
            inputs: s.inputs.values().cloned().collect(),
            arguments: s
                .inputs
                .values()
                .map(|v| (v.clone(), Binding::Input(v.clone())))
                .collect(),
            endorsements: [s.plan.clone()].into(),
            requires_presence: false,
            purpose: s.purpose.clone(),
            write_position: self.position,
        })
    }
    fn authorize(&self, action: &Action<'_>, _: &ReviewState) -> bool {
        use commonfabric_core_store::schema::Value;
        let fields = self
            .surface
            .inputs
            .iter()
            .map(|(&id, key)| (id, Value::text(&action.arguments[key].as_str().into())))
            .collect();
        self.peer.active()
            && commonfabric_core_abi::space::arguments(&fields).as_deref() == Some(self.arguments)
    }
    fn consume_and_apply(&mut self, action: &Action<'_>) -> Result<(), Refusal> {
        // The directory lock reserves the review until the sequencer
        // persists its claim. A refused overlay leaves it unspent.
        if self.review(action.intent_id).is_none() {
            return Err(Refusal::Replay);
        }
        Ok(())
    }
}
