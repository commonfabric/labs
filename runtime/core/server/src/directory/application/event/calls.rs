//! Calls from an instance in one space to a verb of an instance in another.
//!
//! The commit that makes a call records it. The called space then runs it as
//! an event of its own, and a second batch in the calling space records the
//! outcome (XSPACE-9, XSPACE-10). [`crate::directory::calls`] takes these
//! steps and holds the turn of one space at a time.
mod creation;
pub(in crate::directory::application) use creation::NewSpaces;
use creation::Root;

use super::*;
use crate::{
    directory::{
        application::{Controls, bindings},
        create::Shared,
        engine::{BrowserFrames, Engine},
        restore::Journal,
        routing::{RuleCause, RuleWriter},
        views::members_label,
    },
    exec_core::{
        Retry,
        answers::{Asked, Pending},
    },
    interconnect::GateRefusal,
    lifecycle::chain::SessionLimits,
    persistence,
};
use commonfabric_core_compiler::PlanLock;
use commonfabric_core_exec::{
    Reference, RowKey, World,
    across::{
        page::{Inputs, Page, page},
        receiver::{Source, receivers},
    },
    client::views::Field,
    members::member_argument,
    runtime::{Observations, Run},
    space_instance::{Busy, QueueSlot},
};
use commonfabric_core_ir::bundle::content_hash;
use commonfabric_core_kernel::{Label, LabelDictionary, LedBy, TimedLabel, join_confidentiality};
use commonfabric_core_store::{
    calls::{self as table, Cause},
    events::AdmissionConfig,
    instances::ExternalInstance,
    log::{LoggedSignature, RemoteBasisEntry},
    schema::Value as Stored,
    space::Provenance,
};
use commonfabric_core_verify::{PlanRejection, upgrade::Arguments};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeSet,
    sync::{Arc, Mutex, Weak},
};

/// The calls this space made that have no outcome yet.
#[derive(Default)]
pub(in crate::directory) struct Calls {
    /// The spaces that a recorded call waits for, and who made it.
    pub routes: BTreeSet<(SpaceId, PrincipalId)>,
    /// Connection state indexed by the first sequence of each event.
    waiting: BTreeMap<u64, Waiting>,
}

#[derive(Default)]
struct Waiting {
    /// Retries wait for answers without replacing the original session.
    origin: Weak<Peer>,

    /// Only the original sender can recover the answer after a disconnect.
    recovery: Option<Pending>,

    callers: Vec<Caller>,
}

/// Only the connection needs the event and live edits. A stalled destination
/// cannot keep them alive after a disconnect. Recovery has its own limits.
#[derive(Default)]
pub(in crate::directory) struct SentCalls {
    next: u64,
    sent: BTreeMap<u64, (EventMessage, Option<Edits>)>,
}

impl Peer {
    /// A rule can still hold the peer after the connection ends. Release live
    /// edits on departure even in that case. A late caller checks the same
    /// cancellation under this lock.
    pub(in crate::directory) fn end_calls(&self) {
        self.closed.cancel();
        self.sent_calls.lock().expect("sent calls").sent.clear();
    }
}

struct Caller {
    peer: Weak<Peer>,
    number: u64,
    opened: bool,
    not_kept: Vec<NotKept>,
}

impl Caller {
    fn new(
        peer: &Arc<Peer>,
        message: &EventMessage,
        edits: Option<Edits>,
        opened: bool,
        not_kept: Vec<NotKept>,
    ) -> Option<Self> {
        let mut calls = peer.sent_calls.lock().expect("sent calls");
        if peer.closed.is_cancelled() {
            return None;
        }
        let number = calls.next;
        calls.next += 1;
        calls.sent.insert(number, (message.clone(), edits));
        Some(Self {
            peer: Arc::downgrade(peer),
            number,
            opened,
            not_kept,
        })
    }

    fn connected(&self) -> bool {
        self.peer
            .upgrade()
            .is_some_and(|peer| !peer.closed.is_cancelled())
    }

    fn take(&mut self) -> Option<(Arc<Peer>, EventMessage, Option<Edits>)> {
        let peer = std::mem::take(&mut self.peer).upgrade()?;
        let (message, edits) = peer
            .sent_calls
            .lock()
            .expect("sent calls")
            .sent
            .remove(&self.number)?;
        Some((peer, message, edits))
    }
}

impl Drop for Caller {
    fn drop(&mut self) {
        self.take();
    }
}

/// Session edits wait for all direct calls to commit. Controls belong to
/// the open page. Occurrence fields belong to the connection and survive
/// closing the page.
pub(super) struct Edits {
    /// The state of a page with a window of its own. The engine of the space
    /// keeps that of any other page.
    mounted: Option<Weak<Mutex<bindings::Mounted>>>,
    /// The page holds these controls while the calls wait so the person can
    /// change them before the last answer arrives.
    values: Controls,
    /// Whether the engine holds them. It has no state for a nested pattern.
    held: bool,
    /// What the run leaves in the tab (CLIENT-54).
    returned: Option<Kept>,
    plan: PlanHash,
    /// What the event leaves in the session besides the fields of the page.
    session: Arc<Mutex<super::super::SessionValues>>,
    /// The called instances of this space that they belong to.
    others: Vec<SpaceId>,
}

impl Edits {
    /// Takes the changes that the run of `event` left in `ui`.
    pub(super) fn new(
        ui: Option<&bindings::Ui>,
        mounted: Option<bindings::State>,
        (instance, plan): (SpaceId, PlanHash),
        event: &EventMessage,
        results: Vec<client::SessionResult>,
        session: super::super::SessionValues,
    ) -> Self {
        let others = session.fields.keys().map(|mount| mount.1);
        let others = others.chain(session.lists.iter().map(|(mount, _)| mount.1));
        let others: BTreeSet<_> = others.filter(|other| *other != instance).collect();
        let returned = (!results.is_empty()).then(|| Kept::new(event, (instance, plan), results));
        Self {
            mounted: mounted.as_ref().map(Arc::downgrade),
            values: ui.map(|ui| ui.edits.take()).unwrap_or_default(),
            held: false,
            returned,
            plan,
            session: Arc::new(Mutex::new(session)),
            others: others.into_iter().collect(),
        }
    }

    fn is_empty(&self) -> bool {
        self.values.is_empty()
            && self.returned.is_none()
            && self.session.lock().expect("waiting values").is_empty()
    }

    /// Leaves the values in the page of `peer` until `call` has an outcome.
    fn wait(&mut self, engine: Option<&mut Engine>, peer: &Peer, instance: [u8; 32], call: u64) {
        let values = std::mem::take(&mut self.values);
        if let Some(mounted) = &self.mounted {
            if let Some(mounted) = mounted.upgrade() {
                let mut mount = mounted.lock().expect("live controls");
                mount.waiting.add(call, values);
            }
        } else if let Some(engine) = engine {
            self.held = engine.await_call(peer, (instance, self.plan), call, &values);
        }
    }

    /// Dropping the page cancels its controls. Occurrence fields belong to
    /// the connection and survive until the person closes it.
    fn resume(
        mut self,
        engine: Option<&mut Engine>,
        peer: &Peer,
        instance: [u8; 32],
        call: u64,
    ) -> Option<Self> {
        let values = if let Some(mounted) = &self.mounted {
            mounted
                .upgrade()
                .and_then(|state| state.lock().expect("live controls").waiting.take(call))
        } else if self.held {
            engine.and_then(|engine| engine.awaited(peer, (instance, self.plan), call))
        } else {
            Some(Controls::default())
        };
        if let Some(values) = &values {
            let mut session = self.session.lock().expect("waiting values");
            let own = session.fields.iter_mut();
            for (_, fields) in own.filter(|(mount, _)| mount.1 == instance) {
                fields.retain(|field, _| values.contains_key(field));
            }
        } else {
            self.returned = None;
        }
        self.values = values.unwrap_or_default();
        (!self.is_empty()).then_some(self)
    }
}

/// The session whose event made a call, and the changes that take effect with
/// the outcome.
struct Author {
    peer: Arc<Peer>,
    message: EventMessage,
    edits: Edits,
}

/// A checked call that an event makes into another space.
#[derive(PartialEq)]
pub(in crate::directory::application) struct Outgoing {
    plan: PlanHash,
    to: ExternalInstance,
    creation: Option<Creation>,
    interface: InterfaceId,
    verb: VerbId,
    fields: BTreeMap<u32, Argument>,
    label: Label,
}

/// The first delivery to a new space carries the signed CREATE and the
/// linked plan of its root. A retry uses these same bytes (SPACE-7).
#[derive(PartialEq, Serialize, Deserialize)]
struct Creation {
    #[serde(with = "serde_bytes")]
    request: Vec<u8>,
    root: [u8; 32],
}

/// The call whose outcome a batch records.
pub(in crate::directory::application) struct Settled {
    pub first: u64,
    pub sequence: u64,
    pub answer: Vec<u8>,
    pub signed: Option<SignedBy>,
    /// Whether the outcome leaves open if the called verb ran.
    pub unknown: bool,
}

/// The address of each distinct instance handle in a packed value.
/// A delivery can outlive the caller's bindings.
type Addresses = BTreeMap<[u8; 32], (SpaceId, [u8; 32])>;

/// A field of a call's argument, with the label of each value in it.
#[derive(PartialEq, Serialize, Deserialize)]
struct Argument {
    wrapped: bool,
    value: Option<Stored>,
    labels: Vec<Label>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    instances: Addresses,
}

/// A missing description of the session grants no access. A deployment
/// drains calls before changing the stored form (XSPACE-70).
#[derive(Default, Serialize, Deserialize)]
enum CallScope {
    #[default]
    Unknown,
    Person,
    Session(SpaceId),
}

impl CallScope {
    fn name(&self) -> Option<SpaceId> {
        match self {
            Self::Session(name) => Some(*name),
            _ => None,
        }
    }

    fn needs_session(&self) -> bool {
        !matches!(self, Self::Person)
    }
}

/// Everything that delivering a call and recording its outcome need once the
/// session that made it can be gone.
#[derive(Serialize, Deserialize)]
pub(super) struct Call {
    /// The generation of the calling space when it recorded the call.
    generation: u64,
    #[serde(with = "serde_bytes")]
    principal: [u8; 32],
    /// The identifier of the session's key, which the called handler can read.
    session_key: Option<String>,
    /// The name of the limits stored beside this call (XSPACE-70).
    #[serde(default)]
    scope: CallScope,
    /// Only a direct invocation leaves its own outcome to the last answer.
    #[serde(default)]
    committed: bool,
    /// Who signed for the person, as the commits of the call record it.
    provenance: Option<Provenance>,
    /// Who the called space records as the creator of an instance, if that is
    /// not the person.
    delegate: Option<PrincipalId>,

    // The event that made the call, as the log records it with the outcome.
    caller: [u8; 32],
    handler: u32,
    owning_row: Option<[u8; 32]>,
    #[serde(with = "serde_bytes")]
    event: Vec<u8>,
    created_at_ms: i64,
    /// What the clock showed when the event was admitted.
    admitted_at_ms: i64,
    #[serde(with = "serde_bytes")]
    plan: [u8; 32],
    arguments: Vec<LoggedArgument>,
    #[serde(with = "serde_bytes")]
    seed: [u8; 32],
    #[serde(with = "serde_bytes")]
    signer: Option<Vec<u8>>,
    signature: Option<LoggedSignature>,
    basis: Vec<RemoteBasisEntry>,
    /// The receipt to record if the called space commits.
    #[serde(with = "serde_bytes")]
    receipt: Vec<u8>,
    /// What the person confirmed, if the event needed a reviewed press.
    #[serde(default)]
    evidence: Option<Vec<u8>>,
    /// The review that the event used. It is consumed if the call commits.
    #[serde(default)]
    review: Option<[u8; 32]>,

