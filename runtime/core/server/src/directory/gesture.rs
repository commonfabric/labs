//! Trusted shell actions for installed templates and deployment surfaces.
//! Reviews are session-local and die with the signing connection.

use super::{Peer, SpaceId, create::Live};
use crate::{
    auth::{did, hex},
    lifecycle::now,
    plans::ReviewCrypto,
    protocol::EventMessage,
};
use commonfabric_core_abi::space::{Nonce, Review, TemplateReview};
use commonfabric_core_exec::{
    cfc::{GivenCommand, ReviewTarget},
    space_instance::SpaceVerbId,
};
use commonfabric_core_ir::plan::{ExecutablePlan, HandlerId, PlanHash, VerbId, ViewId};
use commonfabric_core_kernel::{
    CommandCapture,
    trusted::{
        self, Action, Binding, NonceRecord, Refusal, ReviewState, SignedGesture, Transaction,
        Values,
    },
};
use serde::Deserialize;
use std::collections::BTreeSet;

/// The kind of program that checks a press, as the origin of its command.
const COMMAND_KERNEL: &str = "commonfabric-server";

#[derive(Clone, Copy, Default, Deserialize, Eq, Ord, PartialEq, PartialOrd)]
#[serde(rename_all = "lowercase")]
pub enum SurfaceKind {
    #[default]
    Verb,
    Template,
}

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Surface {
    pub plan: String,
    #[serde(default)]
    pub kind: SurfaceKind,
    pub verb: u32,
    pub template: String,
    pub action: String,
    pub purpose: String,
    /// Text holes in field order. Each field must match the signed input.
    pub inputs: std::collections::BTreeMap<u32, String>,
}

impl Surface {
    pub fn matches_export(&self, plan: PlanHash, verb: VerbId) -> bool {
        self.kind == SurfaceKind::Verb && self.verb == verb.0 && self.plan == hex(&plan.0)
    }
}

/// Handler and verb numbers belong to independent namespaces.
pub(super) struct ReviewNonce {
    kind: SurfaceKind,
    record: NonceRecord,
}

impl ReviewNonce {
    fn claim(&self, kind: SurfaceKind, id: u32) -> Option<&NonceRecord> {
        (self.kind == kind && self.record.claim_class == id).then_some(&self.record)
    }
}

/// A binding admitted by the deployment policy at review or commit (CLIENT-70).
/// A decision on a Home proposal also names the view that shows it.
pub(super) struct EndorsedSurface(Surface, pub(super) Option<u32>);

#[test]
fn exported_review_ignores_a_colliding_handler_number() {
    let mut plan = crate::exec_core::fixture::fixture();
    let mut handler = plan.handlers.values().next().unwrap().clone();
    handler.exported_verb = Some(VerbId(9));
    plan.handlers.insert(HandlerId(7), handler.clone());
    handler.exported_verb = Some(VerbId(7));
    plan.handlers.insert(HandlerId(8), handler);
    let hash = PlanHash([1; 32]);
    let policy = super::CreationPolicy {
        reviewed_actions: vec![Surface {
            plan: hex(&hash.0),
            kind: SurfaceKind::Verb,
            verb: 7,
            template: hex(&[2; 32]),
            action: "confirm".into(),
            purpose: "save".into(),
            inputs: Default::default(),
        }],
        ..Default::default()
    };
    assert!(!policy.requires_review(hash, &plan, HandlerId(7)));
    assert!(policy.requires_review(hash, &plan, HandlerId(8)));
}

