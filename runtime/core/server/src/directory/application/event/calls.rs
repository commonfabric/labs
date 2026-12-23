//! Calls from an instance in one space to a verb of an instance in another.
//!
//! The commit that makes a call records it. The called space then runs it as
//! an event of its own, and a second batch in the calling space records the
//! outcome (XSPACE-9, XSPACE-10). [`crate::directory::calls`] takes these
//! steps and holds the turn of one space at a time.
use super::*;
use crate::{
    directory::{create::Shared, system, views::members_label},
    exec_core::Retry,
    interconnect::GateRefusal,
    persistence,
};
use commonfabric_core_exec::{
    Reference, World,
    across::supply::{Carried, Source, carried, receiver},
    client::views::Field,
    members::member_argument,
    runtime::Staged,
    space_instance::{Busy, QueueSlot},
};
use commonfabric_core_ir::bundle::content_hash;
use commonfabric_core_kernel::{IntegrityAtom, Label, LabelDictionary};
use commonfabric_core_store::{
    calls::{self as table, Cause},
    events::AdmissionConfig,
    instances::ExternalInstance,
    log::{LoggedSignature, RemoteBasisEntry},
    schema::Value as Stored,
};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeSet, sync::Weak};

/// The number of calls by one person that can wait in a space for an outcome
/// from one other space.
const WAITING_CALLS: usize = 32;

/// The calls this space made that have no outcome yet.
#[derive(Default)]
pub(in crate::directory) struct Calls {
    /// The spaces that a recorded call waits for, and who made it.
    pub routes: BTreeSet<(SpaceId, PrincipalId)>,
    /// The sessions to answer, by the sequence of the call. They are not
    /// durable. A client that reconnects sends its event or a query again.
    callers: BTreeMap<u64, Vec<Caller>>,
}

struct Caller {
    peer: Weak<Peer>,
    message: EventMessage,
    edits: Option<Edits>,
}

/// Changes to a view's session state by a handler that made a call. They
/// apply when the call commits.
pub(super) struct Edits {
    controls: super::super::bindings::State,
    values: super::super::Controls,
    plan: PlanHash,
}

impl Edits {
    pub(super) fn new(
        controls: super::super::bindings::State,
        values: super::super::Controls,
        plan: PlanHash,
    ) -> Self {
        Self {
            controls,
            values,
            plan,
        }
    }
}

/// A checked call that an event makes into another space.
#[derive(PartialEq)]
pub(in crate::directory::application) struct Outgoing {
    to: ExternalInstance,
    interface: InterfaceId,
    verb: VerbId,
    fields: BTreeMap<u32, Argument>,
    label: Label,
}

/// The call whose outcome a batch records.
pub(in crate::directory::application) struct Settled {
    pub sequence: u64,
    pub signed: Option<SignedBy>,
}

/// A field of a call's argument. Its labels hold integrity alone.
#[derive(PartialEq, Serialize, Deserialize)]
struct Argument {
    wrapped: bool,
    value: Option<Stored>,
    labels: Vec<Label>,
}

/// Everything that delivering a call and recording its outcome need once the
/// session that made it can be gone.
#[derive(Serialize, Deserialize)]
struct Call {
    /// The generation of the calling space when it recorded the call.
    generation: u64,
    #[serde(with = "serde_bytes")]
    principal: [u8; 32],
    /// The identifier of the session's key, which the called handler can read.
    session_key: String,

    // The event that made the call, as the log records it with the outcome.
    caller: [u8; 32],
    handler: u32,
    owning_row: Option<[u8; 32]>,
    #[serde(with = "serde_bytes")]
    event: Vec<u8>,
    created_at_ms: i64,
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

    // The verb to call, in terms of the caller's own contract.
    #[serde(with = "serde_bytes")]
    instance: [u8; 32],
    interface: u32,
    verb: u32,
    fields: BTreeMap<u32, Argument>,
    label: Label,
}

/// A recorded call on its way to the space it names.
pub(in crate::directory) struct Delivery {
    sequence: u64,
    /// Identifies the call in the called space, however often it is delivered.
    key: [u8; 32],
    call: Call,
    /// The plan that made the call, whose contract the argument follows.
    program: Option<super::super::compose::Program>,
}

impl Delivery {
    pub(in crate::directory) fn principal(&self) -> PrincipalId {
        PrincipalId(self.call.principal)
    }
}