    // The verb to call, in terms of the caller's own contract.
    #[serde(with = "serde_bytes")]
    instance: [u8; 32],
    #[serde(default, skip_serializing_if = "Option::is_none")]
    creation: Option<Creation>,
    interface: u32,
    verb: u32,
    fields: BTreeMap<u32, Argument>,
    label: Label,
    /// Older records were always direct calls from the event's own plan.
    #[serde(default)]
    source_plan: Option<[u8; 32]>,
    #[serde(default)]
    depth: u32,
}

/// The records of a single handler, encoded before taking the writer.
pub(in crate::directory::application) struct Dispatch {
    principal: PrincipalId,
    target: [u8; 32],
    event: Vec<u8>,
    records: Vec<(SpaceId, Vec<u8>)>,
    pub(super) waits: bool,
    review: Option<[u8; 32]>,
    limits: Option<Arc<SessionLimits>>,
}

/// The routes and first sequence assigned to one event by the writer.
pub(in crate::directory::application) struct Sent {
    first: u64,
    routes: BTreeSet<(SpaceId, PrincipalId)>,
}

impl Dispatch {
    /// A caller commits the records in handler order with its own writes.
    pub(in crate::directory::application) fn commit(
        &self,
        writer: &binding::Writer<'_>,
    ) -> binding::Result<Sent> {
        let cause = Cause {
            principal: self.principal,
            target: &self.target,
            event: &self.event,
        };
        let limits = self
            .limits
            .as_ref()
            .map(|limits| (&limits.name, limits.bytes.as_slice()));
        let mut first = None;
        for (ordinal, (space, bytes)) in self.records.iter().enumerate() {
            let ordinal = ordinal as u64;
            let sequence = table::insert(
                writer,
                cause,
                ordinal,
                space,
                bytes,
                self.review.as_ref(),
                limits,
            )?;
            if sequence != *first.get_or_insert(sequence) + ordinal {
                return Err(binding::Error::Format("Nonconsecutive calls"));
            }
        }
        Ok(Sent {
            first: first.ok_or(binding::Error::Format("Empty call dispatch"))?,
            routes: self
                .records
                .iter()
                .map(|(space, _)| (*space, self.principal))
                .collect(),
        })
    }
}

/// A recorded call on its way to the space it names.
pub(in crate::directory) struct Delivery {
    first: u64,
    sequence: u64,
    /// Identifies the call in the called space, however often it is delivered.
    key: [u8; 32],
    call: Call,
    root: Option<Root>,
    /// The plan that made the call, whose contract the argument follows, or how
    /// the call ends without it.
    program: Result<super::super::compose::Program, Disposition>,
    /// The original connection can supply a live read grant and load rule inputs.
    origin: Weak<Peer>,
    /// The server's own session with the limits of the one that made the call.
    kept: Option<Arc<Peer>>,
}

impl Delivery {
    pub(in crate::directory) fn principal(&self) -> PrincipalId {
        PrincipalId(self.call.principal)
    }

    fn expired(&self) -> bool {
        let kept = AdmissionConfig::default().retry_window_ms;
        self.call.admitted_at_ms.saturating_add_unsigned(kept) < now() as i64
    }

    /// The session that made the call. Once it has ended, the server's own
    /// session with the same limits, because the server has accepted the call
    /// (IDENT-20). None if the call has only its person.
    pub(in crate::directory) fn maker(&self) -> Option<Arc<Peer>> {
        let maker = self.origin.upgrade();
        let open = maker.filter(|peer| peer.active() && peer.verified.live(now()).is_ok());
        open.or_else(|| self.kept.clone())
    }

    /// The called verb needs a session only for its limits or a live read grant.
    fn session<'a>(&self, maker: Option<&'a Arc<Peer>>) -> Option<&'a Peer> {
        maker
            .map(Arc::as_ref)
            .filter(|peer| self.call.scope.needs_session() || peer.verified.has_read_grant())
    }

    /// Whose authority a rule in a third space has if it reads what the call
    /// changed. The session that made the call loads what the rule reads, and
    /// its grant limits the rule too.
    pub(in crate::directory) fn cause(&self, maker: Option<&Arc<Peer>>) -> RuleCause {
        match maker {
            Some(peer) if !peer.detached => RuleCause::session(peer),
            Some(peer) => RuleCause::detached(RuleWriter::new(self.principal(), Some(peer))),
            None => RuleCause::detached(RuleWriter {
                actor: self.principal(),
                session: None,
                proof: self.call.provenance.clone(),
                hops: 0,
                presses: vec![],
                limits: None,
            }),
        }
    }
}

/// What the called space tells the caller: whether the verb committed and, if
/// not, a class of reason that a direct call would show the same person.
#[derive(Serialize, Deserialize)]
pub(in crate::directory) struct Answer {
    refusal: Option<Disposition>,

    /// Whether the verb can have run although the call was refused.
    unknown: bool,
    observation: Option<Label>,
}

impl Answer {
    /// The answer to a call that changed nothing.
    fn unchanged(refusal: Disposition) -> Self {
        Self {
            refusal: Some(refusal),
            unknown: false,
            observation: None,
        }
    }

    pub(in crate::directory) fn refused(class: ReasonClass) -> Self {
        let reason = call::Reason::new(class);
        Self {
            unknown: class == ReasonClass::Expired,
            ..Self::unchanged(Disposition::Refused { reason })
        }
    }
}

/// What became of a call that was delivered.
pub(in crate::directory) enum Delivered {
    Answered(Answer),
    /// The caller's rate or the space's queue admits no event now.
    Full,
    /// Nobody can say now whether the delegation of the session that made the
    /// call, and that had these limits, was revoked.
    Undecided(Arc<SessionLimits>),
    /// The verb reads a space that another request holds.
    Needs(SpaceId),
}

impl Delivered {
    pub(in crate::directory) fn refused(class: ReasonClass) -> Self {
        Self::Answered(Answer::refused(class))
    }
}

/// The event that a call becomes in the called space.
pub(in crate::directory::application) struct Received<'a> {
    /// The session that made the call, if its grant limits the call. Any other call
    /// has a session of this server, with the access that its person has now. An
    /// instance that the call creates stores the identifier of the session, so the
    /// session stays the same when the event is prepared again.
    pub session: &'a Peer,
    pub key: &'a [u8],
    pub session_key: Option<&'a str>,
    pub argument: &'a Datum,
    pub external: &'a BTreeMap<Id, ExternalInstance>,
    pub labels: &'a LabelDictionary,
}

pub(super) fn receipt(
    generation: u64,
    event: &[u8],
    disposition: Disposition,
    applied: bool,
) -> EventOutcome {
    EventOutcome::Invocation {
        receipt: Box::new(call::Outcome {
            not_kept: vec![],
            observation: None,
            event: Some(event.to_vec()),
            request: None,
            generation,
            disposition,
        }),
        applied,
    }
}

/// Counts the handles that need addresses. Only instance slots can supply
/// them. A row or field belongs to a relation of the calling plan, and a
/// model vector belongs to the sink that produced it.
fn argument_handles(datum: &Datum) -> Result<usize, ReasonClass> {
    match &*datum.value {
        Value::Reference(Reference::Handle(_)) => Ok(1),
        Value::Reference(_)
        | Value::Trusted(..)
        | Value::Blob(_)
        | Value::Upload(_)
        | Value::Opaque(_)
        | Value::Vector {
            origin: VectorOrigin::Model { .. },
            ..
        }
        | Value::Reason(_) => Err(ReasonClass::Unsupported(Unsupported::Argument)),
        Value::Some(_)
        | Value::Union { .. }
        | Value::Record(_)
        | Value::Object(_)
        | Value::Array(_)
        | Value::Set(_)
        | Value::Map(_) => datum
            .children()
            .try_fold(0, |n, item| Ok(n + argument_handles(item)?)),
        Value::Undefined
        | Value::Null
        | Value::Bool(_)
        | Value::Int(_)
        | Value::Number(_)
        | Value::Decimal { .. }
        | Value::Text(_)
        | Value::Bytes(_)
        | Value::Principal(_)
        | Value::Time(_)
        | Value::Date(_)
        | Value::Enum(_)
        | Value::Vector {
            origin: VectorOrigin::Numbers,
            ..
        } => Ok(0),
    }
}

impl Argument {
    /// Restores the labels and binds each instance in the receiving space.
    /// An instance that comes home has its original identity there.
    fn restore(
        &self,
        source: &ExecutablePlan,
        ty: &FieldType,
        space: SpaceId,
        external: &mut BTreeMap<Id, ExternalInstance>,
        labels: &mut LabelDictionary,
    ) -> Option<Datum> {
        let packed = Field {
            wrapped: self.wrapped,
            reason: None,
            value: self.value.clone(),
            labels: self.labels.clone(),
            references: Default::default(),
        };
        let mut value = packed.restore(source, ty, labels).ok()?;
        super::super::inputs::each_reference(&mut value, &mut |value| {
            let Value::Reference(Reference::Handle(handle)) = &*value.value else {
                return None;
            };
            let &(at, instance) = self.instances.get(handle.as_bytes())?;
            let instance = Id::from_bytes(instance);
            let id = if at == space {
                instance
            } else {
                let address = ExternalInstance {
                    space: at,
                    instance,
                };
                let id = address.handle();
                external.insert(id, address);
                id
            };
            value.value = std::rc::Rc::new(Value::Reference(Reference::Handle(id)));
            Some(())
        })?;
        Some(value)
    }
}

fn wishes_home(input: &InputDef) -> bool {
    let wish = input.wish.as_ref();
    wish.is_some_and(|wish| wish.source == WishSource::Home)
}

fn reads_home(plan: &ExecutablePlan) -> bool {
    plan.inputs.values().any(wishes_home)
}