#[test]
fn commit_requires_the_nonce_to_match_the_endorsement_kind() -> crate::HostResult<()> {
    use SurfaceKind::{Template, Verb};
    use commonfabric_core_identity::SigningKey;
    use trusted::SessionCrypto;

    let host =
        crate::lifecycle::Deployment::new(SigningKey::from_seed(&[1; 32]), Default::default())?;
    let (_lease, peer, _output) = super::routing::tests::connect(&host);
    let mut surface = Surface {
        plan: hex(&[1; 32]),
        kind: Verb,
        verb: 7,
        template: hex(&[2; 32]),
        action: "0".into(),
        purpose: "save".into(),
        inputs: Default::default(),
    };
    let record = NonceRecord {
        session: hex(&peer.id),
        principal_key: peer.session.session_signing_key,
        claim_class: surface.verb,
        nonce: hex(&[3; 32]),
        issued_at: 1,
        expires_at: 2,
        instance: hex(&[4; 32]),
        owning_row: hex(&[4; 32]),
        plan_hash: surface.plan.clone(),
        template_hash: surface.template.clone(),
        action_node: surface.action.clone(),
        positions: [("space".into(), 1)].into(),
        disclosed_bindings: Default::default(),
    };
    let payload = serde_json::json!({
        "plan_hash": record.plan_hash, "template_hash": record.template_hash,
        "action_node": record.action_node, "instance": record.instance,
        "owning_row": record.owning_row, "positions": record.positions,
        "disclosed_digest": ReviewCrypto.disclosure_digest(&record.disclosed_bindings),
        "user_inputs": {}, "nonce": record.nonce, "gesture_time": record.issued_at,
    })
    .to_string();
    let key = SigningKey::from_seed(&[2; 32]);
    let signature = key
        .try_sign(&SignedGesture::to_be_signed(&payload))?
        .to_vec();
    let signed = SignedGesture {
        payload,
        key: key.public_key().to_vec(),
        signature,
    };
    let template = super::application::TemplateAction {
        contract: commonfabric_core_ir::plan::UiContract {
            action: "Confirm".into(),
            trusted_pattern: "Review".into(),
            required_event_integrity: vec!["Review".into()],
        },
        words: None,
        disclosed: Default::default(),
        bindings: Default::default(),
        inputs: Default::default(),
        fractions: Default::default(),
        input_wrappers: Default::default(),
        captures: Default::default(),
        positions: Default::default(),
    };
    for kind in [Verb, Template] {
        peer.reviews.lock().unwrap().insert(
            record.nonce.clone(),
            ReviewNonce {
                kind,
                record: record.clone(),
            },
        );
        for commit_kind in [Verb, Template] {
            surface.kind = commit_kind;
            let mut tx = Approval {
                direct: None,
                peer: &peer,
                surface: &surface,
                position: 1,
                arguments: &[0; 4],
                template: (commit_kind == Template).then_some(&template),
            };
            let request = trusted::Request {
                session: &record.session,
                key: &record.principal_key,
                instance: &record.instance,
                owning_row: &record.owning_row,
                action_node: &surface.action,
                now: record.issued_at,
                gesture: Some(&signed),
                presence: None,
            };
            let expected = if kind == commit_kind {
                Ok(())
            } else {
                Err(Refusal::Session)
            };
            assert_eq!(trusted::commit(&ReviewCrypto, &mut tx, request), expected);
        }
    }
    Ok(())
}

impl super::CreationPolicy {
    /// Both wire identities of an exported handler share its deployment policy.
    pub(super) fn requires_review(
        &self,
        hash: PlanHash,
        plan: &ExecutablePlan,
        handler: HandlerId,
    ) -> bool {
        plan.interface.reviewed_writers.contains(&handler)
            || plan
                .handlers
                .get(&handler)
                .and_then(|h| h.exported_verb)
                .is_some_and(|verb| self.reviews(hash, verb))
    }

    /// Whether an exported verb needs a gesture for a deployment surface.
    pub(super) fn reviews(&self, plan: PlanHash, verb: VerbId) -> bool {
        self.surface(plan, verb.0, None).is_some()
    }

    /// Whether a setting names plans by their hashes.
    pub(crate) fn names_plans(&self) -> bool {
        self.require_plan_endorsement || !self.reviewed_actions.is_empty()
    }

    /// The exported verbs for which the deployment configured a surface. The
    /// decisions on agent proposals, which `reviews` includes, are not in it.
    pub(super) fn reviewed_verbs(&self) -> BTreeSet<(PlanHash, VerbId)> {
        let verbs = self.reviewed_actions.iter();
        let verbs = verbs.filter(|surface| surface.kind == SurfaceKind::Verb);
        verbs
            .filter_map(|surface| {
                let plan = crate::auth::decode_hex(&surface.plan)?;
                Some((PlanHash(plan), VerbId(surface.verb)))
            })
            .collect()
    }

