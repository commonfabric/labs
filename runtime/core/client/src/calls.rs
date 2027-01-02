//! Signed genesis and verb submission, including template-free space review.

use commonfabric_core_identity::{MlDsa65Did, SigningKey};
use commonfabric_core_ir::{bundle::content_hash, plan::LineageId};
use commonfabric_core_kernel::Clause;
use commonfabric_core_protocol::admin::{self as space_instance, SpaceVerb, SpaceVerbId};
use commonfabric_core_protocol::protocol::{ClientMessage, EventMessage};
use commonfabric_core_protocol::space::{
    Create, CreateResult, Created, Genesis, invitation_arguments, reviewed_verb, space_verb,
};

use crate::{
    Address, Client, Entity, Failure, Id, Json, LabeledOutcome, Result, Surface, at, json, now,
    read::Target,
    retry::{BusyKind, Outage},
    space, usage, values,
};

/// Called with the exact terms the person is asked to authorize.
pub type Confirmation<'a> = &'a mut dyn FnMut(&Json) -> Result<bool>;

impl Client {
    /// A fresh space uses an independent genesis signer. A home space uses the
    /// principal's own signing key.
    pub async fn create(&mut self, home: bool, root: Option<Id>, id: Id) -> Result<Json> {
        let fresh;
        let signer = if home {
            if self.credentials.signer.did() != &self.principal {
                return Err(usage("Home creation requires the principal key").into());
            }
            &self.credentials.signer
        } else {
            fresh = SigningKey::generate()?;
            &fresh
        };
        let address = Address::new(
            self.authority.clone(),
            Some(signer.did().to_string()),
            None,
            vec![],
        )?;
        let mut genesis = Genesis {
            space_id: signer.did().digest(),
            first_owner: self.principal.digest(),
            root: root.map(LineageId),
            created_at_ms: now(),
            space_key: vec![],
            signature: vec![],
        };
        genesis.sign(signer)?;
        self.remember_space_key(signer.public_key())?;
        let request = Create {
            request_id: self.request_id()?,
            genesis,
        }
        .encode()
        .ok_or("Invalid genesis")?;
        self.submit_labeled(
            id,
            &address,
            "create",
            (json!({"home":home,"root":root.map(hex::encode)}), vec![]),
            request,
            false,
        )
        .await
        .map(|reply| reply.json)
    }

    pub(crate) fn created(&mut self, bytes: &[u8], address: &Address) -> Result<Json> {
        let Some(Created {
            seq: _,
            request_id: _,
            result,
        }) = Created::decode(bytes)
        else {
            return Err("Expected created".into());
        };

        Ok(match result {
            CreateResult::Created {
                space_id,
                generation,
                space_instance,
            } if space_id == space(address)? => {
                json!({
                    "status": "committed", "generation": generation,
                    "space_instance": at(address,Entity::Row(space_instance),vec![])?.to_string(),
                    "owner": self.principal.as_str()
                })
            }
            CreateResult::Created { .. } => return Err("Created space mismatch".into()),
            CreateResult::Refused => json!({"status":"refused"}),
            CreateResult::Unknown(number) => json!({"status":"uncertain","number":number}),
            CreateResult::Busy { retry_after_ms } => {
                json!({"status":"busy","retry_after_ms":retry_after_ms})
            }
        })
    }

    /// Sets the owner-selected instance of the space's genesis lineage.
    pub async fn set_root(&mut self, base: &Address, instance: Id, id: Id) -> Result<Json> {
        self.check_authority(base)?;
        if self.branch.is_some() || base.entity().is_some() || !base.tokens().is_empty() {
            return Err(usage("Expected a space address on the main line").into());
        }
        let address = at(base, Entity::Row(instance), vec![])?;
        let request = ClientMessage::DesignateRoot {
            client_event_id: id.to_vec(),
            space: space(base)?.to_vec(),
            instance: Some(instance.to_vec()),
        }
        .encode()?;
        self.submit_labeled(id, &address, "set-root", (json!({}), vec![]), request, true)
            .await
            .map(|reply| reply.json)
    }