impl Execution<'_> {
    /// Resolves a space-qualified handle from this event or from the store.
    pub(super) fn foreign_instance(
        &self,
        known: &BTreeMap<Id, ExternalInstance>,
        handle: Id,
    ) -> Result<Option<ExternalInstance>, ReasonClass> {
        if let Some(target) = known.get(&handle) {
            return Ok(Some(*target));
        }
        self.reader
            .borrow_mut()
            .read(|s| s.external_instance(handle))
            .map_err(|_| ReasonClass::Unavailable)
    }

    /// Resolves the handles of an argument together, including those
    /// introduced by this event and still absent from the store.
    fn argument_addresses(
        &self,
        known: &BTreeMap<Id, ExternalInstance>,
        plan: &ExecutablePlan,
        ty: &FieldType,
        value: &Datum,
    ) -> Result<Addresses, ReasonClass> {
        let count = argument_handles(value)?;
        if count == 0 {
            return Ok(Addresses::new());
        }
        let mut ids = Vec::with_capacity(count);
        commonfabric_core_exec::instances::visit_handles(plan, ty.ty, value, &mut |id, _| {
            ids.push(id);
        })?;
        // The same representation also holds plan-local handles, such
        // as verbs, that the other space cannot interpret.
        if ids.len() != count {
            return Err(ReasonClass::Unsupported(Unsupported::Argument));
        }
        ids.sort_unstable();
        ids.dedup();
        let stored = self
            .reader
            .borrow_mut()
            .read(|s| s.external_instances(&ids))
            .map_err(|_| ReasonClass::Unavailable)?;
        let mut addresses = Addresses::new();
        for id in ids {
            let address = known.get(&id).or_else(|| stored.get(&id));
            let target = address.map_or((self.application.space_id, *id.as_bytes()), |at| {
                (at.space, *at.instance.as_bytes())
            });
            addresses.insert(*id.as_bytes(), target);
        }
        Ok(addresses)
    }

    /// Returns the destination only for a call that leaves this space.
    pub(super) fn outgoing_target(
        &self,
        known: &BTreeMap<Id, ExternalInstance>,
        handle: Id,
    ) -> Result<Option<ExternalInstance>, ReasonClass> {
        Ok(self
            .foreign_instance(known, handle)?
            .filter(|to| self.core.is_none_or(|core| core.space_id() != to.space)))
    }

    /// Lets a handler's calls take along the labels of what it read. The
    /// field that receives a value decides whether it admits the label.
    pub(super) fn admit_calls(
        &self,
        plan: &ExecutablePlan,
        handler: HandlerId,
        world: &mut World,
        labels: &mut LabelDictionary,
        event: &QueuedEvent,
    ) -> Result<(), ReasonClass> {
        let definition = plan.handlers.get(&handler).ok_or(ReasonClass::Invalid)?;
        self.prepare_spaces(
            plan,
            &definition.effects.creates_instances,
            world,
            labels,
            event,
        )?;
        let sends = &definition.effects.sends;
        let calls = sends.iter().filter_map(|target| match target {
            commonfabric_core_ir::plan::EventTarget::Member { interface, verb } => {
                Some(Destination::Member(*interface, *verb))
            }
            _ => None,
        });
        let mut calls = calls.peekable();
        if calls.peek().is_none() {
            return Ok(());
        }
        // Every label is within a clause that nobody satisfies.
        let ceiling = labels.intern(Label {
            confidentiality: vec![vec![]],
            integrity: vec![],
        });
        let ceiling = ceiling.map_err(|_| ReasonClass::Policy)?;
        for call in calls {
            let policy = WritePolicy {
                ceiling: ceiling.clone(),
                integrity: None,
            };
            world.destinations.insert(call, policy);
        }
        Ok(())
    }

    /// The page supplied only the outer event. All local calls it makes
    /// carry the same restrictions on data that the page could have sent. A
    /// called verb wrote the `given` fields in this event, and in earlier ones
    /// those that the browser has `stated`.
    pub(super) fn call_page(
        &self,
        peer: &Peer,
        installed: &InstancePlan,
        (instance, handler): (SpaceId, HandlerId),
        (world, home_inputs): (&World, &BTreeMap<InputId, Datum>),
        stated: &client::TabValues,
        mut given: BTreeSet<FieldUse>,
    ) -> Result<Page, ReasonClass> {
        given.extend(self.given_fields(peer, instance, &installed.plan, stated));
        let unavailable = |_| ReasonClass::Unavailable;
        let bound = self
            .reader
            .borrow_mut()
            .read(|s| s.bindings(Id::from_bytes(instance)))
            .map_err(unavailable)?;
        let lock = installed.lock.as_deref();
        let lock = lock.and_then(|lock| PlanLock::parse(std::str::from_utf8(lock).ok()?).ok());
        let exports = lock.iter().flat_map(|lock| lock.exports.active.iter());
        // Another instance decides the values in `home_inputs`.
        let own = |input: &InputId| !home_inputs.contains_key(input);
        let places = world.inputs.iter().filter(|(input, _)| own(input));
        let places = places.map(|(&input, (row, field))| {
            let relation = row.relation;
            let field = *field;
            (input, FieldUse { relation, field })
        });
        let inputs = Inputs {
            places: places.collect(),
            owners: Inputs::owners(exports.map(|(path, &id)| (path.as_str(), id))),
            bound: bound
                .into_keys()
                .chain(home_inputs.keys().copied())
                .collect(),
            given,
        };
        Ok(page(&installed.plan, &inputs, handler))
    }

    /// Checks a send. A local receiver can pass the argument on, so it
    /// also needs to know whether the caller used data of this space. `paired` is
    /// true for an event that also carries an edit.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn outgoing(
        &self,
        actor: PrincipalId,
        peer: Option<&Peer>,
        installed: &InstancePlan,
        page: Option<&Page>,
        run: &Run,
        entry: &commonfabric_core_exec::runtime::Staged,
        given: &Given,
        world: &World,
        known: &BTreeMap<Id, ExternalInstance>,
        paired: bool,
        labels: &mut LabelDictionary,
    ) -> Result<(Option<Outgoing>, bool), ReasonClass> {
        let Change::SendMember(target, interface, verb, event) = &entry.change else {
            return Err(ReasonClass::Invalid);
        };
        let Some(handle) = target.instance() else {
            return Ok((None, true));
        };
        let plan = &installed.plan;
        let reads = Reads {
            given,
            observed: &run.observations,
            called: handle,
        };
        let to = self.outgoing_target(known, handle)?;
        // A local receiver can forward the argument. Keep track of data
        // from this space even when the call itself stays here.
        let mut stored = given.stored
            || reads.observed.stored
            || reads.others()
            || page.is_some_and(|page| {
                page.argument || !reads.session(plan).is_disjoint(&page.session)
            });
        let mut returns_to = to.is_some() && !reads.observed.members.is_empty();
        for (&id, &plain) in &reads.observed.members {
            if stored && !returns_to {
                break;
            }
            let source = self.foreign_instance(known, id)?;
            stored |= source.is_none();
            returns_to &=
                plain && source.is_some_and(|at| to.is_some_and(|to| at.space == to.space));
        }
        let Some(to) = to else {
            return Ok((None, stored));
        };
        let live = self
            .live
            .ok_or(ReasonClass::Unsupported(Unsupported::Call))?;
        if paired {
            return Err(ReasonClass::Unsupported(Unsupported::Call));
        }
        if self.fresh.address(handle).is_none() {
            let directory = live
                .application
                .directory
                .upgrade()
                .ok_or(ReasonClass::Unavailable)?;
            if let Err(reason) = directory.hosts(to.space, false) {
                // A second event can use the reference before the first
                // delivery. Only this person's route orders the two calls.
                if reason != ReasonClass::NotFound
                    || !live.application.calls.routes.contains(&(to.space, actor))
                {
                    return Err(reason);
                }
                let pending = self
                    .reader
                    .borrow_mut()
                    .read(|s| table::next(s, &to.space, actor))
                    .map_err(|_| ReasonClass::Unavailable)?
                    .ok_or(reason)?;
                let first: Call =
                    persistence::decode(&pending.record).map_err(|_| ReasonClass::Unavailable)?;
                if first.creation.is_none() {
                    return Err(reason);
                }
            }
        }
        let contract = plan
            .interface
            .requires
            .get(interface)
            .and_then(|contract| contract.verbs.get(verb))
            .ok_or(ReasonClass::Invalid)?;
        // As for a local call, move the label of an optional field's
        // presence to its value before visiting its instance slots.
        let mut argument = event.clone();
        event_fields(plan, contract.argument_row_type, &mut argument, labels)?;
        let (TypeDef::Row { fields: types }, Value::Record(values)) = (
            &plan.types[contract.argument_row_type.0 as usize],
            &*argument.value,
        ) else {
            return Err(ReasonClass::Invalid);
        };

        let added = stored.then(|| members_label(live));

        // An export that goes back to its space needs no label of that space.
        // Any other label with the same readers stays.
        let mut returned = vec![];
        if returns_to
            && world.references.is_empty()
            && !reads_home(plan)
            && peer.is_none_or(|peer| peer.verified.write_bound().is_none())
        {
            let audience = live.audience(to.space).ok_or(ReasonClass::Unavailable)?;
            let audience = labels.intern(audience).map_err(|_| ReasonClass::Policy)?;
            let audience = labels.resolve(&audience).map_err(|_| ReasonClass::Policy)?;
            returned.extend_from_slice(audience.confidentiality());
            returned.retain(|clause| {
                !holds(world, &reads, |label| {
                    let label = labels.resolve(label);
                    label.map_or(true, |label| label.confidentiality().contains(clause))
                })
            });
        }
        let carried = |mut label: Label| {
            label
                .confidentiality
                .retain(|clause| !returned.contains(clause));
            if let Some(space) = &added {
                label.confidentiality =
                    join_confidentiality(&label.confidentiality, &space.confidentiality);
            }
            label
        };
        let mut fields = BTreeMap::new();
        for (&slot, value) in values.iter() {
            let ty = types.get(&FieldId(slot)).ok_or(ReasonClass::Invalid)?;
            let instances = self.argument_addresses(known, plan, ty, value)?;
            let packed = Field::pack(plan, ty, value, labels)?;
            fields.insert(
                slot,
                Argument {
                    instances,
                    wrapped: packed.wrapped,
                    value: packed.value,
                    labels: packed.labels.into_iter().map(&carried).collect(),
                },
            );
        }
        let mut by = labels
            .observed(&entry.label)
            .map_err(|_| ReasonClass::Policy)?;
        labels
            .depend(&mut by, &target.label)
            .map_err(|_| ReasonClass::Policy)?;
        let label = labels
            .passed_on(&[&event.label], LedBy::Data(&by))
            .map_err(|_| ReasonClass::Policy)?;
        let label = labels.resolve(&label).map_err(|_| ReasonClass::Policy)?;
        let label = bindings::portable(label).ok_or(ReasonClass::Policy)?;
        Ok((
            Some(Outgoing {
                plan: installed.hash,
                to,
                creation: None,
                interface: *interface,
                verb: *verb,
                fields,
                label: carried(label),
            }),
            stored,
        ))
    }
}

/// Whether a label meets `test` in what a handler can have read of its own
/// space. The exports of other instances do not count.
fn holds(world: &World, reads: &Reads<'_>, test: impl Fn(&TimedLabel) -> bool) -> bool {
    fn within(value: &Datum, test: &impl Fn(&TimedLabel) -> bool) -> bool {
        test(&value.label) || value.children().any(|child| within(child, test))
    }
    let mut fields = reads.observed.fields.iter();
    if reads.given.values.iter().any(|value| within(value, &test))
        || fields.any(|((row, field), value)| {
            let declared = world.field_labels.get(&(row.relation, *field));
            within(value, &test) || declared.is_some_and(&test)
        })
    {
        return true;
    }
    if !reads.observed.stored {
        return false;
    }
    let mut rows = world.rows.values();
    rows.any(|row| test(&row.existence) || row.fields.values().any(|value| within(value, &test)))
        || world.row_order.values().any(|(_, label)| test(label))
        || world.tombstones.values().any(&test)
        || world.existence.values().any(&test)
        || world.existence_ceilings.values().any(&test)
        || world.field_labels.values().any(&test)
        || world.policies.values().any(&test)
        || world.context.values().any(|value| within(value, &test))
}

/// Where a handler found a reference: a stored field, or an input without one.
type Place = Result<(RowKey, FieldId), InputId>;

/// What the inputs that a handler received as values say about its space.
#[derive(Default)]
pub(super) struct Given {
    /// Whether an input holds data that the space stores.
    pub(super) stored: bool,
    /// The fields of the inputs that hold what the session sent.
    session: BTreeSet<FieldUse>,
    instances: BTreeSet<(Place, Id)>,
    /// The event's argument and the inputs.
    values: Vec<Datum>,
}

impl Given {
    /// Starts with the event's argument, whose origin the page decides.
    pub(super) fn new(argument: &Datum) -> Self {
        Self {
            values: vec![argument.clone()],
            ..Self::default()
        }
    }

    /// Records an input. `place` is the field that holds its value, if there
    /// is one, and `supplied` says that the session sent the value.
    pub(super) fn add(
        &mut self,
        plan: &ExecutablePlan,
        input: InputId,
        value: &Datum,
        place: Option<&(RowKey, FieldId)>,
        supplied: bool,
    ) {
        self.values.push(value.clone());
        let ty = plan.inputs.get(&input).map(|input| input.ty);
        match ty.and_then(|ty| plan.types.get(ty.0 as usize)) {
            // The handler reads what these name by itself.
            Some(TypeDef::Reference {
                kind: RefKind::Collection { .. } | RefKind::Writable { .. },
            }) => {}
            // The label of a Home value already says whose it is.
            _ if place.is_none() && plan.inputs.get(&input).is_some_and(wishes_home) => {}
            _ => match value.instance() {
                Some(id) => {
                    let place = place.cloned().ok_or(input);
                    self.instances.insert((place, id));
                }
                None => match place.filter(|_| supplied) {
                    Some((row, field)) => drop(self.session.insert(FieldUse {
                        relation: row.relation,
                        field: *field,
                    })),
                    None => self.stored = true,
                },
            },
        }
    }
}

/// What a handler read before it made a call.
struct Reads<'a> {
    given: &'a Given,
    observed: &'a Observations,
    /// The called instance. The call itself names it.
    called: Id,
}

