//! Signed genesis and verb submission, including template-free space review.

use commonfabric_core_identity::{MlDsa65Did, SigningKey};
use commonfabric_core_ir::{bundle::content_hash, plan::LineageId};
use commonfabric_core_protocol::admin::{
    self as space_instance, SpaceVerb, SpaceVerbId, space_review_signing_bytes,
};
use commonfabric_core_protocol::protocol::{ClientMessage, EventMessage};
use commonfabric_core_protocol::space::{
    Create, CreateResult, Created, Genesis, Nonce, Review, invitation_arguments, reviewed_verb,
    space_verb,
};

use crate::session::Key;
use crate::{
    Address, Client, Entity, Failure, Id, Json, LabeledOutcome, Result, Surface, at, json, now,
    read::Target, space, usage, values,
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
            signature: vec![],
        };
        genesis.signature = signer.try_sign(&genesis.signing_bytes())?.to_vec();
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

    /// Requests a nonce for grant, revoke, delete, invite or recover. The host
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

    /// Submits only against the described plan, without a gesture or automatic
    /// redelivery. The caller can query the journal before deciding to replay.
    pub async fn call_pinned(
        &mut self,
        address: &Address,
        args: Json,
        id: Id,
        plan: Id,
    ) -> Result<LabeledOutcome> {
        let mut lease = self.clone();
        lease.auto_reconnect = false;
        let target = lease.target(address, true).await?;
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
        lease
            .submit_target(target, args, id, None, &mut |_| Ok(false))
            .await
    }

    pub(crate) async fn call_inner(
        &mut self,
        address: &Address,
        args: Json,
        id: Id,
        required_surface: Option<Surface>,
        confirm: &mut (impl FnMut(&Json) -> Result<bool> + ?Sized),
    ) -> Result<LabeledOutcome> {
        let t = self.target(address, true).await?;
        if address.entity() == Some(&Entity::SpaceInstance)
            && t.description.lineage.0 != *b"commonfabric-space-instance-v001"
        {
            return Err("Unexpected space interface".into());
        }
        self.submit_target(t, args, id, required_surface, confirm)
            .await
    }

    async fn submit_target(
        &mut self,
        t: Target,
        args: Json,
        id: Id,
        required_surface: Option<Surface>,
        confirm: &mut (impl FnMut(&Json) -> Result<bool> + ?Sized),
    ) -> Result<LabeledOutcome> {
        let address = &t.address;
        let reserved = t.description.lineage.0 == *b"commonfabric-space-instance-v001";
        let reviewed = reviewed_verb(t.export.id).filter(|_| reserved);
        if required_surface.is_some() && reviewed.is_none() {
            return Err(usage("Expected a reviewed space verb").into());
        }
        let (event, instances) = if reserved {
            let arguments = values::reserved(&t.export, &args)?;
            let evidence = if let Some(verb) = reviewed {
                let surface = required_surface.unwrap_or(Surface::Terminal);
                Some(
                    self.review(&t, verb, &arguments, surface, id, confirm)
                        .await?,
                )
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
        let bytes = ClientMessage::Event(event).encode_scoped(self.branch)?;
        self.submit_labeled(
            id,
            &t.address,
            &t.export.name,
            (args, instances),
            bytes,
            reserved,
        )
        .await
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
            plan: None,
            created_at_ms: now() as f64,
            arguments,
            evidence: None,
            session_values: vec![],
            owning_row: None,
            dependencies: vec![],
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
        let (digest, terms) = review_terms(verb, arguments)?;
        if verb != SpaceVerbId::Recover
            && self.branch.is_none()
            && let Some(binding) = &self.interaction
            && let Some(space) = self.space_key(&space_id)?
        {
            use commonfabric_core_protocol::interaction::{
                Action, Authority, Body, Event, Invocation, Signed, Target,
            };
            let terms = json!({"principal":self.principal.as_str(),"target":t.address.to_string(),"verb":t.export.name,"requirements":t.export.requirements,"arguments":terms});
            if !confirm(&terms)? {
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
                    created_at_ms: now(),
                    event_seq: request_id.into(),
                    action: Action::Event(Box::new(Event {
                        target: Target {
                            instance: t.instance,
                            handler: verb as u32,
                            owning_row: None,
                        },
                        plan_hash: t.description.plan_hash.0,
                        arguments: arguments.to_vec(),
                        authority: Authority::Space(surface as u8),
                        session_scope_values: vec![],
                        dependencies: vec![],
                        after_burst_id: None,
                        sealed_burst: None,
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
            signed.signature = self.credentials.signer.try_sign(&payload)?[1952..].to_vec();
            return signed.encode().map_err(|_| "Invalid review proof".into());
        }
        let request = Review {
            request_id: self.request_id()?,
            space_id,
            verb_id: verb as u32,
        };
        let bytes = self
            .exchange(
                Key::Request(request.request_id),
                request.encode().ok_or("Invalid review")?,
            )
            .await?;
        let Some(Nonce {
            seq: _,
            request_id: _,
            nonce,
            expires_at_ms,
        }) = Nonce::decode(&bytes)
        else {
            return Err("Expected review nonce".into());
        };

        let terms = json!({
            "principal": self.principal.as_str(), "target": t.address.to_string(),
            "verb": t.export.name, "requirements": t.export.requirements,
            "arguments": terms, "expires_at_ms": expires_at_ms
        });
        let confirmed = confirm(&terms)?;
        let gesture_time_ms = now();
        if !confirmed || gesture_time_ms >= expires_at_ms {
            return Err(Failure(json!({"status":"refused","class":"evidence"})).into());
        }
        let mut proof = space_review_signing_bytes(&space_instance::Review {
            space_id,
            verb_id: verb,
            args_digest: digest,
            nonce,
            gesture_time_ms: gesture_time_ms as i64,
            surface,
        });
        proof.extend(self.credentials.signer.try_sign(&proof)?);
        Ok(proof)
    }
}

/// Derives the display and signature from the same canonical argument bytes.
/// Numeric aliases from a generic call receive the same review as named fields.
fn review_terms(verb: SpaceVerbId, bytes: &[u8]) -> Result<(Id, Json)> {
    use commonfabric_core_protocol::{outcome::Value, space::read_arguments};
    use space_instance::Subject;
    if verb == SpaceVerbId::Recover {
        let fields = read_arguments(bytes).ok_or("Invalid position")?;
        let Some(Value::Bytes(position)) = fields.get(&1) else {
            return Err("Missing position".into());
        };
        return Ok((
            content_hash(bytes),
            json!({"position":u64::from_le_bytes(position.as_slice().try_into()?)}),
        ));
    }
    let subject = |s| match s {
        Subject::Everyone => "everyone".into(),
        Subject::Principal(p) => MlDsa65Did::from_digest(p.0).to_string(),
    };
    let action =
        space_verb(verb as u32, bytes).ok_or_else(|| usage("Invalid reviewed arguments"))?;
    let terms = match action {
        SpaceVerb::Grant(s, role) => {
            json!({"subject":subject(s),"role":format!("{role:?}").to_lowercase()})
        }
        SpaceVerb::Revoke(s) => json!({"subject":subject(s)}),
        SpaceVerb::Delete(id) => json!({"space":MlDsa65Did::from_digest(id).as_str()}),
        SpaceVerb::Invite(i) => json!({
            "id":hex::encode(i.id),"role":format!("{:?}",i.role).to_lowercase(),
            "addressee":i.addressee.map(|p|subject(Subject::Principal(p))),
            "max_uses":i.max_uses,"expires_at_ms":i.expires_at_ms,"note":i.note,
            "space_name":i.space_name,"inviter_name":i.inviter_name,
            "secret_digest":i.secret.map(|s|hex::encode(content_hash(s)))
        }),
        _ => return Err("Unexpected reviewed action".into()),
    };
    Ok((action.args_digest(), terms))
}

#[cfg(test)]
mod tests {
    use super::*;
    use commonfabric_core_protocol::{
        admin::{Invite, PrincipalId, Role, Subject},
        outcome::Value,
        space::arguments,
    };

    #[test]
    fn reviewed_terms_match_the_signed_arguments_for_each_space_verb() {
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
                (verb.args_digest(), expected)
            );
        }
        let record = arguments(&[(1, Value::Bytes(42u64.to_le_bytes().to_vec()))].into()).unwrap();
        assert_eq!(
            review_terms(SpaceVerbId::Recover, &record).unwrap(),
            (content_hash(&record), json!({"position":42}))
        );
    }
}