/// What the called space tells the caller: whether the verb committed and, if
/// not, a class of reason that a direct call would show the same person.
pub(in crate::directory) struct Answer {
    refusal: Option<Disposition>,
    observation: Option<Label>,
}

impl Answer {
    pub(in crate::directory) fn refused(class: ReasonClass) -> Self {
        Self {
            refusal: Some(Disposition::Refused {
                reason: call::Reason::new(class),
            }),
            observation: None,
        }
    }
}

/// The event that a call becomes in the called space.
pub(in crate::directory::application) struct Received<'a> {
    pub key: &'a [u8],
    pub session_key: &'a str,
    pub argument: &'a Datum,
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
            observation: None,
            event: Some(event.to_vec()),
            request: None,
            generation,
            disposition,
        }),
        applied,
    }
}

/// Whether a value means the same in every space.
fn portable(datum: &Datum) -> bool {
    match &*datum.value {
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
        | Value::Enum(_) => true,
        Value::Some(value) | Value::Union { payload: value, .. } => portable(value),
        Value::Record(fields) => fields.values().all(portable),
        Value::Object(fields) => fields.iter().all(|(_, value)| portable(value)),
        Value::Array(items) | Value::Set(items) => items.iter().all(portable),
        Value::Map(entries) => entries.iter().all(|(k, v)| portable(k) && portable(v)),
        Value::Trusted(..)
        | Value::Blob(_)
        | Value::Upload(_)
        | Value::Opaque(_)
        | Value::Reference(_)
        | Value::Vector { .. }
        | Value::Reason(_) => false,
    }
}

fn wishes_home(input: &InputDef) -> bool {
    let wish = input.wish.as_ref();
    wish.is_some_and(|wish| wish.source == WishSource::Home)
}

fn reads_home(plan: &ExecutablePlan) -> bool {
    plan.inputs.values().any(wishes_home)
}

/// The part of a label that goes with a call. The ceiling of the call has
/// already admitted its confidentiality, and the called space gives stored
/// values its own. A certificate speaks for the plan that issued it, which
/// the called space has not reviewed. A session's input counts as written by
/// the person even where the calling view chose it, so that does not go along
/// either.
fn evidence(mut label: Label) -> Label {
    label.confidentiality.clear();
    label.integrity.retain(|atom| {
        !matches!(
            atom,
            IntegrityAtom::PolicyCertified { .. } | IntegrityAtom::AuthoredBy { .. }
        )
    });
    label
}