/// Whether a handler read fields of its session.
pub(super) fn reads_session(plan: &ExecutablePlan, run: &Run, given: &Given) -> bool {
    let reads = Reads {
        given,
        observed: &run.observations,
        called: Id::from_bytes([0; 32]),
    };
    !reads.session(plan).is_empty()
}

impl Reads<'_> {
    /// Whether the handler learned anything about the references of its space
    /// besides the one that the call follows.
    fn others(&self) -> bool {
        let observed = self.observed.instances.iter();
        let observed = observed.map(|(place, &id)| (Ok(place.clone()), id));
        let mut named: BTreeSet<_> = observed.collect();
        named.extend(self.given.instances.iter().cloned());
        named.len() > 1 || named.iter().any(|(_, id)| *id != self.called)
    }

    /// The fields of its session that the handler read.
    fn session(&self, plan: &ExecutablePlan) -> BTreeSet<FieldUse> {
        let fields = self.observed.fields.keys();
        let fields = fields.filter(|(row, _)| {
            let relation = plan.relations.get(&row.relation);
            relation.is_none_or(|relation| relation.scope == Scope::PerSession)
        });
        let fields = fields.map(|(row, field)| FieldUse {
            relation: row.relation,
            field: *field,
        });
        fields.chain(self.given.session.iter().cloned()).collect()
    }
}

impl Call {
    /// Builds the argument for the called verb from the caller's contract.
    fn argument(
        &self,
        source: &commonfabric_core_exec::VerifiedPlan,
        provider: &commonfabric_core_exec::VerifiedPlan,
        received: Arguments<'_>,
        space: SpaceId,
        external: &mut BTreeMap<Id, ExternalInstance>,
        labels: &mut LabelDictionary,
    ) -> Option<Datum> {
        let sent = Arguments::required(source, InterfaceId(self.interface), VerbId(self.verb))?;
        let TypeDef::Row { fields: types } = &source.types[sent.row.0 as usize] else {
            return None;
        };
        let mut values = PlanTable::new();
        for (&slot, field) in &self.fields {
            let ty = types.get(&FieldId(slot))?;
            let value = field.restore(source, ty, space, external, labels)?;
            values.insert(slot, value);
        }
        let label = labels.intern(self.label.clone()).ok()?;
        let event = Datum::new(Value::Record(values), label);
        member_argument(provider, sent, received, &event, labels).ok()
    }

    fn target(&self) -> EventTarget {
        EventTarget {
            instance: self.caller,
            handler: self.handler,
            owning_row: self.owning_row,
        }
    }

    fn retry(&self) -> Retry {
        Retry::new(
            self.principal,
            content_hash(&self.target().encode()),
            &self.event,
        )
    }

    fn signed(&self) -> Option<SignedBy> {
        Some(SignedBy {
            key: self.signer.as_deref()?.try_into().ok()?,
            signature: self.signature.clone()?,
        })
    }
}

impl super::super::Worker {
    /// Whether the space has effects or calls that wait to be delivered.
    pub(in crate::directory) fn undelivered(&self) -> bool {
        self.pending || !self.calls.routes.is_empty()
    }

    /// Whether a connected session waits for the outcome of a call.
    pub(in crate::directory) fn awaited(&self) -> bool {
        self.calls
            .waiting
            .values()
            .any(|event| event.callers.iter().any(Caller::connected))
    }

    /// Takes up the calls that waited when the space was last closed.
    pub(in crate::directory) fn restore_calls(
        &mut self,
        reader: &mut binding::Reader,
    ) -> HostResult<()> {
        let (routes, causes) = reader.read(|s| Ok((table::routes(s)?, table::causes(s)?)))?;
        self.calls.routes = routes.into_iter().collect();
        for cause in causes {
            self.receipts
                .wait(Retry::new(cause.principal.0, cause.target, &cause.event));
        }
        Ok(())
    }
}

impl Live {
    /// Whether a page's event calls an instance of another space, or has made
    /// a call that waits.
    pub(in crate::directory) fn calls_elsewhere(
        &self,
        peer: &Peer,
        event: &EventMessage,
        instance: SpaceId,
        installed: &InstancePlan,
    ) -> bool {
        // An upgrade can have changed what the handler does since the call.
        if self
            .waiting_call(peer, event)
            .is_ok_and(|sequence| sequence.is_some())
        {
            return true;
        }
        let homes = &self.application.homes;
        let person = peer.session.principal;
        let elsewhere = |id| {
            let known = BTreeMap::new();
            !matches!(self.execution().foreign_instance(&known, id), Ok(None))
                || homes.external(person, Some(&peer.verified), id).is_some()
        };
        let mut sources = receivers(&installed.plan, HandlerId(event.handler)).into_iter();
        sources.any(|source| {
            let possible = match &source {
                // The caller's Home can name an instance of any space.
                Source::Input(input) if wishes_home(&installed.plan.inputs[input]) => return true,
                Source::Event(_) => true,
                _ => {
                    let mut reader = self.reader.borrow_mut();
                    reader.read(|s| s.has_external_instances()).unwrap_or(true)
                }
            };
            possible
                && self
                    .named_instances(peer, event, instance, installed, source)
                    .is_some_and(|named| named.into_iter().any(elsewhere))
        })
    }

    /// Whether a page's event can write to a list that another instance owns, itself or
    /// through an instance that it calls.
    pub(in crate::directory) fn writes_elsewhere(
        &self,
        peer: &Peer,
        event: &EventMessage,
        instance: SpaceId,
        installed: &InstancePlan,
    ) -> bool {
        let handler = HandlerId(event.handler);
        let lent = |id, plan: &ExecutablePlan| {
            let mut reader = self.reader.borrow_mut();
            super::super::inputs::lent_lists(plan, || reader.read(|s| s.bindings(id)))
        };
        let writes = |plan: &ExecutablePlan| {
            let handler = plan.handlers.get(&handler);
            handler.is_some_and(|h| super::writes_lent(h, &lent(Id::from_bytes(instance), plan)))
        };
        if writes(&installed.plan) {
            return true;
        }
        let mut sources = receivers(&installed.plan, handler).into_iter();
        sources.any(|source| {
            let named = self.named_instances(peer, event, instance, installed, source);
            named.into_iter().flatten().any(|id| {
                let sends = &installed.plan.handlers[&handler].effects.sends;
                sends.iter().any(|target| {
                    let commonfabric_core_ir::plan::EventTarget::Member { interface, verb } =
                        target
                    else {
                        return false;
                    };
                    let expected = &installed.plan.interface.requires[interface].verbs[verb];
                    let passed = self.member_owner(
                        peer,
                        &self.path_reader(peer, None),
                        *id.as_bytes(),
                        &expected.name,
                    );
                    let Some((owner, called)) = passed.ok().and_then(|passed| passed.owner) else {
                        return false;
                    };
                    let lists = lent(Id::from_bytes(owner), &called.plan);
                    called.plan.interface.verbs.values().any(|export| {
                        export.name.accepts(&expected.name)
                            && super::writes_lent(&called.plan.handlers[&export.handler], &lists)
                    })
                })
            })
        })
    }

    /// Whether an event could not read other spaces at one state, and this
    /// server serves all of those spaces.
    pub(super) fn missed_local_sources(&self) -> bool {
        let busy = self.notes.busy_sources.borrow();
        let directory = self.application.directory.upgrade();
        !busy.is_empty()
            && directory.is_some_and(|directory| {
                busy.iter()
                    .all(|&space| directory.admit_local(space).is_ok())
            })
    }

    /// The handles that an event's handler can find at `source`.
    fn named_instances(
        &self,
        peer: &Peer,
        event: &EventMessage,
        instance: SpaceId,
        installed: &InstancePlan,
        source: Source,
    ) -> Option<Vec<Id>> {
        use commonfabric_core_abi::Core;
        let mut labels = LabelDictionary::new();
        let public = labels.public();
        if let Source::Event(field) = source {
            let arguments = Core::pending_arguments(&event.arguments, &public)?;
            let Value::Record(fields) = &*arguments.value else {
                return None;
            };
            return Some(fields.get(&field.0)?.instances());
        }
        let relations = match &source {
            Source::Field(field) => BTreeSet::from([field.relation]),
            _ => BTreeSet::new(),
        };
        let state = self.execution().project_with(
            peer.session.principal,
            Some(peer),
            instance,
            installed,
            false,
            &mut labels,
            Some(super::super::cursor::Named::rows(relations)),
            None,
        )?;
        let column = match source {
            Source::Input(input) => state.policy.inputs.get(&input)?.clone(),
            Source::Field(field) => field,
            Source::Event(_) => return None,
        };
        // The page sends the session's fields with its event.
        let tab = Core::tab_values(&event.session_values, &public, &Default::default())?;
        // It can bring fields of a called instance too.
        let policy = &state.policy;
        let key = client::session_key(policy.instance, column.relation, policy.partition);
        if let Some(value) = tab.fields.get(&(key, column.field)) {
            return Some(value.instances());
        }
        if let Some(rows) = tab.lists.get(&column.relation) {
            let named = rows.iter().filter_map(|row| row.fields.get(&column.field));
            return Some(named.flat_map(Datum::instances).collect());
        }
        let rows = state.world.rows.iter();
        let rows = rows.filter(|(key, _)| key.relation == column.relation);
        let named = rows.filter_map(|(_, row)| row.fields.get(&column.field));
        Some(named.flat_map(Datum::instances).collect())
    }

    /// Whether the called verb reads the caller's Home space, or `None` if no
    /// part of the called pattern does.
    pub(in crate::directory) fn call_reads_home(
        &self,
        delivery: &Delivery,
    ) -> HostResult<Option<bool>> {
        let call = &delivery.call;
        let id = Id::from_bytes(call.instance);
        let row = self.reader.borrow_mut().read(|s| s.instance(id))?;
        let program = match row {
            Some(row) => self.program(row.plan)?,
            None => None,
        };
        let Some(program) = &program else {
            return Ok(None);
        };
        let provider = program.declaration();
        let plan = provider.plan.executable();
        if !reads_home(plan) {
            return Ok(None);
        }
        let (interface, verb) = (InterfaceId(call.interface), VerbId(call.verb));
        let source = delivery.program.as_ref().ok();
        let receiver = source
            .and_then(|source| provider.receiver(&source.declaration(), interface, verb))
            // A verb that does not take the arguments does not run.
            .filter(|receiver| receiver.fits);
        let handler = receiver.and_then(|receiver| plan.handlers.get(&receiver.export.handler));
        Ok(Some(handler.is_some_and(|handler| {
            super::super::root::handler_reads_home(plan, handler)
        })))
    }

    /// The readers of another space's unlabeled data, or `None` while it has
    /// no readers or cannot be opened.
    fn audience(&self, space: SpaceId) -> Option<Label> {
        let source = self.acquire_source(space)?;
        let label = source.slot.live.as_ref().map(|live| members_label(live));
        label.filter(|label| {
            label
                .confidentiality
                .iter()
                .all(|clause| !clause.is_empty())
        })
    }

    /// The sequence of the call that an event made, while it waits for an
    /// outcome.
    fn waiting_call(&self, peer: &Peer, message: &EventMessage) -> HostResult<Option<u64>> {
        let target = message.outcome_target().ok_or("Invalid invocation site")?;
        self.waiting_sequence(peer, &target, &message.client_event_id)
    }

    /// Whether an event of this person has made a call that waits for an outcome.
    pub(in crate::directory) fn waits_for_call(
        &self,
        peer: &Peer,
        target: &[u8; 32],
        event: &[u8],
    ) -> HostResult<bool> {
        Ok(self.waiting_sequence(peer, target, event)?.is_some())
    }

    fn waiting_sequence(
        &self,
        peer: &Peer,
        target: &[u8; 32],
        event: &[u8],
    ) -> HostResult<Option<u64>> {
        if self.application.calls.routes.is_empty() {
            return Ok(None);
        }
        let cause = Cause {
            principal: peer.session.principal,
            target,
            event,
        };
        Ok(self
            .reader
            .borrow_mut()
            .read(|s| table::waiting(s, cause))?)
    }

