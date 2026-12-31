//! Signs the projected event with the actor's test session. Named surfaces
//! require an explicit review. A reviewed template signs on activation.

use super::*;
use commonfabric_core_exec::cfc::{ReviewTarget, Session, TemplateTarget, review_hex as hex};
use commonfabric_core_kernel::trusted::{
    Action, Binding, NonceRecord, Refusal, Request, ReviewState, SessionCrypto, SignedGesture,
    Transaction, Values,
};

/// Only the control resolver can supply a rendered template action.
pub(super) enum Surface<'a> {
    Named(&'a UiContract),
    Template {
        hash: [u8; 32],
        node: u32,
        owner: [u8; 32],
        contract: UiContract,
        disclosed: Values,
        acts: Vec<commonfabric_core_kernel::trusted::interaction::Act>,
    },
}

/// The binding committed to by the nonce and signed by the test actor.
pub(super) struct ActionTarget {
    pub plan: PlanHash,
    pub handler: HandlerId,
    pub instance: [u8; 32],
    pub owner: [u8; 32],
    pub template: String,
    pub action: String,
    pub disclosed: Values,
}

impl From<&ReviewTarget> for ActionTarget {
    fn from(target: &ReviewTarget) -> Self {
        Self {
            plan: target.plan,
            handler: target.handler,
            instance: target.instance,
            owner: *target.row.id.as_bytes(),
            template: ReviewTarget::template_hash(target.handler, &target.contract),
            action: target.contract.action.clone(),
            disclosed: Values::new(),
        }
    }
}

pub(super) struct Review {
    record: NonceRecord,
    arguments: String,
    claimed: bool,
}

pub(super) enum Verification {
    Named(ReviewTarget),
    Template(Box<TemplateTarget>, Option<ReviewTarget>),
}

impl From<ReviewTarget> for Verification {
    fn from(target: ReviewTarget) -> Self {
        Self::Named(target)
    }
}

impl Review {
    pub fn issue(
        actor: &setup::Actor,
        session: usize,
        target: ActionTarget,
        nonce: [u8; 32],
        positions: &commonfabric_core_store::image::Positions,
        now: u64,
        payload: &[u8],
    ) -> Self {
        Self {
            record: NonceRecord {
                session: hex(&(session as u64).to_le_bytes()),
                principal_key: actor.session.session_signing_key,
                claim_class: target.handler.0,
                nonce: hex(&nonce),
                issued_at: now,
                expires_at: now + 60_000,
                instance: hex(&target.instance),
                owning_row: hex(&target.owner),
                plan_hash: hex(&target.plan.0),
                template_hash: target.template,
                action_node: target.action,
                positions: [
                    ("space".into(), positions.space_position),
                    ("batch".into(), positions.batch),
                ]
                .into(),
                disclosed_bindings: target.disclosed,
            },
            arguments: hex(payload),
            claimed: false,
        }
    }

    pub fn sign(
        &self,
        actor: &setup::Actor,
        surface: Option<&UiContract>,
    ) -> Result<SignedGesture> {
        let r = &self.record;
        let payload = json!({
            "plan_hash": r.plan_hash,
            "template_hash": surface.map_or_else(|| r.template_hash.clone(), |s| ReviewTarget::template_hash(HandlerId(r.claim_class), s)),
            "action_node": surface.map_or(&r.action_node, |s| &s.action),
            "instance": r.instance,
            "owning_row": r.owning_row,
            "positions": r.positions,
            "disclosed_digest": actor.disclosure_digest(&r.disclosed_bindings),
            "user_inputs": {"event": self.arguments},
            "nonce": r.nonce,
            "gesture_time": r.issued_at,
        })
        .to_string();
        let bytes = SignedGesture::to_be_signed(&payload);
        let signature = actor
            .key
            .try_sign_deterministic(&bytes)
            .map_err(debug)?
            .to_vec();
        Ok(SignedGesture {
            payload,
            key: actor.key.public_key().to_vec(),
            signature,
        })
    }