impl Execution<'_> {
    /// The instance of another space that a handle stored here names.
    pub(super) fn foreign_instance(
        &self,
        known: &BTreeMap<Id, ExternalInstance>,
        handle: Id,
    ) -> Option<ExternalInstance> {
        known.get(&handle).copied().or_else(|| {
            self.reader
                .borrow_mut()
                .read(|s| s.external_instance(handle))
                .ok()?
        })
    }

    /// What a call by a handler of `instance` can carry.
    fn carries(
        &self,
        plan: &ExecutablePlan,
        handler: HandlerId,
        instance: SpaceId,
    ) -> HostResult<Carried> {
        let id = Id::from_bytes(instance);
        let bound = self.reader.borrow_mut().read(|s| s.bindings(id))?;
        Ok(carried(plan, handler, bound.into_keys()))
    }

    /// Lets a handler return exports to the space it read them from: raises
    /// the ceiling of its calls to that space's readers. Returns the space,
    /// or `None` if the handler can also read exports from anywhere else.
    pub(super) fn admit_exports(
        &self,
        plan: &ExecutablePlan,
        handler: HandlerId,
        instance: SpaceId,
        world: &mut World,
        known: &BTreeMap<Id, ExternalInstance>,
        labels: &mut LabelDictionary,
    ) -> Option<SpaceId> {
        let calls = plan
            .handlers
            .get(&handler)?
            .effects
            .sends
            .iter()
            .filter_map(|target| match target {
                commonfabric_core_ir::plan::EventTarget::Member { interface, verb } => {
                    Some(Destination::Member(*interface, *verb))
                }
                _ => None,
            })
            .collect::<Vec<_>>();
        if calls.is_empty() {
            return None;
        }
        let providers = world
            .member_values
            .keys()
            .map(|(id, ..)| *id)
            .collect::<BTreeSet<_>>();
        let mut spaces = providers
            .into_iter()
            .map(|id| self.foreign_instance(known, id).map(|at| at.space));
        let space = spaces.next()??;
        if spaces.any(|other| other != Some(space))
            || self.carries(plan, handler, instance).ok()? != Carried::Exports
        {
            return None;
        }
        let ceiling = labels.intern(self.live?.audience(space)?).ok()?;
        for call in calls {
            world.destinations.insert(
                call,
                WritePolicy {
                    ceiling: ceiling.clone(),
                    integrity: None,
                },
            );
        }
        Some(space)
    }

    /// Checks a handler's only change as a call into another space. Returns
    /// `None` if it is not one. `exporter` is what [`Self::admit_exports`]
    /// returned, and `plain` is false for an event that also carries a review
    /// or a paired edit.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn outgoing(
        &self,
        input: Input<'_>,
        installed: &InstancePlan,
        handler: HandlerId,
        instance: SpaceId,
        changes: &[Staged],
        known: &BTreeMap<Id, ExternalInstance>,
        exporter: Option<SpaceId>,
        plain: bool,
        labels: &mut LabelDictionary,
    ) -> Result<Option<Outgoing>, ReasonClass> {
        let [entry] = changes else { return Ok(None) };
        let Change::SendMember(target, interface, verb, event) = &entry.change else {
            return Ok(None);
        };
        let Value::Reference(Reference::Handle(handle)) = *target.value else {
            return Ok(None);
        };
        let Some(to) = self.foreign_instance(known, handle) else {
            return Ok(None);
        };
        let (Some(live), Input::Verb(peer, _, _, Origin::Live(_))) = (self.live, input) else {
            return Err(ReasonClass::Policy);
        };
        if to.space == live.core.space_id() {
            return Ok(None);
        }
        if !plain
            || installed.branch.is_some()
            || self.request.is_some()
            || peer.session.acts_for
            || !peer.verified.unrestricted()
        {
            return Err(ReasonClass::Policy);
        }
        // A press releases the call itself. Data that its argument or its
        // conditions depend on is not released (§8.9.2).
        // SPEC-PENDING https://github.com/commonfabric/specs/pull/159
        let plan = &installed.plan;
        let carries = self.carries(plan, handler, instance);
        let released = match carries.map_err(|_| ReasonClass::Unavailable)? {
            Carried::Nothing => true,
            Carried::Exports => exporter == Some(to.space),
            Carried::Saved => false,
        };
        if !released {
            return Err(ReasonClass::Policy);
        }
        live.application
            .directory
            .upgrade()
            .ok_or(ReasonClass::Unavailable)?
            .hosts(to.space)?;
        let contract = plan
            .interface
            .requires
            .get(interface)
            .and_then(|contract| contract.verbs.get(verb))
            .ok_or(ReasonClass::Invalid)?;
        let (TypeDef::Row { fields: types }, Value::Record(values)) = (
            &plan.types[contract.argument_row_type.0 as usize],
            &*event.value,
        ) else {
            return Err(ReasonClass::Invalid);
        };
        let mut fields = BTreeMap::new();
        for (&slot, value) in values.iter() {
            let ty = types.get(&FieldId(slot)).ok_or(ReasonClass::Invalid)?;
            if !portable(value) {
                return Err(ReasonClass::Policy);
            }
            let packed = Field::pack(plan, ty, value, labels)?;
            fields.insert(
                slot,
                Argument {
                    wrapped: packed.wrapped,
                    value: packed.value,
                    labels: packed.labels.into_iter().map(evidence).collect(),
                },
            );
        }
        let label = labels
            .join_ids(&entry.label, &target.label)
            .and_then(|label| labels.join_ids(&label, &event.label))
            .map_err(|_| ReasonClass::Policy)?;
        let shape = labels.resolve(&label).map_err(|_| ReasonClass::Policy)?;
        Ok(Some(Outgoing {
            to,
            interface: *interface,
            verb: *verb,
            fields,
            label: evidence(Label {
                confidentiality: vec![],
                integrity: shape.integrity().to_vec(),
            }),
        }))
    }
}