    /// Adds the sender of a repeated event to the sessions that wait for the
    /// call it already made. Returns whether there is such a call.
    pub(super) fn await_call(
        &mut self,
        peer: &Peer,
        message: &EventMessage,
        opened: bool,
    ) -> HostResult<bool> {
        let Some(sequence) = self.waiting_call(peer, message)? else {
            return Ok(false);
        };
        let waiting = self.application.calls.waiting.entry(sequence).or_default();
        let callers = &mut waiting.callers;
        callers.retain(Caller::connected);
        if !callers
            .iter()
            .any(|caller| caller.peer.upgrade().is_some_and(|p| p.id == peer.id))
            && let Some(writer) = self.application.writer.upgrade()
            && let Some(caller) = Caller::new(&writer, message, None, opened, vec![])
        {
            callers.push(caller);
        }
        Ok(true)
    }
}

/// The access of the event that made the call. Its session key, if any, is
/// data for the called handler and grants no access.
pub(super) struct Sender {
    pub writer: RuleWriter,
    pub key: Option<String>,
    pub delegate: Option<PrincipalId>,
    pub depth: u32,
}

impl Sender {
    pub(super) fn acting(writer: RuleWriter, depth: u32) -> Self {
        let delegate = writer.proof.as_ref().map(|p| p.delegate);
        Self {
            writer,
            key: None,
            delegate,
            depth,
        }
    }
}

impl super::super::Worker {
    /// Commits the event and its calls together. The delivery task takes the
    /// caller's turn after the writes are durable, even when no page is open.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn commit_background(
        &mut self,
        store: &mut Store,
        generation: u64,
        plan: Option<&ExecutablePlan>,
        target: EventTarget,
        queued: QueuedEvent,
        mut prepared: Prepared,
        caller: Option<super::Caller<'_>>,
        sender: Sender,
        session: Option<&Peer>,
    ) -> binding::Result<BatchReport> {
        let time = queued.admitted_at_ms;
        // Only the session that ran the event can lend its read grant.
        let live = !prepared.2.calls.is_empty()
            && session.is_some_and(|peer| {
                !peer.detached
                    && std::ptr::eq(self.writer.as_ptr(), peer)
                    && sender.writer == RuleWriter::new(peer.session.principal, Some(peer))
            });
        Dispatch::prepare(
            generation,
            sender,
            target,
            &queued,
            (time, time),
            None,
            false,
            &mut prepared,
        )
        .map_err(|_| binding::Error::Format("Cannot record outgoing calls"))?;
        let (report, sent) = super::commit_batch(
            None,
            None,
            store,
            &mut self.sequencing,
            &self.effects,
            plan,
            queued,
            prepared,
            caller,
        )?;
        if let Some(sent) = sent {
            self.record_sent(&sent, live);
            if let Some(shared) = self.directory.upgrade() {
                shared.deliver_calls(self.space_id, &sent.routes);
            }
        }
        Ok(report)
    }

    /// A rule or an onward call can use the originating session even when
    /// no page waits for its answer.
    fn record_sent(&mut self, sent: &Sent, live: bool) {
        if live {
            self.calls.waiting.entry(sent.first).or_default().origin = self.writer.clone();
        }
        self.calls.routes.extend(&sent.routes);
    }
}

impl Dispatch {
    /// Each destination can be the last to answer a press, so each record
    /// carries the original event. Onward calls carry no evidence of a press.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn prepare(
        generation: u64,
        sender: Sender,
        target: EventTarget,
        queued: &QueuedEvent,
        (created_at_ms, admitted_at_ms): (i64, i64),
        signed: Option<&SignedBy>,
        waits: bool,
        (overlay, requests, effects): &mut Prepared,
    ) -> HostResult<()> {
        if effects.calls.is_empty() || !overlay.commit_decision.applied() {
            return Ok(());
        }
        let review = if waits
            && effects.calls.len() == 1
            && !causes_rules(overlay, requests, effects)
            && effects.space_changes.is_empty()
            && effects.removed_owners.is_empty()
            && effects.patterns.is_empty()
            && !effects.changes_personal_state()
            && let [PlaneRecord::ConsumedClaim { claim }] = overlay.plane_records.as_slice()
        {
            // Only an event whose sole change is its call can give the
            // review back on refusal.
            let review = *claim;
            overlay.plane_records.clear();
            Some(review)
        } else {
            None
        };
        let writer = sender.writer;
        let event = match &queued.retry_key {
            Some(key) => key.clone(),
            None if waits => return Err("Call without retry key".into()),
            // Internal events have no client retry key. Their ingress is
            // unique in this generation of the space.
            None => [
                b"internal-call/".as_slice(),
                &generation.to_be_bytes(),
                &queued.ingress.to_be_bytes(),
            ]
            .concat(),
        };
        let mut records = Vec::with_capacity(effects.calls.len());
        for call in std::mem::take(&mut effects.calls) {
            let record = Call {
                generation,
                principal: writer.actor.0,
                session_key: sender.key.clone(),
                scope: writer.session.map_or(CallScope::Person, CallScope::Session),
                committed: !waits,
                provenance: writer.proof.clone(),
                delegate: sender.delegate,
                caller: target.instance,
                handler: target.handler,
                owning_row: target.owning_row,
                event: event.clone(),
                created_at_ms,
                admitted_at_ms,
                plan: queued.plan_hash,
                arguments: queued.arguments.clone(),
                seed: queued.random_seed,
                signer: signed.map(|proof| proof.key.to_vec()),
                signature: signed.map(|proof| proof.signature.clone()),
                basis: effects.basis.clone(),
                receipt: overlay.commit_decision.encode()?,
                evidence: queued.evidence.clone(),
                review,
                instance: *call.to.instance.as_bytes(),
                creation: call.creation,
                interface: call.interface.0,
                verb: call.verb.0,
                fields: call.fields,
                label: call.label,
                source_plan: Some(call.plan.0),
                depth: sender.depth,
            };
            records.push((call.to.space, persistence::encode(&record)?));
        }
        effects.dispatch = Some(Dispatch {
            principal: writer.actor,
            waits,
            target: content_hash(&target.encode()),
            event,
            records,
            review,
            limits: writer.limits,
        });
        Ok(())
    }
}

impl Live {
    /// The first sequence identifies the session even when a later call answers last.
    pub(super) fn sent(&mut self, sent: &Sent) -> u64 {
        self.application.record_sent(sent, true);
        sent.first
    }

    pub(super) fn wait_for_answers(
        &mut self,
        peer: &Peer,
        message: &EventMessage,
        sequence: u64,
        mut edits: Option<Edits>,
        opened: bool,
        not_kept: Vec<NotKept>,
    ) -> HostResult<()> {
        if let Some(edits) = &mut edits {
            self.application
                .directory
                .upgrade()
                .ok_or("Directory stopped")?
                .columns
                .wait(&peer.columns, sequence, &edits.session);
            edits.wait(
                self.engine.as_mut(),
                peer,
                message.instance.as_slice().try_into()?,
                sequence,
            );
            self.wait_in_called(
                peer,
                message.instance.as_slice().try_into()?,
                sequence,
                edits,
            );
        }
        self.application.receipts.wait(
            Retry::from_message(peer.session.principal, message)
                .ok_or("Invalid invocation site")?,
        );
        let waiting = self.application.calls.waiting.entry(sequence).or_default();
        if let Some(kept) = edits.as_ref().and_then(|edits| edits.returned.as_ref())
            && let Some(asked) = Asked::by(&peer.verified, peer.session.principal, message)
            && let Some(directory) = self.application.directory.upgrade()
            && let Some(pending) = directory.answers.pending(asked, kept.clone())
        {
            waiting.recovery = Some(pending);
        }
        if let Some(writer) = self.application.writer.upgrade()
            && let Some(sender) = Caller::new(&writer, message, edits, opened, not_kept)
        {
            waiting.callers.push(sender);
        }
        Ok(())
    }

    /// Leaves the fields of called instances in the pages that the session has
    /// of them, so that what the person changes there takes precedence.
    fn wait_in_called(&mut self, peer: &Peer, own: SpaceId, call: u64, edits: &Edits) {
        let session = edits.session.lock().expect("waiting values");
        let others = session.fields.iter().filter(|(mount, _)| mount.1 != own);
        for (&(_, instance, plan), fields) in others {
            if let Some(engine) = &mut self.engine {
                engine.await_call(peer, (instance, plan), call, fields);
            }
            if let Some(page) = self
                .application
                .mounts
                .borrow()
                .get(peer, 0, instance, plan)
            {
                let mut page = page.lock().expect("live controls");
                page.waiting.add(call, fields.clone());
            }
        }
    }

    /// Keeps of those fields what no page of them has changed since. Without a
    /// page, the session keeps all of them.
    fn resume_in_called(&mut self, peer: &Peer, own: SpaceId, call: u64, edits: &Edits) {
        let mut session = edits.session.lock().expect("waiting values");
        let others = session.fields.iter_mut();
        for (&(_, instance, plan), fields) in others.filter(|(mount, _)| mount.1 != own) {
            let engine = self.engine.as_mut();
            let shown = engine.and_then(|engine| engine.awaited(peer, (instance, plan), call));
            let page = self
                .application
                .mounts
                .borrow()
                .get(peer, 0, instance, plan);
            let page = page.and_then(|page| {
                let mut page = page.lock().expect("live controls");
                page.waiting.take(call)
            });
            for left in [shown, page].into_iter().flatten() {
                fields.retain(|field, _| left.contains_key(field));
            }
        }
    }

    /// Leaves in the session of `peer` what an event changed there: in its own
    /// `page`, whose browser also gets what the event `returned`, and in the
    /// instances that it called. `call` is the one that the values waited for.
    pub(super) fn leave_values(
        engine: &mut Option<Engine>,
        application: &super::super::Worker,
        peer: &Peer,
        page: (SpaceId, PlanHash),
        (batch, call): (u64, Option<u64>),
        (edits, returned): (Option<&Controls>, Option<Kept>),
        session: super::super::SessionValues,
    ) -> HostResult<()> {
        let columns = session.columns.keys().map(|key| key.1).collect();
        if let Some(engine) = engine {
            let (instance, plan) = page;
            engine.commit_controls(peer, instance, plan, batch, edits, call, returned, &columns);
        }
        // A called instance can also have a page of its own in this session.
        for (&(_, called, plan), fields) in &session.fields {
            if called == page.0 {
                continue;
            }
            if let Some(engine) = engine {
                let fields = Some(fields);
                engine.commit_controls(peer, called, plan, batch, fields, call, None, &columns);
            }
            if let Some(page) = application.mounts.borrow().get(peer, 0, called, plan) {
                let mut page = page.lock().expect("live controls");
                page.write(fields.clone(), call);
            }
        }
        if !session.is_empty() {
            application
                .directory
                .upgrade()
                .ok_or("Directory stopped")?
                .columns
                .apply(&peer.columns, session, call);
        }
        Ok(())
    }