    /// Submits an exported verb by its described argument record.
    pub async fn call(
        &mut self,
        address: &Address,
        args: Json,
        id: Id,
        confirm: Confirmation<'_>,
    ) -> Result<Json> {
        Ok(self.call_labeled(address, args, id, confirm).await?.json)
    }

    /// Submits a verb with the portable label of the result or refusal detail.
    pub async fn call_labeled(
        &mut self,
        address: &Address,
        args: Json,
        id: Id,
        confirm: Confirmation<'_>,
    ) -> Result<LabeledOutcome> {
        self.call_inner(address, args, id, None, confirm).await
    }

    /// Reviews the terms for grant, revoke, delete or invite. The host
    /// must show the supplied terms and return true only for the person's
    /// explicit confirmation. For [`Surface::Native`] the control must be
    /// outside every pattern's web view. The host supplies the disclosures
    /// required by SPACE-18 and SHARE-5, including what members can read and
    /// which follows continue when an owner is removed or demoted.
    /// Cancellation, expiry and unreviewed targets prevent submission.
    pub async fn call_reviewed(
        &mut self,
        address: &Address,
        args: Json,
        id: Id,
        surface: Surface,
        confirm: Confirmation<'_>,
    ) -> Result<LabeledOutcome> {
        self.call_inner(address, args, id, Some(surface), confirm)
            .await
    }

    /// Asks for a reviewed deletion only if nobody else has access at commit.
    pub async fn delete_unshared(
        &mut self,
        base: &Address,
        id: Id,
        confirm: Confirmation<'_>,
    ) -> Result<LabeledOutcome> {
        let address = at(base, Entity::SpaceInstance, vec!["delete".into()])?;
        let args = json!({"space": hex::encode(space(base)?), "onlyIfUnshared": true});
        self.call_reviewed(&address, args, id, Surface::Terminal, confirm)
            .await
    }

    /// Submits without a gesture against the declaring plan. Use the plan hash
    /// from `Described::origin` for an inherited verb and `Described::plan_hash`
    /// for a local verb. A `busy` reply means the server did not admit the call,
    /// so the client retries within the outage budget. For any other incomplete
    /// outcome the caller can check the journal before deciding to replay.
    /// `limits` are the clauses of the labels of everything that a model had
    /// read when it chose the call.
    pub async fn call_pinned(
        &mut self,
        address: &Address,
        args: Json,
        id: Id,
        plan: Id,
        limits: &[Clause],
    ) -> Result<LabeledOutcome> {
        let mut lease = self.clone();
        lease.auto_reconnect = false;
        let mut outage = lease.outage(BusyKind::Write);
        let target = outage.retrying(|| lease.target(address, true)).await?;
        if address.entity() == Some(&Entity::SpaceInstance)
            && target.description.lineage.0 != *b"commonfabric-space-instance-v001"
        {
            return Err("Unexpected space interface".into());
        }
        if target.description.plan_hash.0 != plan {
            return Err(crate::Failure(json!({"status":"plan-changed"})).into());
        }
        if target.export.needs_person {
            return Err(usage("This verb requires a person").into());
        }
        Box::pin(
            lease.submit_target(&mut outage, target, args, limits, id, None, &mut |_| {
                Ok(false)
            }),
        )
        .await
    }

    pub(crate) async fn call_inner(
        &mut self,
        address: &Address,
        args: Json,
        id: Id,
        surface: Option<Surface>,
        confirm: &mut (impl FnMut(&Json) -> Result<bool> + ?Sized),
    ) -> Result<LabeledOutcome> {
        // One budget for the whole call: resolving its target, then
        // resending it while busy.
        let mut outage = self.outage(BusyKind::Write);
        let t = outage.retrying(|| self.target(address, true)).await?;
        if address.entity() == Some(&Entity::SpaceInstance)
            && t.description.lineage.0 != *b"commonfabric-space-instance-v001"
        {
            return Err("Unexpected space interface".into());
        }
        Box::pin(self.submit_target(&mut outage, t, args, &[], id, surface, confirm)).await
    }