    pub fn verify(
        &mut self,
        actor: &setup::Actor,
        session: &mut Session,
        target: impl Into<Verification>,
        signed: &SignedGesture,
        now: u64,
    ) -> std::result::Result<(), Refusal> {
        let r = self.record.clone();
        let request = Request {
            session: &r.session,
            key: &actor.session.session_signing_key,
            instance: &r.instance,
            owning_row: &r.owning_row,
            action_node: &r.action_node,
            now,
            gesture: Some(signed),
            presence: None,
        };
        match target.into() {
            Verification::Named(target) => session.verify_review(actor, self, request, target),
            Verification::Template(target, field) => {
                session.verify_template(actor, self, request, *target, field)
            }
        }
    }
}

impl Transaction for Review {
    fn review(&self, nonce: &str) -> Option<NonceRecord> {
        (self.record.nonce == nonce).then(|| self.record.clone())
    }

    fn current(&self, _: &NonceRecord) -> Option<ReviewState> {
        // Issue, sign and submit run in one exclusive runner turn. Neither
        // the clock nor the installed test plan can change between them.
        let r = &self.record;
        Some(ReviewState {
            plan_hash: r.plan_hash.clone(),
            template_hash: r.template_hash.clone(),
            action_node: r.action_node.clone(),
            positions: r.positions.clone(),
            disclosed_bindings: r.disclosed_bindings.clone(),
            inputs: ["event".into()].into(),
            arguments: [("event".into(), Binding::Input("event".into()))].into(),
            endorsements: [r.plan_hash.clone()].into(),
            requires_presence: false,
            purpose: r.action_node.clone(),
            write_position: r.positions["space"],
        })
    }

    fn authorize(&self, action: &Action<'_>, _: &ReviewState) -> bool {
        action.arguments.get("event") == Some(&self.arguments)
    }