    /// The oldest call by `person` that waits for `destination`.
    pub(in crate::directory) fn next_call(
        &self,
        destination: &SpaceId,
        person: PrincipalId,
    ) -> HostResult<Option<Delivery>> {
        let Some(pending) = self
            .reader
            .borrow_mut()
            .read(|s| table::next(s, destination, person))?
        else {
            return Ok(None);
        };
        let call: Call = persistence::decode(&pending.record)?;
        // The seed keeps the called space from recognizing the caller's.
        let key = content_hash(
            &[
                b"cross-space-call\0".as_slice(),
                &self.core.space_id(),
                &call.generation.to_be_bytes(),
                &pending.sequence.to_be_bytes(),
                &call.seed,
            ]
            .concat(),
        );
        let first = pending
            .sequence
            .checked_sub(pending.ordinal)
            .ok_or("Invalid call ordinal")?;
        let plan = PlanHash(call.source_plan.unwrap_or(call.plan));
        let program = self.program(plan)?.ok_or_else(|| {
            if self.application.plans.refusal(plan).is_none() {
                return Disposition::PlanChanged;
            }
            let reason = call::Reason::new(ReasonClass::Unavailable);
            Disposition::Refused { reason }
        });
        let host = self.application.directory.upgrade();
        let limits = pending
            .limits
            .filter(|(name, _)| Some(*name) == call.scope.name())
            .and_then(|(name, bytes)| SessionLimits::read(name, bytes));
        let kept = limits
            .map(|limits| Peer::limited(&limits, host.as_deref()))
            .transpose()?
            .filter(|peer| peer.session.principal == person);
        let origin = self
            .application
            .calls
            .waiting
            .get(&first)
            .map(|event| event.origin.clone())
            .unwrap_or_default();
        let root = call
            .creation
            .as_ref()
            .and_then(|create| program.as_ref().ok()?.with(PlanHash(create.root)))
            .map(|root| Root::load(self, plan, root))
            .transpose()?;
        Ok(Some(Delivery {
            root,
            first,
            sequence: pending.sequence,
            kept,
            key,
            program,
            origin,
            call,
        }))
    }

    /// The plan with the names of its lock, or `None` if the space no longer has
    /// the lock or this build refuses the plan.
    pub(in crate::directory) fn program(
        &self,
        hash: PlanHash,
    ) -> HostResult<Option<super::super::compose::Program>> {
        let Some(lock) = self.core.plan_lock(hash)? else {
            return Ok(None);
        };
        let assets = match self.application.assets(self.core.store(), hash) {
            Err(error)
                if error.is::<PlanRejection>()
                    && self.application.plans.refusal(hash).is_some() =>
            {
                return Ok(None);
            }
            assets => assets?,
        };
        Ok(super::super::compose::Program::installed(
            assets, hash, &lock,
        ))
    }

    /// Whether the person who made a call may see the called instance.
    fn shows(&self, delivery: &Delivery, id: Id) -> HostResult<bool> {
        let maker = delivery.maker();
        if let Some(peer) = delivery.session(maker.as_ref()) {
            return Ok(self.readable_instance(peer, id, None).is_some());
        }
        if delivery.call.scope.needs_session() {
            return Ok(false);
        }
        let actor = delivery.principal();
        Ok(self.core.role(actor).is_some() && self.reads_instance(id, actor)?)
    }

    /// The outcome of a call that an earlier delivery settled here, whatever
    /// happened to the called instance since. The answer is `expired` after the
    /// time for which this space keeps the record of one.
    pub(in crate::directory) fn settled_call(
        &mut self,
        delivery: &Delivery,
    ) -> HostResult<Option<Answer>> {
        let receipts = &mut self.application.receipts;
        let store = self.core.store();
        if let Some((target, outcome)) =
            receipts.recorded(store, delivery.principal(), delivery.key)?
        {
            let maker = delivery.maker();
            if delivery.call.scope.needs_session() && maker.is_none() {
                return Ok(Some(Answer {
                    unknown: true,
                    ..Answer::unchanged(Disposition::Undisclosed)
                }));
            }
            let session = delivery.session(maker.as_ref());
            return self
                .answer((delivery.principal(), session), &target, outcome)
                .map(Some);
        }
        Ok(delivery
            .expired()
            .then(|| Answer::refused(ReasonClass::Expired)))
    }

    /// Runs a call that another space recorded, under the access its caller
    /// has here now. [`Self::settled_call`] has found no earlier outcome.
    /// `charge` takes a place in this space's queue if the caller's rate here,
    /// at most that of the given role, admits one more event. `admitted` holds
    /// the place, and an earlier attempt of the same call can have taken it.
    pub(in crate::directory) fn receive_call(
        mut self,
        delivery: &Delivery,
        settings: &CreationPolicy,
        admitted: &mut Option<QueueSlot>,
        charge: impl FnOnce(Role) -> Result<QueueSlot, Busy>,
    ) -> HostResult<(Self, Delivered)> {
        let call = &delivery.call;
        let actor = delivery.principal();
        if call.depth >= commonfabric_core_exec::firing::HOP_LIMIT {
            return Ok((self, Delivered::refused(ReasonClass::Budget)));
        }
        let id = Id::from_bytes(call.instance);
        let source = match &delivery.program {
            Ok(program) => program,
            Err(refusal) => {
                let answer = Answer::unchanged(refusal.clone());
                return Ok((self, Delivered::Answered(answer)));
            }
        };
        let row = self.reader.borrow_mut().read(|s| s.instance(id))?;
        let row = row.filter(|_| self.core.live_instance(id));
        let program = match &row {
            Some(row) => self.program(row.plan)?,
            None => None,
        };
        let (Some(row), Some(program)) = (&row, program) else {
            // Someone who may see the instance learns that it does not run.
            let refused = row
                .as_ref()
                .is_some_and(|r| self.application.plans.refusal(r.plan).is_some());
            let class = if refused && self.shows(delivery, id)? {
                ReasonClass::Unavailable
            } else {
                ReasonClass::NotFound
            };
            return Ok((self, Delivered::refused(class)));
        };
        let provider = program.declaration();
        let source = source.declaration();
        let receiver = provider.receiver(&source, InterfaceId(call.interface), VerbId(call.verb));
        let Some((receiver, verb)) = receiver.and_then(|receiver| {
            let handler = provider.plan.handlers.get(&receiver.export.handler)?;
            Some((receiver, handler.exported_verb?))
        }) else {
            return Ok((self, Delivered::refused(ReasonClass::NotFound)));
        };
        let target = EventTarget {
            instance: call.instance,
            handler: verb.0,
            owning_row: None,
        };

        // From here on the event passes the checks of a direct call.
        let handler = receiver.export.handler;
        let required = verb_role(provider.plan.executable(), handler).unwrap_or(Role::Reader);
        let maker = delivery.maker();
        let session = delivery.session(maker.as_ref());
        // Missing limits cannot authorize a call as the person.
        if call.scope.needs_session() && session.is_none() {
            return Ok((self, Delivered::refused(ReasonClass::Unavailable)));
        }
        if let Some(peer) = session {
            if peer.verified.undecided(now())
                && let Some(limits) = peer.verified.limits()
            {
                return Ok((self, Delivered::Undecided(limits.clone())));
            }
            // The delegation has ended (IDENT-20).
            if !peer.active() {
                return Ok((self, Delivered::refused(ReasonClass::ENDED)));
            }
        }
        let role = match session {
            Some(peer) => peer.access(&self),
            None => self.core.role(actor),
        };
        let installed = self.installation(id, actor, row.plan)?;
        let Some(installed) = installed else {
            return Ok((self, Delivered::refused(ReasonClass::NotFound)));
        };
        // A read bound hides the instance, as it does from a direct call.
        if session.is_some_and(|peer| self.readable_instance(peer, id, None).is_none()) {
            return Ok((self, Delivered::refused(ReasonClass::NotFound)));
        }
        if let Some(peer) = session
            && let Err(class) = self.verb_access(peer, verb.0, provider.plan.executable())
        {
            return Ok((self, Delivered::refused(class)));
        }
        if role.is_none_or(|role| role < required) || !self.core.admits_verb(actor, Some(required))
        {
            let class = match session {
                Some(peer) => peer.missing_role(&self, required),
                None => ReasonClass::missing_role(role, required),
            };
            return Ok((self, Delivered::refused(class)));
        }
        if !receiver.fits {
            let answer = Answer::unchanged(Disposition::PlanChanged);
            return Ok((self, Delivered::Answered(answer)));
        }
        let cap = session.map_or(Role::Owner, |peer| peer.verified.cap());
        if admitted.is_none() {
            let Ok(slot) = charge(cap) else {
                return Ok((self, Delivered::Full));
            };
            *admitted = Some(slot);
        }
        let interface = &installed.plan.interface;
        if settings.requires_review(installed.hash, &installed.plan, handler)
            || interface.trusted_actions.contains_key(&handler)
        {
            return Ok((self, Delivered::refused(ReasonClass::Evidence)));
        }
        let registry = self.application.effects.clone();
        let acting = Acting {
            principal: actor,
            role,
            delegated: session.is_some_and(|peer| peer.session.acts_for),
        };
        if let Err(class) = self.system_admits(row.plan, verb.0, acting) {
            return Ok((self, Delivered::refused(class)));
        }
        let mut labels = LabelDictionary::new();
        let received = receiver.arguments;
        let mut external = BTreeMap::new();
        let argument = call.argument(
            &source.plan,
            &provider.plan,
            received,
            self.core.space_id(),
            &mut external,
            &mut labels,
        );
        let Some(argument) = argument else {
            return Ok((self, Delivered::refused(ReasonClass::Invalid)));
        };
        let Value::Record(fields) = &*argument.value else {
            return Ok((self, Delivered::refused(ReasonClass::Invalid)));
        };
        if let Some(release) = settings.supplied.proposals(row.plan)
            && release.propose == Some(verb.0)
            && !release
                .delegate
                .and_then(|field| fields.get(&field))
                .is_some_and(|key| {
                    matches!(&*key.value, Value::Text(key) if call.session_key.as_deref().is_some_and(|name| *key == name.into()))
                })
        {
            let refused = ReasonClass::Unsupported(Unsupported::Proposal);
            return Ok((self, Delivered::refused(refused)));
        }
        self = self.prepare_actor(actor, call.instance, &installed, settings)?;
        if reads_home(&installed.plan) {
            let (mut store, resume) = self.core.pause_rows()?;
            self.application.homes.prepare_labels(
                actor,
                session.map(|peer| &peer.verified),
                &mut store,
            )?;
            self.core = resume(store)?;
        }
        let own;
        let caller = match session {
            Some(session) => session,
            None => {
                let Ok(peer) = Peer::detached(actor) else {
                    return Ok((self, Delivered::refused(ReasonClass::Unavailable)));
                };
                own = peer;
                &*own
            }
        };
        self = self.with_ingress()?;
        let time = self.application.sequencing.event_time(self.core.store())?;
        let entry = match self
            .application
            .reserved()?
            .admit(
                actor,
                target,
                Some(delivery.key.to_vec()),
                call.admitted_at_ms,
                now() as i64,
            )?
            .ok_or("Missing ingress reservation")?
        {
            Admission::New(entry) => entry,
            Admission::Refused(_) => {
                return Ok((self, Delivered::refused(ReasonClass::Expired)));
            }
            Admission::Redelivery { .. } | Admission::InFlight { .. } => {
                return Err("Unexpected call admission".into());
            }
        };
        let mut seed = [0; 32];
        getrandom::fill(&mut seed)?;
        let queued = entry.queue(row.plan.0, vec![], None, time, seed);
        let execution = self.execution();
        let prepared = execution.run(
            Input::Call(&Received {
                session: caller,
                key: &delivery.key,
                session_key: call.session_key.as_deref(),
                argument: &argument,
                external: &external,
                labels: &labels,
            }),
            &installed,
            call.instance,
            handler,
            &queued,
            &registry,
        );
        let over_day = execution.over_day.get();
        // A busy space or conflicting cuts need a fresh evaluation.
        let busy = self.notes.busy_sources.borrow().first().copied();
        if let Some(space) = busy {
            let served = self.missed_local_sources();
            self.application.reserved()?.release(&entry);
            let delivered = if served {
                Delivered::Needs(space)
            } else {
                Delivered::refused(ReasonClass::Unavailable)
            };
            return Ok((self, delivered));
        }
        let (mut overlay, requests, mut effects) = match prepared {
            Ok(prepared) => prepared,
            Err(
                class @ (ReasonClass::Invalid | ReasonClass::NotFound | ReasonClass::Unavailable),
            ) => {
                self.application.reserved()?.release(&entry);
                return Ok((self, Delivered::refused(class)));
            }
            Err(class) => (
                EventOverlay::new(receipt(
                    self.generation,
                    &delivery.key,
                    Disposition::Refused {
                        reason: budget_reason(class, over_day),
                    },
                    false,
                )),
                vec![],
                Effects::default(),
            ),
        };
        if self.core.role(actor) == Some(Role::Sender) {
            overlay.sender_limits = Some(settings.sender_limits());
        }
        effects.writer = call.provenance.clone();
        effects.creator_delegate = call.delegate;
        let others = effects.others().map(|(id, _)| *id).collect::<Vec<_>>();
        let person = (actor, maker.as_deref());
        let mut issues = causes_rules(&overlay, &requests, &effects)
            && self.stage_issues(&queued, person, call.instance, &installed, &mut overlay)?;
        for (target, plan) in effects.others() {
            if *target != call.instance {
                issues |= self.stage_issues(&queued, person, *target, plan, &mut overlay)?;
            }
        }
        issues |= self.stage_created_issues(&queued, person, &effects, &mut overlay)?;
        if !requests.is_empty() {
            RuleWriter::new(actor, person.1).awaits(self.core.store(), &queued)?;
        }
        effects.received = true;
        let mut prepared = (overlay, requests, effects);
        let mut writer = RuleWriter::new(actor, session);
        writer.proof = call.provenance.clone();
        if issues {
            let bytes = issues::continuation(&writer, None, call.depth + 1)?;
            for firing in &prepared.0.rule_firings {
                if ISSUE_SCANS.contains(&firing.rule) {
                    prepared
                        .2
                        .continuations
                        .push((firing.ingress, bytes.clone()));
                }
            }
        }
        Dispatch::prepare(
            self.generation,
            Sender {
                writer,
                key: call.session_key.clone(),
                delegate: call.delegate,
                depth: call.depth + 1,
            },
            target,
            &queued,
            (time, now() as i64),
            None,
            false,
            &mut prepared,
        )?;
        let previous_members = self.core.membership_position();
        let report;
        (self, report, _) =
            self.commit_alone(Some(&installed.plan), queued, prepared, settings, None)?;
        if self.core.membership_position() > previous_members || self.core.deleted() {
            let mut frames = BTreeMap::new();
            let mut ended = Vec::new();
            self =
                self.after_membership(caller, settings, previous_members, &mut frames, &mut ended)?;
            self.release_frames(
                [],
                frames,
                true,
                None,
                if ended.is_empty() {
                    Publication::Merge
                } else {
                    Publication::DepartedWithWrites(caller.id, ended)
                },
            )?;
        }
        self.application.pending |= !report.outbox.is_empty();
        if !report.changed.is_empty() {
            // A rule watching this space counts the crossing too (VIEW-70).
            if let Some(directory) = self.application.directory.upgrade() {
                let mut chains = directory.chains.lock().unwrap();
                chains
                    .entry(self.application.space_id)
                    .or_default()
                    .fired(call.depth + 1);
            }
            self.publish_response(call.instance)?;
            for other in others {
                self.publish_response(other)?;
            }
        }
        if issues {
            (self, _) = self.drain_issues(maker.as_deref(), settings)?;
        }
        let Some((_, EventOutcome::Invocation { receipt, .. })) =
            report.outcomes.into_iter().last()
        else {
            return Err("Missing call receipt".into());
        };
        let answer = self.answer((actor, session), &target.encode(), *receipt)?;
        Ok((self, Delivered::Answered(answer)))
    }