    /// Confirms (if reviewed), journals and sends the call once, then
    /// waits out `busy` replies within `outage`.
    #[allow(clippy::too_many_arguments)]
    async fn submit_target(
        &mut self,
        outage: &mut Outage,
        t: Target,
        args: Json,
        limits: &[Clause],
        id: Id,
        surface: Option<Surface>,
        confirm: &mut (impl FnMut(&Json) -> Result<bool> + ?Sized),
    ) -> Result<LabeledOutcome> {
        let address = &t.address;
        let reserved = t.description.lineage.0 == *b"commonfabric-space-instance-v001";
        let reviewed =
            if reserved && !self.signed_acts && t.export.id == SpaceVerbId::Recover as u32 {
                Some(SpaceVerbId::Recover)
            } else {
                reviewed_verb(t.export.id).filter(|_| reserved)
            };
        if surface.is_some() && reviewed.is_none() {
            return Err(usage("Expected a reviewed space verb").into());
        }
        let (mut event, instances) = if reserved {
            let arguments = values::reserved(&t.export, &args)?;
            let evidence = if let Some(verb) = reviewed {
                let surface = surface.unwrap_or(Surface::Terminal);
                let evidence = self
                    .review(&t, verb, &arguments, surface, id, confirm)
                    .await?;
                // Interactive confirmation time should not consume the retry
                // budget for any subsequent `busy` replies.
                *outage = self.outage(BusyKind::Write);
                Some(evidence)
            } else {
                None
            };
            let created_at_ms = evidence
                .as_deref()
                .and_then(|bytes| {
                    commonfabric_core_protocol::interaction::Signed::decode(bytes).ok()
                })
                .and_then(|s| match s.body {
                    commonfabric_core_protocol::interaction::Body::Invoke(i) => {
                        Some(i.created_at_ms)
                    }
                    _ => None,
                })
                .unwrap_or_else(now);
            (
                EventMessage {
                    space: space(address)?.to_vec(),
                    instance: t.instance.to_vec(),
                    handler: t.export.id,
                    client_event_id: id.to_vec(),
                    plan: Some(t.description.plan_hash.0),
                    created_at_ms: created_at_ms as f64,
                    arguments,
                    evidence,
                    session_values: vec![],
                    owning_row: None,
                    dependencies: vec![],
                    statement: vec![],
                },
                vec![],
            )
        } else {
            values::event(
                self,
                address,
                t.instance,
                t.description.plan_hash,
                &t.export,
                id,
                &args,
            )
            .await?
        };
        if !limits.is_empty() {
            event.statement = values::statement(&t.export, &args, limits)?;
        }
        let bytes = ClientMessage::Event(event).encode_scoped(self.branch)?;
        let first = Box::pin(self.submit_once(
            outage,
            id,
            &t.address,
            &t.export.name,
            (args, instances),
            bytes,
            reserved,
        ))
        .await;
        Box::pin(self.settle_busy(outage, id, first)).await
    }

    /// A recipient may have no membership until this event commits.
    pub async fn redeem(
        &mut self,
        address: &Address,
        invitation: [u8; 16],
        secret: Option<Vec<u8>>,
        id: Id,
    ) -> Result<Json> {
        Ok(self
            .redeem_labeled(address, invitation, secret, id)
            .await?
            .json)
    }

    /// Redeems an invitation with the released observation label.
    pub async fn redeem_labeled(
        &mut self,
        address: &Address,
        invitation: [u8; 16],
        secret: Option<Vec<u8>>,
        id: Id,
    ) -> Result<LabeledOutcome> {
        self.check_authority(address)?;
        let Some(Entity::Row(instance)) = address.entity() else {
            return Err(usage("Expected canonical space instance address").into());
        };
        let verb = SpaceVerb::Redeem(invitation, secret.as_deref());
        let arguments = invitation_arguments(verb).ok_or("Invalid redemption")?;
        let event = EventMessage {
            space: space(address)?.to_vec(),
            instance: instance.to_vec(),
            handler: verb.id() as u32,
            client_event_id: id.to_vec(),
            plan: Some(self.signing_coordinates(address).await?),
            created_at_ms: now() as f64,
            arguments,
            evidence: None,
            session_values: vec![],
            owning_row: None,
            dependencies: vec![],
            statement: vec![],
        };
        self.submit_labeled(
            id,
            address,
            "redeem",
            (
                json!({"id":hex::encode(invitation),"secret":secret.map(hex::encode)}),
                vec![],
            ),
            ClientMessage::Event(event).encode_scoped(self.branch)?,
            true,
        )
        .await
    }