impl Call {
    /// Builds the argument for the called verb from the caller's contract.
    fn argument(
        &self,
        source: &commonfabric_core_exec::VerifiedPlan,
        provider: &commonfabric_core_exec::VerifiedPlan,
        row: TypeId,
        labels: &mut LabelDictionary,
    ) -> Option<Datum> {
        let contract = source
            .interface
            .requires
            .get(&InterfaceId(self.interface))?
            .verbs
            .get(&VerbId(self.verb))?;
        let TypeDef::Row { fields: types } = &source.types[contract.argument_row_type.0 as usize]
        else {
            return None;
        };
        let mut values = PlanTable::new();
        for (&slot, field) in &self.fields {
            let packed = Field {
                wrapped: field.wrapped,
                reason: None,
                value: field.value.clone(),
                labels: field.labels.clone(),
                references: Default::default(),
            };
            let value = packed
                .restore(source, types.get(&FieldId(slot))?, labels)
                .ok()?;
            values.insert(slot, value);
        }
        let label = labels.intern(self.label.clone()).ok()?;
        member_argument(provider, row, &Datum::new(Value::Record(values), label)).ok()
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
        let mut callers = self.calls.callers.values().flatten();
        callers.any(|caller| caller.peer.strong_count() != 0)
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
    /// a call that waits. A handler that can make such a call takes only the
    /// reference to that instance.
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
        let Some(source) = receiver(&installed.plan, HandlerId(event.handler)) else {
            return false;
        };
        let possible = match &source {
            // The caller's Home can name an instance of any space.
            Source::Input(input, _) if wishes_home(&installed.plan.inputs[input]) => return true,
            Source::Event(..) => true,
            _ => {
                let mut reader = self.reader.borrow_mut();
                reader.read(|s| s.has_external_instances()).unwrap_or(false)
            }
        };
        let named = possible
            .then(|| self.named_instance(peer, event, instance, installed, source))
            .flatten();
        named.is_some_and(|id| {
            let homes = &self.application.homes;
            let person = peer.session.principal;
            self.execution()
                .foreign_instance(&BTreeMap::new(), id)
                .is_some()
                || homes.external(person, Some(&peer.verified), id).is_some()
        })
    }

    /// Whether an event could not read other spaces at one state, and this
    /// server serves all of those spaces.
    pub(super) fn missed_local_sources(&self) -> bool {
        let busy = self.application.busy_sources.borrow();
        let directory = self.application.directory.upgrade();
        !busy.is_empty()
            && directory.is_some_and(|directory| {
                busy.iter()
                    .all(|&space| directory.admit_local(space).is_ok())
            })
    }

    /// The handle that an event's handler finds at `source`.
    fn named_instance(
        &self,
        peer: &Peer,
        event: &EventMessage,
        instance: SpaceId,
        installed: &InstancePlan,
        source: Source,
    ) -> Option<Id> {
        use commonfabric_core_abi::Core;
        let handle = |value: &Datum| match &*value.value {
            Value::Reference(Reference::Handle(id)) => Some(*id),
            Value::Some(value) => match &*value.value {
                Value::Reference(Reference::Handle(id)) => Some(*id),
                _ => None,
            },
            _ => None,
        };
        let labels = LabelDictionary::new();
        let public = labels.public();
        if let Source::Event(_, field) = source {
            let arguments = Core::pending_arguments(&event.arguments, &public)?;
            let Value::Record(fields) = &*arguments.value else {
                return None;
            };
            return handle(fields.get(&field.0)?);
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
            labels,
            Some(super::super::cursor::Named::rows(relations)),
        )?;
        let column = match source {
            Source::Input(input, _) => state.policy.inputs.get(&input)?.clone(),
            Source::Field(field) => field,
            Source::Event(..) => return None,
        };
        // The page sends the session's fields with its event.
        let session = Core::session_inputs(&event.session_values, &public, &Default::default())?;
        if let Some((_, value)) = session
            .iter()
            .find(|((key, field), _)| key.relation == column.relation && *field == column.field)
        {
            return handle(value);
        }
        let mut rows = state.world.rows.iter();
        let (_, row) = rows.find(|(key, _)| key.relation == column.relation)?;
        handle(row.fields.get(&column.field)?)
    }

    /// Whether the called pattern reads the caller's Home space.
    pub(in crate::directory) fn call_reads_home(&self, delivery: &Delivery) -> HostResult<bool> {
        let id = Id::from_bytes(delivery.call.instance);
        let row = self.reader.borrow_mut().read(|s| s.instance(id))?;
        let program = match row {
            Some(row) => self.program(row.plan)?,
            None => None,
        };
        Ok(program.is_some_and(|program| reads_home(program.declaration().plan.executable())))
    }