    /// Reduces an outcome to what the person who made the call may learn, or the
    /// limited session that made it.
    fn answer(
        &self,
        (actor, session): (PrincipalId, Option<&Peer>),
        target: &[u8],
        mut receipt: call::Outcome,
    ) -> HostResult<Answer> {
        // The caller learns the disposition alone. Keep its stored label
        // before delivery assigns an entry in the session dictionary.
        let observation = receipt
            .observation
            .as_ref()
            .map(|o| o.disposition_label().unwrap_or_else(|| o.label.clone()));
        self.application.receipts.deliver_to(
            self.core.store(),
            (actor, session.map(|peer| &peer.verified)),
            target,
            &mut receipt,
        )?;
        // Even a refusal without detail can depend on a private row.
        let observation =
            observation.filter(|_| !matches!(receipt.disposition, Disposition::Undisclosed));
        Ok(match receipt.disposition {
            Disposition::Committed { .. } => Answer {
                refusal: None,
                unknown: false,
                observation,
            },
            Disposition::Refused { reason } => Answer {
                observation,
                ..Answer::refused(reason.class())
            },
            // This space can have lost the plan of the call after the verb ran,
            // so a changed plan does not say that it did not run.
            hidden => Answer {
                unknown: hidden != Disposition::Fault,
                observation,
                ..Answer::unchanged(hidden)
            },
        })
    }

    /// Records the outcome of a call, removes the call in the same batch and
    /// answers the sessions that wait for it.
    pub(in crate::directory) fn settle_call(
        mut self,
        delivery: Delivery,
        answer: Answer,
        settings: &CreationPolicy,
    ) -> HostResult<Self> {
        let Delivery {
            first,
            sequence,
            call,
            ..
        } = delivery;
        let retry = call.retry();
        let cause = Cause {
            principal: PrincipalId(call.principal),
            target: &content_hash(&call.target().encode()),
            event: &call.event,
        };
        let previous = self
            .reader
            .borrow_mut()
            .read(|s| table::previous(s, cause, first))?;
        let bytes = persistence::encode(&answer)?;
        if previous.is_none() || call.committed || call.depth > 0 {
            // A rule, a response, a merge and a receiving verb commit their
            // own outcomes. Only the receipts of their calls are left.
            let (mut store, resume) = self.core.pause_rows()?;
            store.write(|w| {
                table::answer(w, first, sequence, &bytes, now() as i64)?;
                table::remove(w, sequence, answer.unknown)
            })?;
            self.core = resume(store)?;
            self.application.calls.routes = self
                .reader
                .borrow_mut()
                .read(table::routes)?
                .into_iter()
                .collect();
            if previous.is_some() {
                self.application.calls.waiting.remove(&first);
                self.application.receipts.settled(&retry);
            }
            return Ok(self);
        }
        let mut answers = previous.unwrap_or_default();
        answers.push((sequence, bytes.clone()));
        answers.sort_unstable_by_key(|(sequence, _)| *sequence);
        let mut answer = Answer {
            refusal: None,
            unknown: false,
            observation: None,
        };
        for (_, bytes) in answers {
            let next: Answer = persistence::decode(&bytes)?;
            answer.unknown |= next.unknown;
            answer.observation = join(answer.observation, next.observation)?;
            if answer.refusal.is_none() || matches!(next.refusal, Some(Disposition::Undisclosed)) {
                answer.refusal = next.refusal;
            }
        }
        self = self.with_ingress()?;
        let time = self.application.sequencing.event_time(self.core.store())?;
        // The event passed admission when it made the call.
        let admission = self
            .application
            .reserved()?
            .admit(
                PrincipalId(call.principal),
                call.target(),
                Some(call.event.clone()),
                call.created_at_ms,
                call.admitted_at_ms,
            )?
            .ok_or("Missing ingress reservation")?;
        let mut callers = Vec::new();
        let mut author = None;
        let waiting = self
            .application
            .calls
            .waiting
            .remove(&first)
            .unwrap_or_default();
        let recovery = waiting.recovery;
        for mut caller in waiting.callers {
            let Some((peer, message, edits)) = caller.take() else {
                continue;
            };
            if let Some(edits) = edits.and_then(|edits| {
                self.resume_in_called(&peer, call.caller, first, &edits);
                edits.resume(self.engine.as_mut(), &peer, call.caller, first)
            }) {
                author = Some(Author {
                    peer: peer.clone(),
                    message: message.clone(),
                    edits,
                });
            }
            callers.push((
                peer,
                message,
                caller.opened,
                std::mem::take(&mut caller.not_kept),
            ));
        }
        let mut frames = BTreeMap::new();
        let outcome = match admission {
            Admission::New(entry) => {
                let signed = call.signed();
                let mut outcome = EventOutcome::decode(&call.receipt)?;
                let EventOutcome::Invocation { receipt, applied } = &mut outcome else {
                    return Err("Missing call receipt".into());
                };
                receipt.generation = self.generation;
                if let Some(refusal) = answer.refusal {
                    if !matches!(receipt.disposition, Disposition::Undisclosed) {
                        receipt.disposition = refusal;
                    }
                    *applied = false;
                } else if let Disposition::Committed { positions, .. } = &mut receipt.disposition {
                    positions.space = self
                        .reader
                        .borrow_mut()
                        .read(|s| Ok(s.image_positions()?.space_position))?;
                }
                if !matches!(receipt.disposition, Disposition::Committed { .. }) {
                    author = None;
                }
                let unknown = !*applied && answer.unknown;
                if *applied && let Some(review) = call.review {
                    for (peer, ..) in &callers {
                        if let Ok(mut reviews) = peer.reviews.lock() {
                            reviews.remove(&crate::auth::hex(&review));
                        }
                    }
                }
                let mut made = receipt.observation.take().map(|o| *o);
                if let Some(label) = answer.observation {
                    let called = ObservationLabel { id: 0, label };
                    match &mut made {
                        Some(own) => own.with_call(&called),
                        None => made = Some(called),
                    }
                }
                outcome.record_invocation(made);
                let queued = entry.queue(call.plan, call.arguments, call.evidence, time, call.seed);
                let mut effects = Effects::default();
                effects.basis = call.basis;
                effects.settles = Some(Settled {
                    first,
                    answer: bytes,
                    sequence,
                    signed,
                    unknown,
                });
                effects.writer = call.provenance;
                let mut overlay = EventOverlay::new(outcome);
                // A space that was restored can have the review of a call that
                // committed before, and settle the call again.
                if overlay.commit_decision.applied()
                    && let Some(claim) = call.review
                    && !consumed(self.core.store(), claim)?
                {
                    overlay
                        .plane_records
                        .push(PlaneRecord::ConsumedClaim { claim });
                }
                let report;
                (self, report, frames) = self.commit_alone(
                    None,
                    queued,
                    (overlay, vec![], effects),
                    settings,
                    author.as_mut(),
                )?;
                let outcome = report.outcomes.into_iter().last().map(|(_, o)| o);
                if let Some(EventOutcome::Invocation { receipt, .. }) = &outcome
                    && matches!(receipt.disposition, Disposition::Committed { .. })
                    && let Some(pending) = recovery
                    && self
                        .application
                        .receipts
                        .call_always_shown(self.core.store(), call.caller)?
                {
                    pending.publish();
                }
                outcome
            }
            Admission::Redelivery { outcome, .. } => {
                author = None;
                let (mut store, resume) = self.core.pause_rows()?;
                store.write(|w| {
                    table::answer(w, first, sequence, &bytes, now() as i64)?;
                    table::remove(w, sequence, false)
                })?;
                self.core = resume(store)?;
                Some(EventOutcome::decode(&outcome)?)
            }
            Admission::Refused(_) | Admission::InFlight { .. } => {
                return Err("Unexpected call admission".into());
            }
        };
        let Some(EventOutcome::Invocation { receipt, .. }) = outcome else {
            return Err("Missing call receipt".into());
        };
        self.application.receipts.settled(&retry);
        let routes = self.reader.borrow_mut().read(table::routes)?;
        self.application.calls.routes = routes.into_iter().collect();
        let mut replies = Vec::new();
        for (peer, message, opened, not_kept) in callers {
            let mut receipt = receipt.clone();
            if matches!(receipt.disposition, Disposition::Committed { .. }) {
                receipt.not_kept = not_kept;
            }
            let mut outcome = Outcome::Receipt(receipt);
            self.application
                .filter_receipt(self.core.store(), &peer, &message, &mut outcome)?;
            self.name_lost_fields(&peer, &mut outcome)?;
            if opened {
                self.open_reply(&peer, &mut outcome);
            }
            let reply = crate::protocol::EventOutcome {
                client_event_id: message.client_event_id.clone(),
                kind: outcome,
            };
            replies.push((peer, reply));
        }
        let edited = author.is_some();
        let publication = match author {
            Some(Author {
                peer,
                message,
                edits,
            }) => {
                if let Some(mounted) = edits.mounted.and_then(|mounted| mounted.upgrade()) {
                    mounted
                        .lock()
                        .expect("live controls")
                        .write(edits.values, Some(first));
                    if let Some(kept) = edits.returned {
                        self.give_back(&peer, &kept, Some(&mounted));
                    }
                }
                let origin = peer.verified.delivery_origin(&message, true);
                if edits.others.is_empty() {
                    Publication::Session(call.caller, origin)
                } else {
                    // A called instance can have a page of its own in this session.
                    let person = Some(PrincipalId(call.principal));
                    Publication::Application(call.caller, edits.others, origin, person)
                }
            }
            None => Publication::Private,
        };
        let replies = replies
            .iter()
            .map(|(peer, reply)| (peer.as_ref(), reply.clone()));
        self.release_frames(replies, frames, edited, None, publication)?;
        Ok(self)
    }

