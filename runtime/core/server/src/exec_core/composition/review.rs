//! Binds a signed, single-use review to an immutable invocation on a space snapshot.

use super::*;
use crate::plans::ReviewCrypto;
use commonfabric_core_exec::cfc::{ReviewTarget, review_hex as hex};
use commonfabric_core_kernel::trusted::{
    Action, Binding, NonceRecord, Refusal as Rejected, Request, ReviewState, SignedGesture,
    Transaction,
};

/// The trusted writer issues this challenge for a displayed occurrence. It
/// retains the exact configured reference, including the labels on its inputs.
pub struct Confirmation {
    record: NonceRecord,
    event: Datum,
    row: RowKey,
    displayed: LiveRow,
    principal: String,
    claimed: bool,
}

pub struct Challenge {
    pub ingress: u64,
    pub nonce: [u8; 32],
    pub key: [u8; 32],
    pub now: u64,
}

impl Frame {
    pub fn disclose(
        &self,
        d: &Declaration,
        handler: HandlerId,
        event: Datum,
        challenge: Challenge,
    ) -> HostResult<Confirmation> {
        let (relation, contract) = ReviewTarget::resolve(d.plan.executable(), handler, |_| None)
            .map_err(|_| "Invalid review")?
            .ok_or("Review unavailable")?;
        if d.plan.hash() != self.hash || !d.plan.interface.trusted_actions.contains_key(&handler) {
            return Err("Not a trusted action".into());
        }
        let Value::Record(fields) = &*event.value else {
            return Err("Invalid event".into());
        };
        let mut owner = None;
        let mut target = None;
        for value in fields.values() {
            match &*value.value {
                Value::Reference(Reference::Row(row))
                    if row.relation == relation && owner.is_none() =>
                {
                    owner = Some(row)
                }
                Value::Reference(Reference::Handle(id)) if target.is_none() => target = Some(id),
                _ => return Err("Ambiguous gesture".into()),
            }
        }
        let row = owner.ok_or("No owning row")?.clone();
        let displayed = self
            .world
            .rows
            .get(&row)
            .ok_or("Missing occurrence")?
            .clone();
        let record = NonceRecord {
            session: hex(&self.actor.id),
            principal_key: challenge.key,
            claim_class: handler.0,
            nonce: hex(&challenge.nonce),
            issued_at: challenge.now,
            expires_at: challenge.now.checked_add(60_000).ok_or("Expired review")?,
            instance: hex(self.instance.as_bytes()),
            owning_row: hex(row.id.as_bytes()),
            plan_hash: hex(&self.hash.0),
            template_hash: ReviewTarget::template_hash(handler, &contract),
            action_node: contract.action,
            positions: [
                ("revision".into(), self.revision),
                ("ingress".into(), challenge.ingress),
            ]
            .into(),
            disclosed_bindings: [(
                "destination".into(),
                hex(target.ok_or("Missing destination")?.as_bytes()),
            )]
            .into(),
        };
        Ok(Confirmation {
            record,
            event,
            row,
            displayed,
            principal: self.actor.principal.clone(),
            claimed: false,
        })
    }
}

impl Confirmation {
    pub fn record(&self) -> &NonceRecord {
        &self.record
    }

    /// Consumes the challenge in the writer's transaction. This grants no
    /// destination authority and does not change the reference's label.
    pub fn verify(
        &mut self,
        frame: &mut Frame,
        d: &Declaration,
        event: &Datum,
        ingress: u64,
        signed: &SignedGesture,
        now: u64,
    ) -> HostResult<()> {
        let r = self.record.clone();
        let handler = HandlerId(r.claim_class);
        if self.claimed
            || self.principal != frame.actor.principal
            || self.event != *event
            || r.positions["ingress"] != ingress
            || r.positions["revision"] != frame.revision
            || d.plan.hash() != frame.hash
            || frame.world.rows.get(&self.row) != Some(&self.displayed)
        {
            return Err("Stale review".into());
        }
        let (_, contract) = ReviewTarget::resolve(d.plan.executable(), handler, |_| None)
            .map_err(|_| "Invalid review")?
            .ok_or("Review unavailable")?;
        let target = ReviewTarget {
            instance: *frame.instance.as_bytes(),
            plan: frame.hash,
            handler,
            contract,
            row: self.row.clone(),
            ingress,
        };
        let request = Request {
            session: &r.session,
            key: &r.principal_key,
            instance: &r.instance,
            owning_row: &r.owning_row,
            action_node: &r.action_node,
            now,
            gesture: Some(signed),
            presence: None,
        };
        frame
            .session
            .verify_review(&ReviewCrypto, self, request, target)
            .map_err(|_| "Review rejected")?;
        frame.world.reviewed_events.insert(
            (handler, d.plan.interface.trusted_actions[&handler]),
            event.clone(),
        );
        Ok(())
    }
}

impl Transaction for Confirmation {
    fn review(&self, nonce: &str) -> Option<NonceRecord> {
        (nonce == self.record.nonce && !self.claimed).then(|| self.record.clone())
    }
    fn current(&self, r: &NonceRecord) -> Option<ReviewState> {
        Some(ReviewState {
            plan_hash: r.plan_hash.clone(),
            template_hash: r.template_hash.clone(),
            action_node: r.action_node.clone(),
            positions: r.positions.clone(),
            disclosed_bindings: r.disclosed_bindings.clone(),
            inputs: Default::default(),
            arguments: [(
                "destination".into(),
                Binding::Disclosed("destination".into()),
            )]
            .into(),
            endorsements: [r.plan_hash.clone()].into(),
            requires_presence: false,
            purpose: r.action_node.clone(),
            write_position: r.positions["revision"],
        })
    }
    fn authorize(&self, action: &Action<'_>, _: &ReviewState) -> bool {
        action.arguments == self.record.disclosed_bindings
    }
    fn consume_and_apply(&mut self, action: &Action<'_>) -> Result<(), Rejected> {
        if self.claimed || action.intent_id != self.record.nonce {
            return Err(Rejected::Replay);
        }
        self.claimed = true;
        Ok(())
    }
}