    /// The readers of another space's unlabeled data, or `None` while it has
    /// no readers or cannot be opened.
    fn audience(&self, space: SpaceId) -> Option<Label> {
        let (turn, reserved) = self.acquire_source(space)?;
        let label = turn.slot.live.as_ref().map(|live| members_label(live));
        if reserved {
            self.application.sources.borrow_mut().insert(space, turn);
        }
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
        if self.application.calls.routes.is_empty() {
            return Ok(None);
        }
        let target = message.outcome_target().ok_or("Invalid invocation site")?;
        let cause = Cause {
            principal: peer.session.principal,
            target: &target,
            event: &message.client_event_id,
        };
        Ok(self
            .reader
            .borrow_mut()
            .read(|s| table::waiting(s, cause))?)
    }

    /// Adds the sender of a repeated event to the sessions that wait for the
    /// call it already made. Returns whether there is such a call.
    pub(super) fn await_call(&mut self, peer: &Peer, message: &EventMessage) -> HostResult<bool> {
        let Some(sequence) = self.waiting_call(peer, message)? else {
            return Ok(false);
        };
        let callers = self.application.calls.callers.entry(sequence).or_default();
        callers.retain(|caller| caller.peer.strong_count() != 0);
        if !callers
            .iter()
            .any(|caller| caller.peer.upgrade().is_some_and(|p| p.id == peer.id))
        {
            callers.push(Caller {
                peer: self.application.writer.clone(),
                message: message.clone(),
                edits: None,
            });
        }
        Ok(true)
    }

