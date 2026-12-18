//! Trusted shell actions for installed templates and deployment surfaces.
//! Reviews are session-local and die with the signing connection.

use super::{Peer, create::Live};
use crate::{auth::hex, lifecycle::now, plans::ReviewCrypto, protocol::EventMessage};
use commonfabric_core_abi::space::{Nonce, Review, TemplateReview};
use commonfabric_core_exec::{cfc::ReviewTarget, client, space_instance::SpaceVerbId};
use commonfabric_core_ir::plan::{HandlerId, PlanHash, Scope, VerbId, atom_kind};
use commonfabric_core_kernel::trusted::{
    self, Action, Binding, NonceRecord, Refusal, ReviewState, SignedGesture, Transaction, Values,
};
use serde::Deserialize;

#[derive(Clone, Deserialize)]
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
        self.verb == verb && self.plan == hex(&plan.0)
    }
}

/// The deployment hash that authorizes this particular binding (CLIENT-70).
pub(super) struct EndorsedSurface<'a> {
    surface: Surface,
    endorsement: &'a str,
}

impl super::CreationPolicy {
    /// Resolves the same endorsement at challenge and commit. An explicit
    /// binding restricts the inputs even when the whole plan is endorsed.
    pub(super) fn surface(
        &self,
        plan: PlanHash,
        verb: u32,
        binding: Option<(&TemplateReview, &super::application::TemplateAction)>,
    ) -> Option<EndorsedSurface<'_>> {
        let configured = self.reviewed_actions.iter().find(|s| {
            s.matches(plan, verb)
                && binding.is_none_or(|(a, _)| {
                    s.template == hex(&a.template_hash) && s.action == a.action_node.to_string()
                })
        });
        if let Some(surface) = configured {
            if binding.is_some_and(|(_, state)| state.inputs != surface.inputs) {
                return None;
            }
            return Some(EndorsedSurface {
                surface: surface.clone(),
                endorsement: &surface.plan,
            });
        }
        let (action, state) = binding?;
        let endorsement = self.endorsed_plans.get(&hex(&plan.0))?;
        let surface = Surface {
            plan: endorsement.clone(),
            verb,
            template: hex(&action.template_hash),
            action: action.action_node.to_string(),
            purpose: format!("Reviewed handler {verb}"),
            inputs: state.inputs.clone(),
        };
        Some(EndorsedSurface {
            surface,
            endorsement,
        })
    }
}