    async fn review(
        &mut self,
        t: &Target,
        verb: SpaceVerbId,
        arguments: &[u8],
        surface: Surface,
        id: Id,
        confirm: &mut (impl FnMut(&Json) -> Result<bool> + ?Sized),
    ) -> Result<Vec<u8>> {
        let space_id = space(&t.address)?;
        if !space_instance::SPACE_VERBS.contains(&(t.export.name.as_str(), verb)) {
            return Err("Inconsistent reviewed verb".into());
        }
        let (shown, terms) = review_terms(verb, arguments)?;
        if self.branch.is_some() {
            return Err(usage("Reviewed space actions require the main space").into());
        }
        let binding = self.interaction.as_ref().ok_or("Missing signing session")?;
        let space = self
            .space_key(&space_id)?
            .ok_or("Missing space public key")?;
        use commonfabric_core_protocol::interaction::{
            ACT_LIFETIME_MS, Act, Action, Authority, Body, Event, Invocation, Signed, SignedAct,
            Target,
        };
        // The person has the render interval to decide. The act can then
        // wait in a queue until its own deadline (SPACE-25).
        let created_at_ms = now();
        let validity = binding
            .welcome
            .as_ref()
            .ok_or("Missing signing limits")?
            .render_validity_ms;
        let deadline = created_at_ms
            .checked_add(ACT_LIFETIME_MS)
            .ok_or("Invalid action time")?;
        let confirm_by_ms = created_at_ms + validity.min(ACT_LIFETIME_MS);
        let expires_at_ms = if self.signed_acts {
            deadline
        } else {
            confirm_by_ms
        };
        let terms = json!({
            "created_at_ms": created_at_ms,
            "confirm_by_ms": confirm_by_ms,
            "expires_at_ms": expires_at_ms,
            "principal": self.principal.as_str(),
            "target": t.address.to_string(),
            "verb": t.export.name,
            "requirements": t.export.requirements,
            "arguments": terms,
        });
        if !confirm(&terms)? || now() > confirm_by_ms {
            return Err(Failure(json!({"status":"refused","class":"evidence"})).into());
        }
        let request_id = self.request_id()?;
        let mut signed = Signed {
            request_id,
            session_slot: binding.session_slot,
            space,
            body: Body::Invoke(Invocation {
                branch: None,
                client_event_id: id.to_vec(),
                created_at_ms,
                event_seq: request_id.into(),
                action: Action::Event(Box::new(Event {
                    target: Target {
                        instance: t.instance,
                        handler: verb as u32,
                        owning_row: None,
                    },
                    plan_hash: t.description.plan_hash.0,
                    arguments: arguments.to_vec(),
                    authority: if self.signed_acts {
                        Authority::Space(Box::new(SignedAct {
                            act: Act {
                                space: space_id,
                                verb: verb as u32,
                                terms: shown,
                            },
                            surface: surface as u8,
                            until_ms: expires_at_ms,
                        }))
                    } else {
                        Authority::SpaceConfirmation(surface as u8)
                    },
                    session_scope_values: vec![],
                    dependencies: vec![],
                    after_burst_id: None,
                    sealed_burst: None,
                    statement: vec![],
                })),
            }),
            signature: vec![],
        };
        let payload = signed
            .payload(
                binding.session_anchor,
                None,
                commonfabric_core_identity::sha256,
            )
            .map_err(|_| "Invalid reviewed action")?;
        signed.signature = self.credentials.signer.try_sign_cose(&payload)?.to_vec();
        signed.encode().map_err(|_| "Invalid review proof".into())
    }
}