    /// Records a call. Its event has no outcome until the called space has
    /// answered.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn make_call(
        mut self,
        peer: &Peer,
        message: &EventMessage,
        queued: QueuedEvent,
        signed: Option<SignedBy>,
        call: Outgoing,
        (receipt, effects): (EventOutcome, Effects),
        edits: Option<Edits>,
    ) -> HostResult<(Self, Option<Outcome>)> {
        if !peer.active() || peer.verified.live(now()).is_err() {
            return Ok((self, Some(rejected(ReasonClass::Policy))));
        }
        if effects
            .membership
            .iter()
            .any(|basis| basis.check().is_none())
        {
            return Ok((self, Some(rejected(ReasonClass::Unavailable))));
        }
        let target = EventTarget {
            instance: message.instance.as_slice().try_into()?,
            handler: message.handler,
            owning_row: message
                .owning_row
                .as_deref()
                .map(TryInto::try_into)
                .transpose()?,
        };
        let (signer, signature) = signed
            .map(|proof| (proof.key.to_vec(), proof.signature))
            .unzip();
        let record = Call {
            generation: self.generation,
            principal: queued.principal,
            session_key: did(&peer.session.session_signing_key),
            caller: target.instance,
            handler: target.handler,
            owning_row: target.owning_row,
            event: message.client_event_id.clone(),
            created_at_ms: message.created_at_ms as i64,
            admitted_at_ms: queued.admitted_at_ms,
            plan: queued.plan_hash,
            arguments: queued.arguments,
            seed: queued.random_seed,
            signer,
            signature,
            basis: effects.basis,
            receipt: receipt.encode()?,
            instance: *call.to.instance.as_bytes(),
            interface: call.interface.0,
            verb: call.verb.0,
            fields: call.fields,
            label: call.label,
        };
        let bytes = persistence::encode(&record)?;
        let cause = Cause {
            principal: PrincipalId(record.principal),
            target: &content_hash(&target.encode()),
            event: &record.event,
        };
        let space = call.to.space;
        let (mut store, resume) = self.core.pause_rows()?;
        let sequence = store.write(|w| table::insert(w, cause, &space, &bytes, WAITING_CALLS))?;
        self.core = resume(store)?;
        let Some(sequence) = sequence else {
            return Ok((self, Some(rejected(ReasonClass::Budget))));
        };
        self.application.receipts.wait(record.retry());
        let calls = &mut self.application.calls;
        calls.routes.insert((space, cause.principal));
        calls.callers.insert(
            sequence,
            vec![Caller {
                peer: self.application.writer.clone(),
                message: message.clone(),
                edits,
            }],
        );
        Ok((self, None))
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
        Ok(Some(Delivery {
            sequence: pending.sequence,
            key,
            program: self.program(PlanHash(call.plan))?,
            call,
        }))
    }

    fn program(&self, hash: PlanHash) -> HostResult<Option<super::super::compose::Program>> {
        let Some(files) = self
            .reader
            .borrow_mut()
            .read(|s| s.source_bundle(hash))?
            .and_then(|bundle| bundle.files)
        else {
            return Ok(None);
        };
        let assets = self.application.assets(self.core.store(), hash)?;
        Ok(super::super::compose::Program::installed(
            assets,
            hash,
            &files.lock,
        ))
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
            return self
                .answer(delivery.principal(), &target, outcome)
                .map(Some);
        }
        let kept = AdmissionConfig::default().retry_window_ms;
        let expires = delivery.call.admitted_at_ms.saturating_add_unsigned(kept);
        Ok((expires < now() as i64).then(|| Answer::refused(ReasonClass::Expired)))
    }

    /// Runs a call that another space recorded, under the access its caller
    /// has here now. [`Self::settled_call`] has found no earlier outcome.
    /// `charge` takes a place in this space's queue if the caller's rate here
    /// admits one more event. The call keeps the place until it has run.
    pub(in crate::directory) fn receive_call(
        mut self,
        delivery: &Delivery,
        settings: &CreationPolicy,
        charge: impl FnOnce() -> Result<QueueSlot, Busy>,
    ) -> HostResult<(Self, Answer)> {
        let call = &delivery.call;
        let actor = delivery.principal();
        let id = Id::from_bytes(call.instance);
        let Some(source) = &delivery.program else {
            let answer = Answer {
                refusal: Some(Disposition::PlanChanged),
                observation: None,
            };
            return Ok((self, answer));
        };
        let row = self.reader.borrow_mut().read(|s| s.instance(id))?;
        let row = row.filter(|_| self.core.live_instance(id));
        let program = match &row {
            Some(row) => self.program(row.plan)?,
            None => None,
        };
        let (Some(row), Some(program)) = (row, program) else {
            return Ok((self, Answer::refused(ReasonClass::NotFound)));
        };
        let provider = program.declaration();
        let source = source.declaration();
        let export = provider.receiver(&source, InterfaceId(call.interface), VerbId(call.verb));
        let Some((export, verb)) = export.ok().and_then(|export| {
            let verb = provider.plan.handlers.get(&export.handler)?.exported_verb?;
            Some((export, verb))
        }) else {
            return Ok((self, Answer::refused(ReasonClass::NotFound)));
        };
        let target = EventTarget {
            instance: call.instance,
            handler: verb.0,
            owning_row: None,
        };

        // From here on the event passes the checks of a direct call.
        let handler = export.handler;
        let required = verb_role(provider.plan.executable(), handler);
        let role = self.core.role(actor);
        let installed = installation(&mut self.reader.borrow_mut(), id, actor, row.plan)?;
        let Some(installed) = installed else {
            return Ok((self, Answer::refused(ReasonClass::NotFound)));
        };
        if role.is_none_or(|role| role < required) || !self.core.admits_verb(actor, Some(required))
        {
            let class = if required == Role::Owner && role.is_some_and(Role::can_write) {
                ReasonClass::Policy
            } else {
                ReasonClass::NotFound
            };
            return Ok((self, Answer::refused(class)));
        }
        let Ok(_slot) = charge() else {
            return Ok((self, Answer::refused(ReasonClass::Budget)));
        };
        let interface = &installed.plan.interface;
        if settings.requires_review(&installed, handler)
            || interface.trusted_actions.contains_key(&handler)
        {
            return Ok((self, Answer::refused(ReasonClass::Evidence)));
        }
        let registry = self.application.effects.clone();
        if system::standalone(row.plan)
            || row.plan == system::HOME_ROOT.hash()
            || row.plan == system::PROFILE_ROOT.hash()
            || registry.harness_target(call.instance).is_some()
            || !installed.plan.effects.is_empty()
        {
            return Ok((self, Answer::refused(ReasonClass::Policy)));
        }
        let mut labels = LabelDictionary::new();
        let Some(argument) = call.argument(
            &source.plan,
            &provider.plan,
            export.argument_row_type,
            &mut labels,
        ) else {
            return Ok((self, Answer::refused(ReasonClass::Invalid)));
        };
        self = self.prepare_actor(actor, call.instance, &installed, settings)?;
        if reads_home(&installed.plan) {
            let (mut store, resume) = self.core.pause_rows()?;
            self.application
                .homes
                .prepare_labels(actor, None, &installed.plan, &mut store)?;
            self.core = resume(store)?;
        }
        self = self.with_ingress()?;
        let time = (now() / 1000 * 1000) as i64;
        let entry = match self
            .application
            .reserved()?
            .admit(
                actor,
                target,
                Some(delivery.key.to_vec()),
                call.admitted_at_ms,
                time,
            )?
            .ok_or("Missing ingress reservation")?
        {
            Admission::New(entry) => entry,
            Admission::Refused(_) => {
                return Ok((self, Answer::refused(ReasonClass::Expired)));
            }
            Admission::Redelivery { .. } | Admission::InFlight { .. } => {
                return Err("Unexpected call admission".into());
            }
        };
        let mut seed = [0; 32];
        getrandom::fill(&mut seed)?;
        let queued = entry.queue(row.plan.0, vec![], None, time, seed);
        let prepared = self.execution().run(
            Input::Call(&Received {
                key: &delivery.key,
                session_key: &call.session_key,
                argument: &argument,
                labels: &labels,
            }),
            &installed,
            call.instance,
            handler,
            &queued,
            &registry,
        );
        let (mut overlay, requests, effects) = match prepared {
            Ok(prepared) => prepared,
            Err(
                class @ (ReasonClass::Invalid | ReasonClass::NotFound | ReasonClass::Unavailable),
            ) => {
                self.application.reserved()?.release(&entry);
                return Ok((self, Answer::refused(class)));
            }
            Err(class) => (
                EventOverlay::new(receipt(
                    self.generation,
                    &delivery.key,
                    Disposition::Refused {
                        reason: call::Reason::new(class),
                    },
                    false,
                )),
                vec![],
                Effects::default(),
            ),
        };
        if role == Some(Role::Sender) {
            overlay.sender_limits = Some(settings.sender_limits());
        }
        let issues = self.stage_issues(&queued, None, call.instance, &installed, &mut overlay)?;
        let report;
        (self, report) = self.commit_alone(
            Some(&installed.plan),
            queued,
            (overlay, requests, effects),
            settings,
        )?;
        self.application.pending |= !report.outbox.is_empty();
        if !report.changed.is_empty() {
            self.publish_response(call.instance)?;
        }
        if issues {
            (self, _) = self.drain_issues(None, settings)?;
        }
        let Some((_, EventOutcome::Invocation { receipt, .. })) =
            report.outcomes.into_iter().last()
        else {
            return Err("Missing call receipt".into());
        };
        let answer = self.answer(actor, &target.encode(), *receipt)?;
        Ok((self, answer))
    }

    /// Reduces an outcome to what the person who made the call may learn.
    fn answer(
        &self,
        actor: PrincipalId,
        target: &[u8],
        mut receipt: call::Outcome,
    ) -> HostResult<Answer> {
        let observation = receipt.observation.as_ref().map(|o| o.label.clone());
        self.application
            .receipts
            .deliver_to(self.core.store(), actor, target, &mut receipt)?;
        // The label describes a result or a detail, so it goes only with one
        // that this space shows the person, as for a direct call.
        let shown = match &receipt.disposition {
            Disposition::Committed { result, .. } => matches!(result, call::Shown::Value(_)),
            Disposition::Refused { reason } => reason.detail().is_some(),
            _ => false,
        };
        let observation = observation.filter(|_| shown);
        Ok(match receipt.disposition {
            Disposition::Committed { .. } => Answer {
                refusal: None,
                observation,
            },
            Disposition::Refused { reason } => Answer {
                observation,
                ..Answer::refused(reason.class())
            },
            hidden => Answer {
                refusal: Some(hidden),
                observation: None,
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
        let Delivery { sequence, call, .. } = delivery;
        let retry = call.retry();
        self = self.with_ingress()?;
        // The event passed admission when it made the call, so its times are
        // from then.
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
        let mut batch = None;
        let outcome = match admission {
            Admission::New(entry) => {
                let signed = call.signed();
                let mut outcome = EventOutcome::decode(&call.receipt)?;
                let EventOutcome::Invocation { receipt, applied } = &mut outcome else {
                    return Err("Missing call receipt".into());
                };
                receipt.generation = self.generation;
                if let Some(refusal) = answer.refusal {
                    receipt.disposition = refusal;
                    *applied = false;
                } else if let Disposition::Committed { positions, .. } = &mut receipt.disposition {
                    positions.space = self
                        .reader
                        .borrow_mut()
                        .read(|s| Ok(s.image_positions()?.space_position))?;
                }
                let made = receipt.observation.take().map(|o| o.label);
                outcome.record_observation(join(made, answer.observation)?);
                let queued = entry.queue(
                    call.plan,
                    call.arguments,
                    None,
                    call.admitted_at_ms,
                    call.seed,
                );
                let mut effects = Effects::default();
                effects.basis = call.basis;
                effects.settles = Some(Settled { sequence, signed });
                let report;
                (self, report) = self.commit_alone(
                    None,
                    queued,
                    (EventOverlay::new(outcome), vec![], effects),
                    settings,
                )?;
                batch = Some(report.durable.batch);
                report.outcomes.into_iter().last().map(|(_, o)| o)
            }
            Admission::Redelivery { outcome, .. } => {
                let (mut store, resume) = self.core.pause_rows()?;
                store.write(|w| table::remove(w, sequence))?;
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
        let committed = matches!(receipt.disposition, Disposition::Committed { .. });
        let mut origin = DeliveryOrigin::Other;
        let mut edited = false;
        let mut replies = Vec::new();
        for caller in self
            .application
            .calls
            .callers
            .remove(&sequence)
            .unwrap_or_default()
        {
            let Some(peer) = caller.peer.upgrade() else {
                continue;
            };
            if committed
                && let Some(batch) = batch
                && let Some(edits) = caller.edits
                && !edits.values.is_empty()
            {
                if let Some(engine) = &mut self.engine {
                    engine.commit_controls(
                        &peer,
                        call.caller,
                        edits.plan,
                        batch,
                        Some(&edits.values),
                        false,
                    );
                }
                edits
                    .controls
                    .lock()
                    .expect("live controls")
                    .extend(edits.values);
                origin = peer.verified.delivery_origin(&caller.message, true);
                edited = true;
            }
            let mut outcome = Outcome::Receipt(receipt.clone());
            self.application.filter_receipt(
                self.core.store(),
                &peer,
                &caller.message,
                &mut outcome,
            )?;
            let reply = crate::protocol::EventOutcome {
                client_event_id: caller.message.client_event_id,
                kind: outcome,
            };
            replies.push((peer, reply));
        }
        let publication = if edited {
            Publication::Session(call.caller, origin)
        } else {
            Publication::Private
        };
        let replies = replies
            .iter()
            .map(|(peer, reply)| (peer.as_ref(), reply.clone()));
        self.release_frames(replies, BTreeMap::new(), edited, None, publication)?;
        Ok(self)
    }

    /// Commits one event in which no session takes part.
    fn commit_alone(
        mut self,
        plan: Option<&ExecutablePlan>,
        queued: QueuedEvent,
        (overlay, requests, effects): Prepared,
        settings: &CreationPolicy,
    ) -> HostResult<(Self, BatchReport)> {
        let registry = self.application.effects.clone();
        let rows_alone = effects.removed_owners.is_empty()
            && effects.external.is_empty()
            && effects.patterns.is_empty();
        let refusable = effects.settles.is_none();
        let mut decision = overlay.commit_decision.clone();
        let (mut store, resume) = self.core.pause_rows()?;
        let sequencing = &mut self.application.sequencing;
        let report = match commit(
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
                let refused = (EventOverlay::new(decision), vec![], Effects::default());
                commit(
                    &mut store, sequencing, &registry, plan, queued, refused, None,
                )?
            }
            report => report?,
        };
        let mut store =
            Self::install_batch(&mut self.engine, &mut self.application, store, &report)?;
        self.application.replenish(&mut store)?;
        if rows_alone {
            self.core = resume(store)?;
        } else {
            self.core = SpaceInstance::open(store, settings.sender_role)?;
            settings.configure(&mut self.core);
        }
        Ok((self, report))
    }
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
    Ok(super::super::bindings::portable(shape))
}

impl Shared {
    /// Refuses a call to a space that this server does not hold.
    fn hosts(&self, space: SpaceId) -> Result<(), ReasonClass> {
        use crate::directory::create::{Registration, read_registration};
        let _permit = self.admit_local(space).map_err(|refusal| match refusal {
            GateRefusal::GateClosed { current: None } => ReasonClass::NotFound,
            _ => ReasonClass::Unavailable,
        })?;
        match read_registration(&self.space_root(space), space) {
            Ok(Registration::Active { .. }) => Ok(()),
            Ok(Registration::Deleted | Registration::Unknown) => Err(ReasonClass::NotFound),
            Ok(Registration::Fenced) | Err(_) => Err(ReasonClass::Unavailable),
        }
    }
}