    /// Applies the same policy at challenge and commit. A configured binding
    /// always constrains its inputs. Otherwise a verified template can declare
    /// its own action unless `require_plan_endorsement` is set, in which case
    /// the deployment must list the plan hash.
    pub(super) fn surface(
        &self,
        plan: PlanHash,
        verb: u32,
        binding: Option<(&TemplateReview, &super::application::TemplateAction)>,
    ) -> Option<EndorsedSurface> {
        if binding.is_none()
            && let Some(release) = self.supplied.proposals(plan)
            && let Some(decision) = release.decisions.iter().find(|s| s.verb == verb)
        {
            return Some(EndorsedSurface(decision.clone(), release.view));
        }
        let configured = self.reviewed_actions.iter().find(|s| match binding {
            None => s.matches_export(plan, VerbId(verb)),
            Some((a, _)) => {
                s.kind == SurfaceKind::Template
                    && s.verb == verb
                    && s.plan == hex(&plan.0)
                    && s.template == hex(&a.template_hash)
                    && s.action == a.action_node.to_string()
            }
        });
        if let Some(surface) = configured {
            if binding.is_some_and(|(_, state)| state.inputs != surface.inputs) {
                return None;
            }
            return Some(EndorsedSurface(surface.clone(), None));
        }
        // A bare exported verb always needs an explicit deployment surface.
        let (action, state) = binding?;
        let plan = hex(&plan.0);
        if self.require_plan_endorsement && !self.endorsed_plans.contains(&plan) {
            return None;
        }
        let surface = Surface {
            plan,
            kind: SurfaceKind::Template,
            verb,
            template: hex(&action.template_hash),
            action: action.action_node.to_string(),
            purpose: format!(
                "{} ({})",
                state.contract.action, state.contract.trusted_pattern
            ),
            inputs: state.inputs.clone(),
        };
        Some(EndorsedSurface(surface, None))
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
            || (action.is_some() && !installed.plan.interface.reviewed_writers.contains(&handler))
            || (action.is_none() && installed.plan.template_actions(handler).next().is_some())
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
                .0;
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
            surface = settings.surface(installed.hash, m.verb_id, None)?.0;
        }
        if action.is_none()
            && let Some((row, contract)) =
                self.named_review_target(peer, instance, &installed, handler)?
        {
            if surface.action != contract.action
                || surface.template != ReviewTarget::template_hash(handler, &contract)
            {
                return None;
            }
            owning_row = *row.id.as_bytes();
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
        reviews.retain(|_, r| r.record.expires_at >= issued_at);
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
        reviews.insert(
            record.nonce.clone(),
            ReviewNonce {
                kind: surface.kind,
                record,
            },
        );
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
pub(super) fn rendered(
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
    let render = auth
        .renders
        .lock()
        .ok()?
        .resolve(message, &review, now(), auth.validity)?;
    Some((review, render))
}

/// Returns only a slice matching both signed digests, including the labels
/// and provenance that distinguish otherwise identical displayed values.
/// A decision on a Home proposal has no template and discloses no binding.
fn signed_slice(
    review: &trusted::interaction::Review,
    plan: [u8; 32],
    current: Option<&super::application::TemplateAction>,
) -> Option<Vec<u8>> {
    use commonfabric_core_identity::sha256;
    use trusted::interaction::{Binding, discloses_digest, snapshot_bytes};
    let disclosed = current
        .into_iter()
        .flat_map(|current| current.disclosed.iter().map(move |shown| (current, shown)))
        .map(|(current, (name, value))| {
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

/// Until when a press can commit (CLIENT-68), if it names a delivery. The next
/// delivery can have set an end since the press was admitted.
pub(super) fn deadline(peer: &Peer, message: &EventMessage) -> Option<u64> {
    peer.verified.render_deadline(message)?;
    Some(rendered(peer, message).map_or(0, |(_, render)| render.until))
}

/// Whether the state at the delivery that a refused press names is rebuilt for
/// the record. A page can stand for hours, and history is walked back to its
/// delivery on the space's own turn (CLIENT-68).
pub(super) fn recent(peer: &Peer, message: &EventMessage) -> bool {
    rendered(peer, message)
        .is_some_and(|(_, render)| render.is_recent(now(), peer.verified.validity))
}

pub(super) fn original_slice(
    peer: &Peer,
    message: &EventMessage,
    action: &super::application::TemplateAction,
) -> Option<Vec<u8>> {
    let (review, _) = rendered(peer, message)?;
    signed_slice(&review, message.plan?, Some(action))
}

/// Reads the evidence signed with the event. `shown` names the view it must
/// come from when no template contains the action.
fn confirmation(
    peer: &Peer,
    message: &EventMessage,
    current: Option<&super::application::TemplateAction>,
    shown: Option<u32>,
) -> Option<(SignedGesture, NonceRecord, Option<Vec<u8>>)> {
    use commonfabric_core_identity::sha256;
    use trusted::interaction::{Binding, discloses_digest};
    let (review, render) = rendered(peer, message)?;
    if shown.is_some_and(|view| view != render.view) {
        return None;
    }
    let proof = SignedGesture {
        payload: std::str::from_utf8(crate::lifecycle::interaction::gesture_payload(
            message, &review,
        )?)
        .ok()?
        .to_owned(),
        key: peer.verified.public_key.as_deref()?.to_vec(),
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
        expires_at: render.until,
        instance: hex(&review.instance_handle),
        owning_row: hex(&review.row_handle),
        plan_hash: hex(&plan),
        template_hash: hex(&review.template_hash),
        action_node: review.action_node.to_string(),
        positions,
        disclosed_bindings: current.map(|c| c.disclosed.clone()).unwrap_or_default(),
    };
    Some((proof, record, slice))
}

/// Resolves signed delivery handles or a legacy challenge.
pub(super) fn challenge(
    peer: &Peer,
    message: &EventMessage,
) -> Option<(TemplateReview, Option<ViewId>)> {
    if let Some((r, render)) = rendered(peer, message) {
        return Some((
            TemplateReview {
                owning_row: r.row_handle.as_slice().try_into().ok()?,
                template_hash: r.template_hash,
                action_node: r.action_node,
                positions: render.positions,
            },
            Some(ViewId(render.view)),
        ));
    }
    let payload = SignedGesture::evidence_payload(message.evidence.as_deref()?)?;
    let lookup: Lookup<'_> = serde_json::from_slice(&payload).ok()?;
    let records = peer.reviews.lock().ok()?;
    let r = records
        .get(lookup.nonce.as_ref())?
        .claim(SurfaceKind::Template, message.handler)?;
    if r.instance != hex(&message.instance)
        || r.owning_row != hex(message.owning_row.as_deref().unwrap_or(&message.instance))
        || r.expires_at < now()
    {
        return None;
    }
    Some((
        TemplateReview {
            owning_row: crate::auth::decode_hex(&r.owning_row)?,
            template_hash: crate::auth::decode_hex(&r.template_hash)?,
            action_node: r.action_node.parse().ok()?,
            positions: crate::protocol::Positions {
                space: *r.positions.get("space")?,
                user: r.positions.get("user").copied(),
            },
        },
        None,
    ))
}

/// Authenticates only the gesture carried inside the verified invocation.
/// Independent challenges retain their own signatures.
struct GestureCrypto<'a> {
    verified: Option<&'a SignedGesture>,
    principal: [u8; 32],
}

impl trusted::SessionCrypto for GestureCrypto<'_> {
    fn verify_principal(
        &self,
        key: &[u8; 32],
        public_key: &[u8],
        bytes: &[u8],
        signature: &[u8],
    ) -> bool {
        if let Some(proof) = self.verified
            && bytes == SignedGesture::to_be_signed(&proof.payload)
        {
            return *key == self.principal && signature == proof.signature;
        }
        ReviewCrypto.verify_principal(key, public_key, bytes, signature)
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

/// A press on a control of a template, and the event that carries it.
#[derive(Clone, Copy)]
pub(super) struct TemplatePress<'a> {
    pub state: &'a super::application::TemplateAction,
    pub binding: &'a TemplateReview,
    pub plan: PlanHash,
    pub handler: HandlerId,
    pub space: SpaceId,
    pub ingress: u64,
}

pub(super) fn verify_gesture(
    reader: &mut commonfabric_core_store::binding::Reader,
    peer: &Peer,
    m: &EventMessage,
    surface: Option<&EndorsedSurface>,
    session: &mut commonfabric_core_exec::cfc::Session,
    target: Option<ReviewTarget>,
    template: Option<TemplatePress<'_>>,
) -> Result<Option<ApprovalEvidence>, Refusal> {
    if m.evidence.is_none() && surface.is_none() && target.is_none() {
        return Ok(None);
    }
    let EndorsedSurface(surface, view) = surface.ok_or(Refusal::Endorsement)?;
    if peer.session.acts_for || (template.is_none() && m.owning_row.is_some()) {
        return Err(Refusal::Session);
    }
    let (signed, direct, slice) = if let Some(signed) = m
        .evidence
        .as_deref()
        .and_then(SignedGesture::decode_evidence)
    {
        (signed, None, None)
    } else {
        let shown = match template {
            Some(_) => None,
            None => Some(view.ok_or(Refusal::Missing)?),
        };
        let (signed, record, slice) =
            confirmation(peer, m, template.map(|t| t.state), shown).ok_or(Refusal::Binding)?;
        (
            signed,
            Some(ReviewNonce {
                kind: surface.kind,
                record,
            }),
            Some(slice.ok_or(Refusal::Digest)?),
        )
    };
    let lookup: Lookup<'_> = serde_json::from_str(&signed.payload).map_err(|_| Refusal::Missing)?;
    let owning_row = match &direct {
        Some(r) => r.record.owning_row.clone(),
        None => peer
            .reviews
            .lock()
            .map_err(|_| Refusal::Commit)?
            .get(lookup.nonce.as_ref())
            .and_then(|r| r.claim(surface.kind, surface.verb))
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
        position,
        arguments: &m.arguments,
        template: template.map(|t| t.state),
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
    if let Some(press) = template {
        session.verify_template(
            &crypto,
            &mut tx,
            request,
            commonfabric_core_exec::cfc::TemplateTarget {
                plan: press.plan,
                handler: press.handler,
                ingress: press.ingress,
                instance: m
                    .instance
                    .as_slice()
                    .try_into()
                    .map_err(|_| Refusal::Target)?,
                template: press.binding.template_hash,
                node: press.binding.action_node,
                owner: press.binding.owning_row,
                contract: press.state.contract.clone(),
            },
            target,
        )?;
    } else if let Some(target) = target {
        session.verify_review(&ReviewCrypto, &mut tx, request, target)?;
    } else {
        trusted::commit(&crypto, &mut tx, request)?;
    }
    let id = crate::auth::decode_hex(&lookup.nonce).ok_or(Refusal::Missing)?;
    // Only a confirmation has a slice: it proves that this session received the
    // page with the texts. A review that the server's challenge starts proves
    // no such thing, so it gives no command (LABEL-129).
    if let (Some(_), Some(press)) = (&slice, template) {
        let state = press.state;
        let evidence: trusted::Evidence =
            serde_json::from_str(&signed.payload).map_err(|_| Refusal::Missing)?;
        // What the person typed, what the control disclosed, and its whole text.
        let texts = evidence
            .user_inputs
            .into_values()
            .chain(state.disclosed.values().cloned())
            .chain(state.words.clone());
        let capture = CommandCapture {
            kernel_name: COMMAND_KERNEL.into(),
            subject: did(&peer.session.principal.0),
            surface: serde_json::json!([
                state.contract.trusted_pattern,
                state.contract.action,
                hex(&press.plan.0),
                hex(&press.binding.template_hash),
                press.binding.action_node,
            ])
            .to_string(),
            event_id: super::routing::press_id(press.space, press.ingress),
            value_digest: [0; 32],
        };
        session.give_command(GivenCommand::new(&capture, texts));
    }
    Ok(Some(ApprovalEvidence { id, slice }))
}

struct Approval<'a> {
    direct: Option<ReviewNonce>,
    peer: &'a Peer,
    surface: &'a Surface,
    position: u64,
    arguments: &'a [u8],
    template: Option<&'a super::application::TemplateAction>,
}

impl Transaction for Approval<'_> {
    fn review(&self, nonce: &str) -> Option<NonceRecord> {
        let claim = |r: &ReviewNonce| r.claim(self.surface.kind, self.surface.verb).cloned();
        if let Some(direct) = &self.direct {
            return claim(direct).filter(|record| record.nonce == nonce);
        }
        self.peer.reviews.lock().ok()?.get(nonce).and_then(claim)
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
        let mut inputs = s.inputs.clone();
        if let Some(template) = self.template
            && !template.fractions.is_empty()
        {
            // A keyboard press supplies no place. The signed keys must agree
            // exactly with the fields present in the invocation.
            let supplied = commonfabric_core_abi::event_arguments(
                self.arguments,
                &commonfabric_core_kernel::LabelDictionary::new().public(),
            )?;
            let commonfabric_core_exec::Value::Record(args) = &*supplied.value else {
                return None;
            };
            inputs.retain(|id, _| !template.fractions.contains(id) || args.contains_key(id));
        }
        Some(ReviewState {
            plan_hash: s.plan.clone(),
            template_hash: s.template.clone(),
            action_node: s.action.clone(),
            positions,
            disclosed_bindings: self.template.map_or_else(
                || record.disclosed_bindings.clone(),
                |t| t.disclosed.clone(),
            ),
            inputs: inputs.values().cloned().collect(),
            arguments: inputs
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
            // The control need not show each value that it sends. The person
            // chose the action with the values that their page had.
            let unchanged = current.captures.iter().all(|(id, value)| {
                args.get(id)
                    .is_some_and(|sent| sent.value.same_key(&value.value))
            });
            let confirmed = current.inputs.iter().all(|(id, key)| {
                if current.fractions.contains(id) {
                    let signed = action.arguments.get(key);
                    let Some(arg) = args.get(id) else {
                        return signed.is_none();
                    };
                    let Runtime::Number(n) = &*arg.value else {
                        return false;
                    };
                    let value = f64::from_bits(n.bits());
                    // The browser clamps at positive zero. Both zeros have
                    // the same decimal spelling but distinct argument bits.
                    return !value.is_sign_negative() && value <= 1.0
                        && signed.is_some_and(|s| commonfabric_core_exec::cfc::review_number(value).as_ref() == Some(s));
                }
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
            return self.peer.active() && known && unchanged && confirmed;
        }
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
    fn verify_principal(
        &self,
        key: &[u8; 32],
        _public_key: &[u8],
        payload: &[u8],
        signature: &[u8],
    ) -> bool {
        *key == self.peer.session.session_signing_key
            && payload
                == commonfabric_core_identity::cose::to_be_signed(
                    &commonfabric_core_exec::space_instance::space_review_signing_bytes(
                        &self.review,
                    ),
                )
            && signature == self.envelope.signature
            && self.peer.verified.public_key.as_deref().is_some_and(|key| {
                self.envelope
                    .verify(
                        &self.verifier,
                        key,
                        self.instance,
                        super::views::plan().0,
                        None,
                    )
                    .is_ok()
            })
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
                peer.verified.public_key.as_deref().ok_or(invalid)?,
                self.instance,
                super::views::plan().0,
                None,
            )
            .map_err(|_| invalid)?;
        let gesture_time_ms = i.created_at_ms as i64;
        let expires = gesture_time_ms
            .checked_add(peer.verified.validity as i64)
            .ok_or(invalid)?;
        // The device signed the time of the gesture. This bounds how old that
        // may be, and admission how far ahead it may lie (CALL-6).
        if time > expires {
            return Err(invalid.into());
        }
        // The executor consumes this claim in the space transaction. Its key
        // is the digest of this exact transcript.
        let payload = envelope
            .payload(anchor, None, commonfabric_core_identity::sha256)
            .map_err(|_| invalid)?;
        let nonce = commonfabric_core_identity::sha256(&payload);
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
            // A session with no key gives an empty one, which no
            // signature verifies with.
            key: self
                .peer
                .verified
                .public_key
                .as_deref()
                .map(|key| key.to_vec())
                .unwrap_or_default(),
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
        if plan != self.reserved_plan() {
            return false;
        }
        let Ok(_permit) = self.shared.admit_local(id) else {
            return false;
        };
        matches!(
            super::create::read_registration(&self.shared.space_root(id), id),
            Ok(super::create::Registration::Active{instance:registered,..}) if registered==instance
        )
    }
}