    fn consume_and_apply(&mut self, action: &Action<'_>) -> std::result::Result<(), Refusal> {
        // The nonce is also the sequencer retry key. It becomes durable with
        // the invocation, so even a second admission cannot apply the event.
        if self.claimed || action.intent_id != self.record.nonce {
            return Err(Refusal::Replay);
        }
        self.claimed = true;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_template_review_binds_the_disclosed_value_and_rendered_item() {
        let actor = setup::Actor::new(&[19; 32], "reviewer", Role::Owner);
        let (mut session, _) = client::BrowserPolicy::default()
            .session(
                &client::BrowserSession {
                    id: 1u64.to_le_bytes().to_vec(),
                    principal: actor.key.did().to_string(),
                },
                0,
                &LabelDictionary::new(),
            )
            .unwrap();
        let target = || TemplateTarget {
            plan: PlanHash([5; 32]),
            handler: HandlerId(4),
            ingress: 10,
            instance: [1; 32],
            owner: [2; 32],
            template: [3; 32],
            node: 7,
            contract: UiContract {
                action: "Save".into(),
                trusted_pattern: "Draft".into(),
                required_event_integrity: vec!["Draft".into()],
            },
        };
        let t = target();
        let mut review = Review::issue(
            &actor,
            1,
            ActionTarget {
                plan: t.plan,
                handler: t.handler,
                instance: t.instance,
                owner: t.owner,
                template: hex(&t.template),
                action: t.node.to_string(),
                disclosed: [("12".into(), "Garden".into())].into(),
            },
            [4; 32],
            &Default::default(),
            42,
            b"event",
        );
        let signed = review.sign(&actor, None).unwrap();
        let evidence = actor.decode(&signed.payload).unwrap();
        assert_eq!(
            evidence.disclosed_digest,
            actor.disclosure_digest(&[("12".into(), "Garden".into())].into())
        );
        for wrong in [
            TemplateTarget {
                owner: [9; 32],
                ..target()
            },
            TemplateTarget {
                template: [8; 32],
                ..target()
            },
            TemplateTarget {
                node: 8,
                ..target()
            },
        ] {
            assert_eq!(
                review.verify(
                    &actor,
                    &mut session,
                    Verification::Template(Box::new(wrong), None),
                    &signed,
                    42
                ),
                Err(Refusal::Target)
            );
        }
        review
            .record
            .disclosed_bindings
            .insert("12".into(), "Different".into());
        assert_eq!(
            review.verify(
                &actor,
                &mut session,
                Verification::Template(Box::new(target()), None),
                &signed,
                42
            ),
            Err(Refusal::Digest)
        );
        review
            .record
            .disclosed_bindings
            .insert("12".into(), "Garden".into());
        assert_eq!(
            review.verify(
                &actor,
                &mut session,
                Verification::Template(Box::new(t), None),
                &signed,
                42
            ),
            Ok(())
        );
    }

    #[test]
    fn signed_reviews_bind_the_snapshot_and_consume_the_nonce_once() {
        let actor = setup::Actor::new(&[19; 32], "reviewer", Role::Owner);
        let (mut session, _) = client::BrowserPolicy::default()
            .session(
                &client::BrowserSession {
                    id: 1u64.to_le_bytes().to_vec(),
                    principal: actor.key.did().to_string(),
                },
                0,
                &LabelDictionary::new(),
            )
            .unwrap();
        let target = || ReviewTarget {
            plan: PlanHash([5; 32]),
            handler: HandlerId(4),
            instance: [2; 32],
            row: client::session_key([2; 32], RelationId(6), 0),
            contract: UiContract {
                action: "Save".into(),
                trusted_pattern: "Surface".into(),
                required_event_integrity: vec!["Surface".into(), "Rendered".into()],
            },
            ingress: 10,
        };
        let mut review = Review::issue(
            &actor,
            1,
            (&target()).into(),
            [4; 32],
            &Default::default(),
            42,
            b"event",
        );
        let signed = review.sign(&actor, Some(&target().contract)).unwrap();
        let mut signed = SignedGesture::decode_evidence(&signed.encode_evidence()).unwrap();
        signed.signature[0] ^= 1;
        assert_eq!(
            review.verify(&actor, &mut session, target(), &signed, 42),
            Err(Refusal::Signature)
        );
        signed.signature[0] ^= 1;
        let alter = |signed: &SignedGesture, key: &str, value| {
            let mut data: Json = serde_json::from_str(&signed.payload).unwrap();
            data[key] = value;
            let payload = data.to_string();
            let signature = actor
                .key
                .try_sign_deterministic(&SignedGesture::to_be_signed(&payload))
                .unwrap()
                .to_vec();
            SignedGesture {
                payload,
                key: actor.key.public_key().to_vec(),
                signature,
            }
        };
        for (key, value, error) in [
            ("owning_row", json!("other"), Refusal::Target),
            ("instance", json!("other"), Refusal::Target),
            ("plan_hash", json!("other"), Refusal::Target),
            ("positions", json!({"space":12}), Refusal::Position),
            ("disclosed_digest", json!("other"), Refusal::Digest),
            (
                "user_inputs",
                json!({"event":"other"}),
                Refusal::Authorization,
            ),
        ] {
            let altered = alter(&signed, key, value);
            assert_eq!(
                review.verify(&actor, &mut session, target(), &altered, 42),
                Err(error)
            );
        }
        // Neither a slow nor a fast clock on the device changes what the record's
        // own times decide.
        for gesture_time in [0, 42, 400_000] {
            review.claimed = false;
            let signed = alter(&signed, "gesture_time", json!(gesture_time));
            for (now, expected) in [
                (41, Err(Refusal::Time)),
                (60_043, Err(Refusal::Time)),
                (42, Ok(())),
                (42, Err(Refusal::Replay)),
            ] {
                assert_eq!(
                    review.verify(&actor, &mut session, target(), &signed, now),
                    expected,
                    "{gesture_time} at {now}"
                );
            }
        }
    }
}