impl Live {
    pub(super) fn review_pattern(
        &self,
        peer: &Peer,
        m: &Review,
        instance: [u8; 32],
        action: Option<TemplateReview>,
        settings: &super::CreationPolicy,
    ) -> Option<Vec<u8>> {
        let installed = self.instance_plan(peer, instance, None)?;
        let handler = if action.is_some() {
            if !peer.engine || !peer.verified.unrestricted() {
                return None;
            }
            HandlerId(m.verb_id)
        } else {
            let verb = installed.plan.interface.verbs.get(&VerbId(m.verb_id))?;
            let name = String::from_utf16(&verb.name.current.to_utf16()).ok()?;
            if !peer
                .verified
                .permits(installed.plan.header.lineage.0, &name)
            {
                return None;
            }
            verb.handler
        };
        if peer.session.acts_for
            || !installed.plan.handlers.contains_key(&handler)
            || peer.access(self)? < crate::describe::verb_role(&installed.plan, handler)
            || installed.plan.interface.reviewed_writers.contains(&handler) != action.is_some()
        {
            return None;
        }
        let mut positions = [(
            "space".to_owned(),
            self.reader
                .borrow_mut()
                .read(|s| Ok(s.image_positions()?.space_position))
                .ok()?,
        )]
        .into_iter()
        .collect::<std::collections::BTreeMap<_, _>>();
        let mut disclosed_bindings = Values::new();
        let mut owning_row = instance;
        let surface;
        if let Some(a) = action {
            let state =
                self.template_action(peer, instance, handler, &a, &mut Default::default())?;
            surface = settings
                .surface(installed.hash, m.verb_id, Some((&a, &state)))?
                .surface;
            if a.positions.space > state.positions.space
                || a.positions
                    .user
                    .is_some_and(|u| state.positions.user.is_none_or(|v| u > v))
            {
                return None;
            }
            positions.insert("space".into(), a.positions.space);
            if let Some(user) = a.positions.user {
                positions.insert("user".into(), user);
            }
            owning_row = a.owning_row;
            disclosed_bindings = state.disclosed;
        } else {
            surface = settings.surface(installed.hash, m.verb_id, None)?.surface;
        }
        if action.is_none()
            && installed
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
                ReviewTarget::resolve(&installed.plan, handler, |input| {
                    policy.inputs.get(&input).cloned()
                })
                .ok()?
            {
                if surface.action != contract.action
                    || surface.template != ReviewTarget::template_hash(handler, &contract)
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
            plan_hash: surface.plan,
            template_hash: surface.template,
            action_node: surface.action,
            positions,
            disclosed_bindings,
        };
        let mut reviews = peer.reviews.lock().ok()?;
        reviews.retain(|_, r| r.expires_at >= issued_at);
        if reviews.len() >= settings.max_unspent_reviews.unwrap_or(64) {
            use crate::protocol::{RefusalMessage, ServerMessage};
            return ServerMessage::Refusal(RefusalMessage {
                seq: 1,
                sub_id: 0,
                request_id: m.request_id,
                reason: crate::protocol::Refusal::Busy {
                    retry_after_ms: 1000,
                },
            })
            .encode()
            .ok();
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

// Only the nonce selects a review. The trusted verifier decodes and checks
// every field of the signed payload before admitting the write.
#[derive(Deserialize)]
struct Lookup<'a> {
    #[serde(borrow)]
    nonce: std::borrow::Cow<'a, str>,
}

// Only signed invocations admitted by the socket can carry this evidence.
// Resolve the delivery again at commit, after any time in the writer queue.
fn resolve_render(
    mounted: bool,
    peer: &Peer,
    message: &EventMessage,
) -> Option<(
    Box<trusted::interaction::Review>,
    crate::lifecycle::interaction::Render,
)> {
    use commonfabric_core_protocol::interaction::{Action, Authority, Body, Signed};
    let envelope = Signed::decode(message.evidence.as_deref()?).ok()?;
    let Body::Invoke(i) = envelope.body else {
        return None;
    };
    let Action::Event(event) = i.action else {
        return None;
    };
    if i.branch.is_some()
        || i.client_event_id != message.client_event_id
        || event.target.instance.as_slice() != message.instance
        || event.target.handler != message.handler
        || Some(event.plan_hash) != message.plan
        || event.target.owning_row.as_ref().map(|r| r.as_slice()) != message.owning_row.as_deref()
    {
        return None;
    }
    let Authority::Reviewed(review) = event.authority else {
        return None;
    };
    let auth = &peer.verified;
    let renders = auth.renders.lock().ok()?;
    let render = if mounted {
        renders.mounted(message, &review, now(), auth.validity)?
    } else {
        renders.resolve(message, &review, now(), auth.validity)?
    };
    Some((review, render))
}

/// Returns only a slice matching both signed digests, including the labels
/// and provenance that distinguish otherwise identical displayed values.
fn signed_slice(
    review: &trusted::interaction::Review,
    plan: [u8; 32],
    current: &super::application::TemplateAction,
) -> Option<Vec<u8>> {
    use commonfabric_core_identity::sha256;
    use trusted::interaction::{Binding, discloses_digest, snapshot_bytes};
    let disclosed = current
        .disclosed
        .iter()
        .map(|(name, value)| {
            let (label, provenance) = current.bindings.get(name)?;
            Some(Binding {
                name: name.as_bytes(),
                value: value.as_bytes(),
                label,
                provenance,
                // The executable fixes the integrity policy for this template hole.
                threshold: &plan,
            })
        })
        .collect::<Option<Vec<_>>>()?;
    let slice = snapshot_bytes(&disclosed)?;
    (sha256(&slice) == review.snapshot_digest
        && discloses_digest(&disclosed, sha256)? == review.discloses_digest)
        .then_some(slice)
}

pub(super) fn original_slice(
    peer: &Peer,
    message: &EventMessage,
    action: &super::application::TemplateAction,
) -> Option<Vec<u8>> {
    let (review, _) = resolve_render(false, peer, message)?;
    signed_slice(&review, message.plan?, action)
}

fn confirmation(
    peer: &Peer,
    message: &EventMessage,
    current: &super::application::TemplateAction,
) -> Option<(SignedGesture, NonceRecord, Option<Vec<u8>>)> {
    use commonfabric_core_identity::sha256;
    use trusted::interaction::{Binding, discloses_digest};
    let (review, render) = resolve_render(false, peer, message)?;
    let proof = SignedGesture {
        payload: std::str::from_utf8(review.path.get(8..)?).ok()?.to_owned(),
        signature: peer.verified.reviewed_signature(message)?,
    };
    let evidence: trusted::Evidence = serde_json::from_str(&proof.payload).ok()?;
    if evidence.gesture_time as f64 != message.created_at_ms || evidence.nonce.len() != 64 {
        return None;
    }
    let mut positions =
        std::collections::BTreeMap::from([("space".into(), render.positions.space)]);
    if let Some(user) = render.positions.user {
        positions.insert("user".into(), user);
    }
    let plan = message.plan?;
    let inputs = evidence
        .user_inputs
        .iter()
        .map(|(name, value)| Binding {
            name: name.as_bytes(),
            value: value.as_bytes(),
            label: &[],
            provenance: &[],
            threshold: &[],
        })
        .collect::<Vec<_>>();
    if discloses_digest(&inputs, sha256)? != review.inputs_digest {
        return None;
    }
    let slice = signed_slice(&review, plan, current);
    #[cfg(feature = "measure")]
    if slice.is_none() {
        super::measurement::record(super::measurement::Observation::DisclosureChanged);
    }
    let record = NonceRecord {
        session: hex(&peer.id),
        principal_key: peer.session.session_signing_key,
        claim_class: message.handler,
        nonce: evidence.nonce,
        issued_at: render.at,
        expires_at: render.at.checked_add(peer.verified.validity)?,
        instance: hex(&review.instance_handle),
        owning_row: hex(&review.row_handle),
        plan_hash: hex(&plan),
        template_hash: hex(&review.template_hash),
        action_node: review.action_node.to_string(),
        positions,
        disclosed_bindings: current.disclosed.clone(),
    };
    Some((proof, record, slice))
}

/// Resolves signed delivery handles or a legacy challenge.
pub(super) fn challenge(peer: &Peer, message: &EventMessage) -> Option<TemplateReview> {
    if let Some((r, render)) = resolve_render(false, peer, message) {
        return Some(TemplateReview {
            owning_row: r.row_handle.as_slice().try_into().ok()?,
            template_hash: r.template_hash,
            action_node: r.action_node,
            positions: render.positions,
        });
    }
    let payload = SignedGesture::evidence_payload(message.evidence.as_deref()?)?;
    let lookup: Lookup<'_> = serde_json::from_slice(&payload).ok()?;
    let records = peer.reviews.lock().ok()?;
    let r = records.get(lookup.nonce.as_ref())?;
    if r.claim_class != message.handler
        || r.instance != hex(&message.instance)
        || r.expires_at < now()
    {
        return None;
    }
    Some(TemplateReview {
        owning_row: crate::auth::decode_hex(&r.owning_row)?,
        template_hash: crate::auth::decode_hex(&r.template_hash)?,
        action_node: r.action_node.parse().ok()?,
        positions: crate::protocol::Positions {
            space: *r.positions.get("space")?,
            user: r.positions.get("user").copied(),
        },
    })
}

/// Authenticates only the gesture carried inside the verified invocation.
/// Independent challenges and succession certificates retain their own signatures.
struct GestureCrypto<'a> {
    verified: Option<&'a SignedGesture>,
    principal: [u8; 32],
}

impl trusted::SessionCrypto for GestureCrypto<'_> {
    fn verify_principal(&self, key: &[u8; 32], bytes: &[u8], signature: &[u8]) -> bool {
        if let Some(proof) = self.verified
            && let Some(payload) = bytes.strip_prefix(b"cf-gesture\n")
        {
            return *key == self.principal
                && signature == proof.signature
                && payload == proof.payload.as_bytes();
        }
        ReviewCrypto.verify_principal(key, bytes, signature)
    }
    fn decode(&self, payload: &str) -> Option<trusted::Evidence> {
        ReviewCrypto.decode(payload)
    }
    fn disclosure_digest(&self, values: &Values) -> String {
        ReviewCrypto.disclosure_digest(values)
    }
}