/// Derives the display and signature from the same canonical argument bytes.
/// Numeric aliases from a generic call receive the same review as named fields.
fn review_terms(verb: SpaceVerbId, bytes: &[u8]) -> Result<(Vec<u8>, Json)> {
    use commonfabric_core_protocol::{outcome::Value, space::read_arguments};
    use space_instance::Subject;
    if verb == SpaceVerbId::Recover {
        let fields = read_arguments(bytes).ok_or("Invalid position")?;
        let Some(Value::Bytes(position)) = fields.get(&1) else {
            return Err("Missing position".into());
        };
        return Ok((
            bytes.to_vec(),
            json!({"position":u64::from_le_bytes(position.as_slice().try_into()?)}),
        ));
    }
    let subject = |s| -> Result<String> {
        match s {
            Subject::Group(_) => Err(usage("Invalid reviewed subject").into()),
            Subject::Everyone => Ok("everyone".into()),
            Subject::Principal(p) => Ok(MlDsa65Did::from_digest(p.0).to_string()),
        }
    };
    let action =
        space_verb(verb as u32, bytes).ok_or_else(|| usage("Invalid reviewed arguments"))?;
    let terms = match action {
        SpaceVerb::Grant(s, role) => {
            json!({"subject":subject(s)?,"role":format!("{role:?}").to_lowercase()})
        }
        SpaceVerb::Revoke(s) => json!({"subject":subject(s)?}),
        SpaceVerb::Delete(id) => json!({"space":MlDsa65Did::from_digest(id).as_str()}),
        SpaceVerb::DeleteWithGuard {
            space,
            only_if_unshared,
        } => {
            json!({"space":MlDsa65Did::from_digest(space).as_str(), "onlyIfUnshared":only_if_unshared})
        }
        SpaceVerb::Invite(i) => json!({
            "id":hex::encode(i.id),"role":format!("{:?}",i.role).to_lowercase(),
            "addressee":i.addressee.map(|p| MlDsa65Did::from_digest(p.0).to_string()),
            "max_uses":i.max_uses,"expires_at_ms":i.expires_at_ms,"note":i.note,
            "space_name":i.space_name,"inviter_name":i.inviter_name,
            "secret_digest":i.secret.map(|s|hex::encode(content_hash(s)))
        }),
        _ => return Err("Unexpected reviewed action".into()),
    };
    Ok((action.arguments(), terms))
}

#[cfg(test)]
mod tests {
    use super::*;
    use commonfabric_core_protocol::admin::{Invite, PrincipalId, Role, Subject};

    #[test]
    fn reviewed_terms_match_the_signed_arguments_for_each_space_verb() {
        use commonfabric_core_protocol::{outcome::Value, space::arguments};
        let record = arguments(&[(1, Value::Bytes(42u64.to_le_bytes().to_vec()))].into()).unwrap();
        assert_eq!(
            review_terms(SpaceVerbId::Recover, &record).unwrap(),
            (record, json!({"position":42}))
        );
        let member = PrincipalId([2; 32]);
        let subject = Subject::Principal(member);
        let did = MlDsa65Did::from_digest(member.0).to_string();
        let invite = SpaceVerb::Invite(Invite {
            id: [7; 16],
            role: Role::Reader,
            addressee: None,
            max_uses: 2,
            expires_at_ms: 500,
            note: "Join",
            space_name: None,
            inviter_name: None,
            secret: Some(&[4; 32]),
        });
        for (verb, expected) in [
            (
                SpaceVerb::Grant(subject, Role::Reader),
                json!({"subject":did,"role":"reader"}),
            ),
            (SpaceVerb::Revoke(subject), json!({"subject":did})),
            (SpaceVerb::Delete(member.0), json!({"space":did})),
            (
                SpaceVerb::DeleteWithGuard {
                    space: member.0,
                    only_if_unshared: false,
                },
                json!({"space":did,"onlyIfUnshared":false}),
            ),
            (
                SpaceVerb::DeleteWithGuard {
                    space: member.0,
                    only_if_unshared: true,
                },
                json!({"space":did,"onlyIfUnshared":true}),
            ),
            (
                invite,
                json!({
                    "id":hex::encode([7;16]), "role":"reader", "addressee":null,
                    "max_uses":2,"expires_at_ms":500,"note":"Join",
                    "space_name":null,"inviter_name":null,
                    "secret_digest":hex::encode(content_hash(&[4;32]))
                }),
            ),
        ] {
            let record = invitation_arguments(verb).unwrap_or_else(|| verb.arguments());
            assert_eq!(
                review_terms(verb.id(), &record).unwrap(),
                (verb.arguments(), expected)
            );
        }
    }
}