    /// Commits one event in which no session takes part. The changes of
    /// `author` take effect with it. Returns the rows that the space's engine
    /// releases to the author's page, to be sent with the outcome.
    fn commit_alone(
        mut self,
        plan: Option<&ExecutablePlan>,
        queued: QueuedEvent,
        (overlay, requests, effects): Prepared,
        settings: &CreationPolicy,
        author: Option<&mut Author>,
    ) -> HostResult<(Self, BatchReport, BrowserFrames)> {
        let registry = self.application.effects.clone();
        let rows_alone = effects.space_changes.is_empty()
            && effects.removed_owners.is_empty()
            && effects.external.is_empty()
            && effects.patterns.is_empty()
            && effects.children.is_empty();
        let settles = effects.settles.as_ref().map(|settled| settled.first);
        let refusable = settles.is_none();
        let received = effects.received;
        let mut decision = overlay.commit_decision.clone();
        // The restore journal keeps a used review used in an older backup.
        let consumes = !overlay.plane_records.is_empty();
        let (mut store, resume) = self.core.pause_rows()?;
        let guard = consumes
            .then(|| Journal::begin(&mut self.application.journal, &store))
            .transpose()?;
        let sequencing = &mut self.application.sequencing;
        let (report, sent) = match super::commit_batch(
            None,
            None,
            &mut store,
            sequencing,
            &registry,
            plan,
            queued.clone(),
            (overlay, requests, effects),
            None,
        ) {
            Err(binding::Error::WalBudgetExceeded) if refusable => {
                decision.refuse(RefusalReason::CommitPages);
                let mut effects = Effects::default();
                effects.received = received;
                let refused = (EventOverlay::new(decision), vec![], effects);
                (
                    commit(
                        &mut store, sequencing, &registry, plan, queued, refused, None,
                    )?,
                    None,
                )
            }
            report => report?,
        };
        if consumes {
            let batch = report.durable.batch;
            Journal::append(&mut self.application.journal, &store, batch)?;
        }
        let mut combine = BTreeSet::new();
        let mut origin = DeliveryOrigin::Other;
        if let Some(Author {
            peer,
            message,
            edits,
        }) = author
        {
            if !self.application.receipts.always_shown(&store, message)? {
                edits.returned = None;
            }
            let session = std::mem::take(&mut *edits.session.lock().expect("waiting values"));
            Self::leave_values(
                &mut self.engine,
                &self.application,
                peer,
                (message.instance.as_slice().try_into()?, edits.plan),
                (report.durable.batch, settles),
                (Some(&edits.values), edits.returned.clone()),
                session,
            )?;
            combine.insert(peer.id);
            origin = peer.verified.delivery_origin(message, true);
        }
        let (mut store, frames) = Self::install_batch_for(
            &mut self.engine,
            &mut self.application,
            store,
            &report,
            None,
            combine,
            origin,
        )?;
        self.application.replenish(&mut store)?;
        if rows_alone {
            self.core = resume(store)?;
        } else {
            // A created instance can bring the assets of its plan.
            self.application.plans.forget_roots();
            self.core = SpaceInstance::open(store, settings.sender_role)?;
            settings.configure(&mut self.core);
        }
        if let Some(previous) = guard {
            Journal::complete(&mut self.application.journal, previous);
        }
        if let Some(sent) = sent {
            self.sent(&sent);
        }
        Ok((self, report, frames))
    }
}

/// Whether an event that committed in this space used a review.
fn consumed(store: &Store, id: [u8; 32]) -> HostResult<bool> {
    let labels = LabelStore::open(store).map_err(|_| "Cannot load claims")?;
    Ok(labels.is_consumed(&ConsumedClaim { class: 0, id }))
}

/// Labels an outcome that depends on what both handlers read.
fn join(first: Option<Label>, second: Option<Label>) -> HostResult<Option<Label>> {
    let (Some(first), Some(second)) = (&first, &second) else {
        return Ok(first.or(second));
    };
    let mut labels = LabelDictionary::new();
    let first = labels.intern(first.clone())?;
    let second = labels.intern(second.clone())?;
    let joined = labels.join_ids(&first, &second)?;
    let shape = labels.resolve(&joined)?;
    Ok(bindings::portable(shape))
}

impl Shared {
    /// A new address needs a turn on this server. Other addresses also
    /// need a registration.
    fn hosts(&self, space: SpaceId, creating: bool) -> Result<(), ReasonClass> {
        use crate::directory::create::{Registration, read_registration};
        let _permit = self.admit_local(space).map_err(|refusal| match refusal {
            GateRefusal::GateClosed { current: None } => ReasonClass::NotFound,
            _ => ReasonClass::Unavailable,
        })?;
        match read_registration(&self.space_root(space), space) {
            Ok(Registration::Active { .. }) => Ok(()),
            Ok(Registration::Unknown) if creating => Ok(()),
            Ok(Registration::Deleted | Registration::Unknown) => Err(ReasonClass::NotFound),
            Ok(Registration::Fenced) | Err(_) => Err(ReasonClass::Unavailable),
        }
    }
}

#[test]
fn qualifying_a_handle_requires_its_address_and_preserves_its_label() {
    let (_, compiled) = crate::directory::remote::tests::compile(
        r#"
import {handler,pattern,type PatternState,type InstanceRef} from "@commonfabric/pattern-language";
type State = {saved?: InstanceRef<{}>};
const keep = handler<{page:InstanceRef<{}>},State>(({page},s)=>{s.saved=page;});
export const Shelf = pattern((s:PatternState<State>)=>({keep:keep(s)}));
"#,
    );
    let plan = decode_executable(&compiled.plan_bytes).unwrap();
    let handler = plan
        .handlers
        .values()
        .find(|h| h.exported_verb.is_some())
        .unwrap();
    let TypeDef::Row { fields } = &plan.types[handler.argument_row_type.0 as usize] else {
        panic!("Expected a verb argument row");
    };
    let ty = fields.values().next().unwrap();
    let mut labels = LabelDictionary::new();
    let mut sent = authored(PrincipalId([2; 32]));
    sent.confidentiality = vec![vec![commonfabric_core_kernel::Atom::User(did(&[3; 32]))]];
    let id = Id::from_bytes([4; 32]);
    let mut field = Argument {
        wrapped: false,
        value: Some(Stored::Ref(*id.as_bytes())),
        labels: vec![sent.clone()],
        instances: Addresses::new(),
    };
    let mut external = BTreeMap::new();
    let here = [5; 32];
    assert!(
        field
            .restore(&plan, ty, here, &mut external, &mut labels)
            .is_none()
    );
    assert!(external.is_empty());
    let target = ExternalInstance {
        space: [6; 32],
        instance: id,
    };
    field
        .instances
        .insert(*id.as_bytes(), (target.space, *id.as_bytes()));
    let queued = persistence::encode(&field).unwrap();
    let field: Argument = persistence::decode(&queued).unwrap();
    let page = field
        .restore(&plan, ty, here, &mut external, &mut labels)
        .unwrap();
    assert_eq!(
        *page.value,
        Value::Reference(Reference::Handle(target.handle()))
    );
    assert_eq!(external[&target.handle()], target);
    assert_eq!(client::views::portable(&labels, &page.label).unwrap(), sent);
}

#[test]
fn missing_arguments_differ_from_unavailable_and_plan_local_values() {
    let labels = LabelDictionary::new();
    let datum = |value| Datum::new(value, labels.public());
    assert_eq!(argument_handles(&datum(Value::Undefined)), Ok(0));
    let row = RowKey {
        relation: RelationId(1),
        id: Id::from_bytes([1; 32]),
    };
    for value in [
        Value::Reference(Reference::Row(row.clone())),
        Value::Reference(Reference::Field {
            row,
            field: FieldId(2),
            writable: false,
        }),
        Value::Reason(UnavailableReason::Syncing),
        Value::Vector {
            origin: VectorOrigin::Model { digest: [3; 32] },
            components: vec![Component::new(0.25).unwrap()],
        },
    ] {
        let nested = datum(Value::Array(vec![datum(value)]));
        assert_eq!(
            argument_handles(&nested),
            Err(ReasonClass::Unsupported(Unsupported::Argument))
        );
    }
}

#[test]
fn only_a_resolved_instance_in_another_space_is_an_outgoing_target() -> HostResult<()> {
    use crate::{
        directory::{
            CreationPolicy, Directory,
            routing::tests::{connect, create_space},
        },
        lifecycle::Deployment,
    };
    use commonfabric_core_identity::SigningKey;

    let host = Deployment::new(SigningKey::from_seed(&[1; 32]), Default::default())?;
    let (_lease, peer, _output) = connect(&host);
    let root = tempfile::tempdir()?;
    let directory = Directory::open(
        root.path(),
        CreationPolicy {
            default: Some(1),
            ..Default::default()
        },
    )?;
    let (space, instance) = create_space(&directory, &peer)?;
    let mut turn = directory.shared.available(space).unwrap();
    turn.slot.wake(&directory.shared, space)?;
    let live = turn.slot.live.as_ref().unwrap();
    let execution = live.execution();
    let local = ExternalInstance {
        space,
        instance: Id::from_bytes(instance),
    };
    let other = ExternalInstance {
        space: [7; 32],
        ..local
    };
    let known = BTreeMap::from([(local.handle(), local), (other.handle(), other)]);
    assert_eq!(execution.outgoing_target(&known, local.instance), Ok(None));
    assert_eq!(execution.outgoing_target(&known, local.handle()), Ok(None));
    assert_eq!(
        execution.outgoing_target(&known, other.handle()),
        Ok(Some(other))
    );

    // A stored address that disagrees with its handle fails to decode.
    let db = rusqlite::Connection::open(live.core.store().path())?;
    db.execute(
        "INSERT INTO external_instances VALUES(?,?,?)",
        rusqlite::params![other.handle().as_bytes(), space, instance],
    )?;
    assert_eq!(
        execution.outgoing_target(&BTreeMap::new(), other.handle()),
        Err(ReasonClass::Unavailable)
    );
    Ok(())
}

#[test]
fn departure_releases_live_answers_even_while_a_rule_holds_the_peer() -> HostResult<()> {
    use crate::{directory::routing::tests::connect, lifecycle::Deployment};
    use commonfabric_core_identity::SigningKey;

    let host = Deployment::new(SigningKey::from_seed(&[1; 32]), Default::default())?;
    let (_lease, peer, _output) = connect(&host);
    let message = EventMessage {
        client_event_id: vec![1; 16],
        space: vec![2; 32],
        instance: vec![3; 32],
        plan: None,
        handler: 0,
        created_at_ms: 0.0,
        owning_row: None,
        arguments: vec![],
        session_values: vec![],
        dependencies: vec![],
        evidence: None,
        statement: vec![],
    };
    let mut caller = Caller::new(&peer, &message, None, false, vec![]).unwrap();
    assert!(caller.connected());
    let rule = peer.clone();
    peer.end_calls();
    drop(peer);
    assert!(!caller.connected());
    assert!(caller.take().is_none());
    assert!(Caller::new(&rule, &message, None, false, vec![]).is_none());
    assert!(rule.sent_calls.lock().unwrap().sent.is_empty());
    Ok(())
}