pub(super) struct ApprovalEvidence {
    pub id: [u8; 32],
    pub slice: Option<Vec<u8>>,
}

pub(super) struct Mounted {
    surface: Surface,
    proof: SignedGesture,
    record: NonceRecord,
    endorsement: String,
    slice: Vec<u8>,
}

// The outer review names the exact platform template and delivery. The inner
// gesture authorizes only the write contract of the provider at that edge.
pub(super) fn mounted(
    peer: &Peer,
    m: &EventMessage,
    project: impl FnOnce(&trusted::interaction::Review) -> Option<(serde_json::Value, String)>,
) -> Option<Mounted> {
    use commonfabric_core_identity::sha256;
    use trusted::interaction::{Binding, discloses_digest, snapshot_bytes};
    let (r, render) = resolve_render(true, peer, m)?;
    let proof = SignedGesture {
        payload: std::str::from_utf8(r.path.get(8..)?).ok()?.to_owned(),
        signature: peer.verified.reviewed_signature(m)?,
    };
    let evidence: trusted::Evidence = serde_json::from_str(&proof.payload).ok()?;
    if evidence.gesture_time as f64 != m.created_at_ms
        || evidence.nonce != hex(&m.client_event_id)
        || render.positions.user.is_some()
    {
        return None;
    }
    let (disclosure, endorsement) = project(&r)?;
    let values: Values = serde_json::from_value(disclosure).ok()?;
    let plan = m.plan?;
    if *values.get("template")? != hex(&r.template_hash)
        || *values.get("provider")? != hex(&m.instance)
        || *values.get("plan")? != hex(&plan)
        || *values.get("verb")? != m.handler.to_string()
    {
        return None;
    }
    let holes = values
        .iter()
        .map(|(k, v)| Binding {
            name: k.as_bytes(),
            value: v.as_bytes(),
            label: &[],
            provenance: &r.instance_handle,
            threshold: &plan,
        })
        .collect::<Vec<_>>();
    let slice = snapshot_bytes(&holes)?;
    if sha256(&slice) != r.snapshot_digest
        || discloses_digest(&holes, sha256)? != r.discloses_digest
        || discloses_digest(&[], sha256)? != r.inputs_digest
    {
        return None;
    }
    let surface = Surface {
        plan: hex(&plan),
        verb: m.handler,
        template: values.get("contract")?.clone(),
        action: values.get("action")?.clone(),
        purpose: "Mounted review".into(),
        inputs: Default::default(),
    };
    let record = NonceRecord {
        session: hex(&peer.id),
        principal_key: peer.session.session_signing_key,
        claim_class: m.handler,
        nonce: evidence.nonce,
        issued_at: render.at,
        expires_at: render.at.checked_add(peer.verified.validity)?,
        instance: hex(&m.instance),
        owning_row: values.get("owner")?.clone(),
        plan_hash: surface.plan.clone(),
        template_hash: surface.template.clone(),
        action_node: surface.action.clone(),
        positions: [("space".into(), render.positions.space)].into(),
        disclosed_bindings: values,
    };
    Some(Mounted {
        surface,
        proof,
        record,
        endorsement,
        slice,
    })
}

