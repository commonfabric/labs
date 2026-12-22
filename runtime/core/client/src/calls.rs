//! Signed genesis and verb submission, including template-free space review.

use commonfabric_core_identity::{MlDsa65Did, SigningKey};
use commonfabric_core_ir::{bundle::content_hash, plan::LineageId};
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

/// What a reviewed verb of the space instance carries.
#[derive(Clone, Copy, Eq, PartialEq)]
pub(crate) enum Gesture {
    /// Evidence for a reviewed verb, signed after the confirmation, on a
    /// terminal unless a surface is named, and none for any other verb.
    AsNeeded(Option<Surface>),
    /// No evidence, for a `delete` that SPACE-26 admits.
    Omitted,
}

/// Called with the exact terms the person is asked to authorize.
pub type Confirmation<'a> = &'a mut dyn FnMut(&Json) -> Result<bool>;

/// Checks the independently installed UI declaration before showing a
/// review or asking the signer to attest to its activation.
pub fn matches_reviewed_ui(spec: &Json, shown: &Json) -> bool {
    spec["version"] == 2
        && ["action", "surface", "integrity"].iter().all(|key| {
            spec[*key]
                .as_str()
                .is_some_and(|name| !name.is_empty() && name.trim() == name && shown[*key] == name)
        })
}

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
        self.call_inner(address, args, id, Gesture::AsNeeded(None), confirm)
            .await
    }

    /// Reviews the terms for grant, revoke, delete, invite or recover. The host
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
        self.call_inner(address, args, id, Gesture::AsNeeded(Some(surface)), confirm)
            .await
    }

    /// Deletes the space `base` with no evidence of a gesture. The server
    /// admits this only on a session of the principal's own key, and only
    /// while no other subject has an entry, the space has no publication and
    /// no invitation is active (SPACE-26).
    pub async fn delete_unshared(&mut self, base: &Address, id: Id) -> Result<LabeledOutcome> {
        let address = at(base, Entity::SpaceInstance, vec!["delete".into()])?;
        let args = json!({"space": hex::encode(space(base)?)});
        self.call_inner(&address, args, id, Gesture::Omitted, &mut |_| Ok(false))
            .await
    }

    /// Submits without a gesture against the declaring plan. Use the plan hash
    /// from `Described::origin` for an inherited verb and `Described::plan_hash`
    /// for a local verb. The client resends a `busy` call under the same ID
    /// within the outage budget. A call that is still `busy` may have run
    /// (SERVER-65). For that or any other incomplete outcome, use
    /// [`outcome`](Self::outcome) or [`replay`](Self::replay) with the same ID.
    pub async fn call_pinned(
        &mut self,
        address: &Address,
        args: Json,
        id: Id,
        plan: Id,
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
        Box::pin(lease.submit_target(
            &mut outage,
            target,
            args,
            id,
            Gesture::AsNeeded(None),
            &mut |_| Ok(false),
        ))
        .await
    }

    pub(crate) async fn call_inner(
        &mut self,
        address: &Address,
        args: Json,
        id: Id,
        gesture: Gesture,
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
        Box::pin(self.submit_target(&mut outage, t, args, id, gesture, confirm)).await
    }

    /// Confirms (if reviewed), journals and sends the call once, then
    /// waits out `busy` replies within `outage`.
    async fn submit_target(
        &mut self,
        outage: &mut Outage,
        t: Target,
        args: Json,
        id: Id,
        gesture: Gesture,
        confirm: &mut (impl FnMut(&Json) -> Result<bool> + ?Sized),
    ) -> Result<LabeledOutcome> {
        let address = &t.address;
        let reserved = t.description.lineage.0 == *b"commonfabric-space-instance-v001";
        let reviewed = reviewed_verb(t.export.id).filter(|_| reserved);
        if gesture != Gesture::AsNeeded(None) && reviewed.is_none() {
            return Err(usage("Expected a reviewed space verb").into());
        }
        let (event, instances) = if reserved {
            let mut references = Vec::new();
            let arguments = values::reserved_at(&t.export, &args, Some(address), &mut references)?;
            let mut instances = Vec::new();
            for reference in references {
                let (_, instance, kind) = self.lookup(&reference).await?;
                if !matches!(
                    kind,
                    commonfabric_core_protocol::resolve::Kind::Instance { .. }
                ) || !matches!(reference.entity(), Some(Entity::Row(id)) if *id == instance)
                {
                    return Err(Failure(
                        json!({"status":"not-found","address":reference.to_string()}),
                    )
                    .into());
                }
                instances.push(reference.to_string());
            }
            let evidence = if let (Some(verb), Gesture::AsNeeded(surface)) = (reviewed, gesture) {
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
                },
                instances,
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
        let first = Box::pin(self.submit_once(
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

    /// Trusted shell entry point. The local host supplies the
    /// exact reviewed descriptor and receipt after activation in its own UI.
    /// The client sends the gesture once. After a `busy` reply it may have run
    /// (SERVER-65), so the host calls [`replay`](Self::replay) with the same ID.
    /// The status `fresh-gesture-required` then shows that it did not run, and
    /// the host can accept another activation.
    pub async fn mounted_gesture(
        &mut self,
        address: &Address,
        id: Id,
        msg: &Json,
        pin: &Json,
    ) -> Result<Json> {
        use commonfabric_core_identity::sha256;
        use commonfabric_core_kernel::trusted::interaction::{
            Binding, Review, discloses_digest, snapshot_digest,
        };
        use commonfabric_core_protocol::interaction::{
            Action, Authority, Body, Event, Invocation, Signed, Target,
        };
        let activated = self.gesture_time_ms();
        let t = self.target(address, true).await?;
        let raw = msg["manifest"].as_str().ok_or("Missing template")?;
        let spec: Json = serde_json::from_str(raw)?;
        let hash = sha256(raw.as_bytes());
        let shown = &msg["shown"];
        let grant = &pin["grant"];
        let provider = hex::encode(t.instance);
        let plan = t.description.plan_hash.0;
        let presenter = shown["presenter"].as_str().ok_or("Missing presenter")?;
        if self.branch.is_some()
            || msg["locked"] != false
            || pin["template"] != raw
            || shown["template"] != hex::encode(hash)
            || shown["slot"] != pin["slot"]
            || spec["slot"] != pin["slot"]
            || !matches_reviewed_ui(&spec, shown)
            || spec["verb"] != t.export.name
            || pin["verbs"][&t.export.name] != address.to_string()
            || shown["verb"].as_str() != Some(t.export.id.to_string().as_str())
            || shown["provider"] != provider
            || shown["plan"] != hex::encode(plan)
            || grant["providerPlan"] != shown["plan"]
            || grant["plan"] != shown["wrapper"]
            || grant["address"]
                .as_str()
                .and_then(|s| s.rsplit_once("cfrow1:"))
                .map(|p| p.1)
                != Some(presenter)
            || msg["user_position"] != Json::Null
        {
            return Err("Unapproved mounted action".into());
        }
        let (mut m, instances) = values::event(
            self,
            address,
            t.instance,
            t.description.plan_hash,
            &t.export,
            id,
            &json!({}),
        )
        .await?;
        m.created_at_ms = activated as f64;
        let position = msg["position"].as_u64().ok_or("Missing position")?;
        let sub: u32 = serde_json::from_value(msg["sub_id"].clone())?;
        let view: u32 = shown["view"].as_str().ok_or("Missing view")?.parse()?;
        let values: std::collections::BTreeMap<String, String> =
            serde_json::from_value(shown.clone())?;
        let digest = hex::encode(commonfabric_core_protocol::interaction::disclosure_digest(
            &values,
        ));
        let payload = json!({
            "plan_hash": shown["plan"],
            "template_hash": shown["contract"],
            "action_node": shown["action"],
            "instance": provider,
            "owning_row": shown["owner"],
            "positions": {"space": position},
            "disclosed_digest": digest,
            "user_inputs": {},
            "nonce": hex::encode(id),
            "gesture_time": m.created_at_ms as u64
        })
        .to_string();
        let mut path = sub.to_le_bytes().to_vec();
        path.extend(view.to_le_bytes());
        path.extend(payload.as_bytes());
        let instance = hex::decode(presenter)?;
        let holes = values
            .iter()
            .map(|(k, v)| Binding {
                name: k.as_bytes(),
                value: v.as_bytes(),
                label: &[],
                provenance: &instance,
                threshold: &plan,
            })
            .collect::<Vec<_>>();
        let review = Review {
            template_hash: hash,
            action_node: 0,
            path,
            snapshot_digest: snapshot_digest(&holes, sha256).ok_or("Invalid snapshot")?,
            discloses_digest: discloses_digest(&holes, sha256).ok_or("Invalid disclosure")?,
            inputs_digest: discloses_digest(&[], sha256).ok_or("Invalid inputs")?,
            instance_handle: instance,
            row_handle: t.instance.to_vec(),
            rendered_positions: position.to_le_bytes().to_vec(),
            render_seq: msg["render_seq"].as_u64().ok_or("Missing delivery")?,
        };
        let binding = self.interaction.as_ref().ok_or("Missing signing session")?;
        let request_id = self.request_id()?;
        let mut signed = Signed {
            request_id,
            session_slot: binding.session_slot,
            space: self
                .space_key(&space(address)?)?
                .ok_or("Missing space key")?,
            body: Body::Invoke(Invocation {
                branch: None,
                client_event_id: id.to_vec(),
                created_at_ms: m.created_at_ms as u64,
                event_seq: request_id.into(),
                action: Action::Event(Box::new(Event {
                    target: Target {
                        instance: t.instance,
                        handler: t.export.id,
                        owning_row: None,
                    },
                    plan_hash: plan,
                    arguments: m.arguments.clone(),
                    authority: Authority::Reviewed(Box::new(review)),
                    session_scope_values: m.session_values.clone(),
                    dependencies: vec![],
                    after_burst_id: None,
                    sealed_burst: None,
                })),
            }),
            signature: vec![],
        };
        let payload = signed
            .payload(binding.session_anchor, None, sha256)
            .map_err(|_| "Invalid review")?;
        signed.signature = self.credentials.signer.try_sign_cose(&payload)?.to_vec();
        m.evidence = Some(signed.encode().map_err(|_| "Invalid proof")?);
        let bytes = ClientMessage::Event(m).encode_scoped(None)?;
        Ok(self
            .submit_once(
                id,
                &t.address,
                &t.export.name,
                (json!({}), instances),
                bytes,
                false,
            )
            .await?
            .json)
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
        let (_, terms) = review_terms(verb, arguments)?;
        if self.branch.is_some() {
            return Err(usage("Reviewed space actions require the main space").into());
        }
        let binding = self.interaction.as_ref().ok_or("Missing signing session")?;
        let space = self
            .space_key(&space_id)?
            .ok_or("Missing space public key")?;
        use commonfabric_core_protocol::interaction::{
            Action, Authority, Body, Event, Invocation, Signed, Target,
        };
        let expires = now().saturating_add(
            binding
                .welcome
                .as_ref()
                .ok_or("Missing signing limits")?
                .render_validity_ms,
        );
        let terms = json!({"expires_at_ms":expires,"principal":self.principal.as_str(),"target":t.address.to_string(),"verb":t.export.name,"requirements":t.export.requirements,"arguments":terms});
        if !confirm(&terms)? || now() > expires {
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
        signed.signature = self.credentials.signer.try_sign_cose(&payload)?.to_vec();
        signed.encode().map_err(|_| "Invalid review proof".into())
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