pub(super) struct ReviewSurfaces<'a> {
    pub mounted: Option<Mounted>,
    pub installed: Option<&'a EndorsedSurface<'a>>,
}

pub(super) fn verify_gesture(
    reader: &mut commonfabric_core_store::binding::Reader,
    peer: &Peer,
    m: &EventMessage,
    ReviewSurfaces {
        mounted,
        installed: surface,
    }: ReviewSurfaces<'_>,
    session: &mut commonfabric_core_exec::cfc::Session,
    target: Option<ReviewTarget>,
    template: Option<(
        &super::application::TemplateAction,
        PlanHash,
        HandlerId,
        u64,
    )>,
) -> Result<Option<ApprovalEvidence>, Refusal> {
    if m.evidence.is_none() && surface.is_none() && target.is_none() {
        return Ok(None);
    }
    let (surface, endorsement, receipt) = match mounted {
        Some(Mounted {
            ref surface,
            ref endorsement,
            proof,
            record,
            slice,
        }) => (surface, endorsement.as_str(), Some((proof, record, slice))),
        None => {
            let installed = surface.ok_or(Refusal::Endorsement)?;
            (&installed.surface, installed.endorsement, None)
        }
    };
    if peer.session.acts_for || (template.is_none() && m.owning_row.is_some()) {
        return Err(Refusal::Session);
    }
    let (signed, direct, slice) = if let Some((proof, record, slice)) = receipt {
        (proof, Some(record), Some(slice))
    } else if let Some(signed) = m
        .evidence
        .as_deref()
        .and_then(SignedGesture::decode_evidence)
    {
        (signed, None, None)
    } else {
        let (signed, record, slice) =
            confirmation(peer, m, template.ok_or(Refusal::Missing)?.0).ok_or(Refusal::Binding)?;
        (signed, Some(record), Some(slice.ok_or(Refusal::Digest)?))
    };
    let lookup: Lookup<'_> = serde_json::from_str(&signed.payload).map_err(|_| Refusal::Missing)?;
    let owning_row = match &direct {
        Some(r) => r.owning_row.clone(),
        None => peer
            .reviews
            .lock()
            .map_err(|_| Refusal::Commit)?
            .get(lookup.nonce.as_ref())
            .ok_or(Refusal::Session)?
            .owning_row
            .clone(),
    };
    let reviewer = hex(&peer.id);
    let instance = hex(&m.instance);
    let position = reader
        .read(|s| Ok(s.image_positions()?.space_position))
        .map_err(|_| Refusal::Commit)?;
    let mut tx = Approval {
        direct,
        peer,
        surface,
        endorsement,
        position,
        arguments: &m.arguments,
        template: template.map(|t| t.0),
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
    let crypto = GestureCrypto {
        verified: tx.direct.as_ref().map(|_| &signed),
        principal: peer.session.session_signing_key,
    };
    if let Some((_, plan, handler, ingress)) = template {
        session.verify_template(&crypto, &mut tx, request, (plan, handler, ingress))?;
    } else if let Some(target) = target {
        session.verify_review(&crypto, &mut tx, request, target)?;
    } else {
        trusted::commit(&ReviewCrypto, &mut tx, request)?;
    }
    Ok(Some(ApprovalEvidence {
        id: crate::auth::decode_hex(&lookup.nonce).ok_or(Refusal::Missing)?,
        slice,
    }))
}

struct Approval<'a> {
    direct: Option<NonceRecord>,
    peer: &'a Peer,
    surface: &'a Surface,
    endorsement: &'a str,
    position: u64,
    arguments: &'a [u8],
    template: Option<&'a super::application::TemplateAction>,
}

impl Transaction for Approval<'_> {
    fn review(&self, nonce: &str) -> Option<NonceRecord> {
        if let Some(record) = &self.direct {
            return (record.nonce == nonce && record.claim_class == self.surface.verb)
                .then(|| record.clone());
        }
        self.peer
            .reviews
            .lock()
            .ok()?
            .get(nonce)
            .filter(|r| r.claim_class == self.surface.verb)
            .cloned()
    }
    fn current(&self, record: &NonceRecord) -> Option<ReviewState> {
        let mut positions = std::collections::BTreeMap::from([("space".into(), self.position)]);
        if let Some(current) = self.template {
            if current.inputs != self.surface.inputs {
                return None;
            }
            if let Some(user) = current.positions.user {
                positions.insert("user".into(), user);
            }
        }
        let s = self.surface;
        Some(ReviewState {
            plan_hash: s.plan.clone(),
            template_hash: s.template.clone(),
            action_node: s.action.clone(),
            positions,
            disclosed_bindings: self.template.map_or_else(
                || record.disclosed_bindings.clone(),
                |t| t.disclosed.clone(),
            ),
            inputs: s.inputs.values().cloned().collect(),
            arguments: s
                .inputs
                .values()
                .map(|v| (v.clone(), Binding::Input(v.clone())))
                .collect(),
            endorsements: [self.endorsement.to_owned()].into(),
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
        if let Some(current) = self.template {
            let Some(supplied) = commonfabric_core_abi::event_arguments(
                self.arguments,
                &commonfabric_core_kernel::LabelDictionary::new().public(),
            ) else {
                return false;
            };
            use commonfabric_core_exec::Value as Runtime;
            let Runtime::Record(args) = &*supplied.value else {
                return false;
            };
            let known = args
                .keys()
                .all(|id| current.captures.contains_key(id) || current.inputs.contains_key(id));
            let confirmed = current.inputs.iter().all(|(id, key)| {
                let value = match (args.get(id), current.input_wrappers.get(id)) {
                    (Some(arg), Some(field)) => match &*arg.value {
                        Runtime::Record(record) if record.len() == 1 => record.get(field),
                        _ => None,
                    },
                    (arg, None) => arg,
                    _ => None,
                };
                value.is_some_and(|v| matches!(&*v.value, Runtime::Text(text) if text == &action.arguments[key].as_str().into()))
            });
            return self.peer.active() && known && confirmed;
        }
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

/// A SPACE-25 proof bound to one writer transaction. The nonce used by the
/// store for atomic claim consumption stays entirely inside the writer.
pub(super) struct SpaceProof<'a> {
    envelope: commonfabric_core_protocol::interaction::Signed,
    verifier: commonfabric_core_kernel::trusted::interaction::Verifier,
    peer: &'a Peer,
    instance: [u8; 32],
    review: commonfabric_core_exec::space_instance::Review,
}

impl trusted::SessionCrypto for SpaceProof<'_> {
    fn verify_principal(&self, key: &[u8; 32], payload: &[u8], signature: &[u8]) -> bool {
        *key == self.peer.session.session_signing_key
            && payload
                == commonfabric_core_exec::space_instance::space_review_signing_bytes(&self.review)
            && signature == self.envelope.signature
            && self
                .envelope
                .verify(
                    &self.verifier,
                    &self.peer.verified.public_key,
                    self.instance,
                    super::views::plan().0,
                    None,
                )
                .is_ok()
    }
    fn decode(&self, _: &str) -> Option<trusted::Evidence> {
        None
    }
    fn disclosure_digest(&self, values: &Values) -> String {
        ReviewCrypto.disclosure_digest(values)
    }
}

impl Live {
    pub(super) fn signed_space<'a>(
        &mut self,
        peer: &'a Peer,
        message: &EventMessage,
        verb: SpaceVerbId,
        args_digest: [u8; 32],
        time: i64,
    ) -> Result<SpaceProof<'a>, commonfabric_core_exec::space_instance::AdminError> {
        use crate::protocol::ReasonClass;
        use commonfabric_core_exec::space_instance::{Review, ReviewSurface};
        use commonfabric_core_identity::{did_from_public_key, space_digest};
        use commonfabric_core_protocol::interaction::{Action, Authority, Body, Signed};
        let invalid = ReasonClass::Evidence;
        let envelope =
            Signed::decode(message.evidence.as_deref().ok_or(invalid)?).map_err(|_| invalid)?;
        let Body::Invoke(i) = &envelope.body else {
            return Err(invalid.into());
        };
        let Action::Event(e) = &i.action else {
            return Err(invalid.into());
        };
        let surface = match e.authority {
            Authority::Space(1) => ReviewSurface::Shell,
            Authority::Space(2) => ReviewSurface::Terminal,
            Authority::Space(3) => ReviewSurface::Native,
            _ => return Err(invalid.into()),
        };
        let space_id = self.core.space_id();
        if peer.session.acts_for
            || !self
                .core
                .role(peer.session.principal)
                .is_some_and(|role| role.is_owner())
            || i.client_event_id != message.client_event_id
            || i.created_at_ms as f64 != message.created_at_ms
            || e.target.handler != verb as u32
            || e.target.instance != self.instance
            || e.arguments != message.arguments
            || message.handler != e.target.handler
            || peer.session.principal != peer.verified.access_principal()
            || did_from_public_key(envelope.space.as_slice().try_into().map_err(|_| invalid)?)
                .digest()
                != space_id
        {
            return Err(invalid.into());
        }
        let (slot, anchor) = peer.verified.interaction.ok_or(invalid)?;
        let verifier = trusted::interaction::Verifier {
            slot,
            anchor,
            space_digest: space_digest(&envelope.space),
        };
        envelope
            .verify(
                &verifier,
                &peer.verified.public_key,
                self.instance,
                super::views::plan().0,
                None,
            )
            .map_err(|_| invalid)?;
        let gesture_time_ms = i.created_at_ms as i64;
        let expires = gesture_time_ms
            .checked_add(peer.verified.validity as i64)
            .ok_or(invalid)?;
        if !(gesture_time_ms..=expires).contains(&time) {
            return Err(invalid.into());
        }
        // The executor consumes this claim in the space transaction. Its key
        // carries the signed timestamp and a digest of this exact transcript.
        let payload = envelope
            .payload(anchor, None, commonfabric_core_identity::sha256)
            .map_err(|_| invalid)?;
        let mut nonce = commonfabric_core_identity::sha256(&payload);
        nonce[..8].copy_from_slice(&gesture_time_ms.to_le_bytes());
        let db = super::restore::space_writer(self.core.store().path())
            .map_err(commonfabric_core_store::binding::Error::Sqlite)?;
        db.execute(
            "INSERT OR IGNORE INTO review_nonces(nonce,space,principal,verb,expires)
             VALUES(?,?,?,?,?)",
            rusqlite::params![
                nonce,
                space_id,
                peer.session.principal.0,
                verb as u32,
                expires
            ],
        )
        .map_err(commonfabric_core_store::binding::Error::Sqlite)?;
        Ok(SpaceProof {
            envelope,
            peer,
            verifier,
            instance: self.instance,
            review: Review {
                space_id,
                verb_id: verb,
                args_digest,
                nonce,
                gesture_time_ms,
                surface,
            },
        })
    }
}

impl SpaceProof<'_> {
    pub(super) fn evidence(&self) -> commonfabric_core_exec::space_instance::ReviewEvidence {
        commonfabric_core_exec::space_instance::ReviewEvidence {
            review: self.review,
            signature: self.envelope.signature.clone(),
        }
    }
}

impl super::Directory {
    pub(crate) fn invite_target(&self, peer: &Peer, id: [u8; 32], instance: [u8; 32]) -> bool {
        peer.authenticated()
            && peer.verified.covers(&id)
            && peer.permits(SpaceVerbId::Redeem)
            && peer.verified.live(now()).is_ok()
            && self.reserved_target(id, instance, self.reserved_plan())
    }

    // SPACE-25 signs the verb and space. The omitted plan and instance must
    // be the reserved pair before routing can select an application writer.
    pub(crate) fn reserved_plan(&self) -> [u8; 32] {
        super::views::plan().0
    }

    pub(crate) fn reserved_target(&self, id: [u8; 32], instance: [u8; 32], plan: [u8; 32]) -> bool {
        plan == self.reserved_plan()
            && matches!(super::create::read_registration(&self.shared.root,id),
            Ok(super::create::Registration::Active{instance:registered,..}) if registered==instance)
    }
}
