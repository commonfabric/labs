//! The calls that an event makes to instances of its own space.
//!
//! All runs of an event share its fuel and commit together. A called verb can
//! call further. Each run writes under the policies of its own instance.

use super::{lent::Lenders, *};
use crate::directory::application::{context, inputs, pattern};
use crate::exec_core::{columns, composition};
use commonfabric_core_exec::{
    Reference, RowKey, World,
    cfc::Session,
    client::{BrowserPolicy, BrowserSession},
    eval::EventAllocations,
    runtime::{
        Staged,
        collaborative::{Address, TextWrite},
    },
};
use commonfabric_core_kernel::{Clearance, Label, TimedLabel};
use commonfabric_core_store::schema::outcome::ObservationLabel;
use std::{collections::BTreeSet, ops::Deref};

/// The version that a participant runs.
pub(super) enum Runs<'a> {
    /// The event is sent to this instance.
    Target(&'a InstancePlan),
    Called(Box<InstancePlan>),
}

impl Deref for Runs<'_> {
    type Target = InstancePlan;

    fn deref(&self) -> &InstancePlan {
        match self {
            Self::Target(plan) => plan,
            Self::Called(plan) => plan,
        }
    }
}

/// An instance that takes part in an event, and what its runs have changed.
pub(super) struct Participant<'a> {
    pub instance: [u8; 32],
    pub installed: Runs<'a>,
    pub policy: BrowserPolicy,
    pub configured: bool,
    pub caller: Session,
    pub world: World,
    pub home_inputs: BTreeMap<InputId, Datum>,
    pub borrowed: Borrowed,
    pub external_fields: BTreeSet<FieldUse>,
    pub lenders: Lenders,
    pub origins: pattern::Origins,
    pub seeks: BTreeMap<(RelationId, SearchIndexId), Vec<u32>>,
    pub state: crate::exec_core::part_state::Rows,
    pub contextual: context::Rows,
    /// The values that the tab of the event keeps for this instance.
    pub tab: columns::Tab,
    /// The other changes of all runs, in their order. `world` has them.
    pub changes: Vec<Staged>,
    /// The changed rows, with the roles that the handlers declare that changed
    /// each.
    pub changed: BTreeMap<RowKey, BTreeSet<Option<Role>>>,
    pub ordinals: BTreeMap<EffectId, u64>,
}

/// The instance and the pattern that a list belongs to, with its number there.
pub(super) type List = ([u8; 32], LineageId, RelationId);

/// A change that the event made to a row.
pub(super) struct Made {
    list: List,
    entry: Staged,
    /// The patterns that its values refer to. Each instance numbers them for itself.
    patterns: BTreeMap<FieldId, pattern::Origin>,
}

/// The value of an optional field can be held as `Some`.
fn content(value: &Datum) -> &Datum {
    match &*value.value {
        Value::Some(content) => content,
        _ => value,
    }
}

impl Participant<'_> {
    /// Describes a change of this instance for the others. `None` if it changes no row.
    pub fn made(&self, entry: Staged) -> Option<Made> {
        let list = self.list(changed_row(&entry.change)?);
        let own = (&**self.installed.plan, Id::from_bytes(self.instance));
        let origin = |field: FieldId, value: &Datum| {
            let Value::Reference(Reference::Pattern { use_id, bindings }) = &*content(value).value
            else {
                return None;
            };
            Some((field, self.origins.find(*use_id, bindings, own)?))
        };
        let patterns = match &entry.change {
            Change::Set(_, field, value) => origin(*field, value).into_iter().collect(),
            Change::Create(_, row) => {
                let fields = row.fields.iter();
                fields.filter_map(|(id, v)| origin(*id, v)).collect()
            }
            _ => BTreeMap::new(),
        };
        Some(Made {
            list,
            entry,
            patterns,
        })
    }

    pub fn list(&self, relation: RelationId) -> List {
        let owner = self.borrowed.get(&relation).unwrap_or(&self.instance);
        (*owner, self.installed.plan.header.lineage, relation)
    }

    /// Applies what other instances changed in lists that this one shares with
    /// them. Otherwise it would compute its next change from older rows.
    pub fn learn(&mut self, made: &[Made], labels: &mut LabelDictionary) -> HostResult<()> {
        let plan = self.installed.plan.clone();
        let mut known = vec![];
        for made in made {
            let id = made.list.2;
            let Some(relation) = plan.relations.get(&id) else {
                continue;
            };
            if relation.scope != Scope::PerSpace || made.list != self.list(id) {
                continue;
            }
            let mut entry = made.entry.clone();
            // The other instance can run another version of the pattern.
            match &mut entry.change {
                Change::Set(_, field, _) if !relation.fields.contains_key(field) => continue,
                Change::Set(_, field, value) => {
                    self.adopt(&plan, relation, (*field, value), made, labels)?;
                }
                Change::Create(_, row) => {
                    row.fields.retain(|id, _| relation.fields.contains_key(id));
                    if let Some(TextWrite::Created(texts)) = &mut entry.text {
                        texts.retain(|(id, ..)| relation.fields.contains_key(id));
                    }
                    for (id, value) in row.fields.iter_mut() {
                        self.adopt(&plan, relation, (*id, value), made, labels)?;
                    }
                    for (&id, field) in &relation.fields {
                        if row.fields.contains_key(&id) {
                            continue;
                        }
                        let default = field.default.map(|id| &plan.constants[id.0 as usize]);
                        let value = match default {
                            Some(Constant::Value { value, .. }) => {
                                commonfabric_core_exec::eval::constant_datum(value, &row.existence)
                            }
                            _ if field.ty.optional => {
                                Datum::new(Value::Undefined, row.existence.clone())
                            }
                            _ => continue,
                        };
                        row.fields.insert(id, value);
                    }
                }
                _ => {}
            }
            known.push(entry);
        }
        apply_rows(
            &mut self.world,
            &known,
            &self.policy.partition.to_le_bytes(),
        );
        Ok(())
    }

    /// Gives a pattern reference of another instance the number that it has here.
    fn adopt(
        &mut self,
        plan: &ExecutablePlan,
        relation: &RelationDef,
        (field, value): (FieldId, &mut Datum),
        made: &Made,
        labels: &mut LabelDictionary,
    ) -> HostResult<()> {
        let (
            Some(origin),
            TypeDef::Reference {
                kind: RefKind::PatternRef { interface },
            },
        ) = (
            made.patterns.get(&field),
            &plan.types[relation.fields[&field].ty.ty.0 as usize],
        )
        else {
            return Ok(());
        };
        let name = (origin.lineage, origin.hash);
        let origin = pattern::Origin {
            digest: None,
            ..origin.clone()
        };
        let number = self.origins.add(&plan.sub_plans, origin, labels);
        let reference = composition::number_pattern(
            &mut self.world,
            *interface,
            content(value),
            (number, name),
            labels,
        )?;
        let Some(reference) = reference else {
            return Ok(());
        };
        *value = match &*value.value {
            Value::Some(old) if *old != reference => {
                let by = labels.observed(&value.label)?;
                Datum::new(Value::Some(reference), labels.computed(&by))
            }
            Value::Some(_) => return Ok(()),
            _ => reference,
        };
        Ok(())
    }
}

/// The list of a change to a row.
pub(super) fn changed_row(change: &Change) -> Option<RelationId> {
    match change {
        Change::Create(key, _)
        | Change::Set(key, ..)
        | Change::Remove(key)
        | Change::MoveAfter(key, _) => Some(key.relation),
        _ => None,
    }
}

/// What all calls of one event have in common.
pub(super) struct Calls<'a> {
    pub input: Input<'a>,
    pub peer: Option<&'a Peer>,
    pub event: &'a QueuedEvent,
    pub registry: &'a Registry,
    pub session: &'a BrowserSession,
    pub limit: Option<commonfabric_core_kernel::ReadLimit>,
    pub viewer: &'a Clearance,
    pub known: &'a BTreeMap<Id, commonfabric_core_store::instances::ExternalInstance>,
    pub written: Option<[u8; 32]>,
    pub allocations: &'a EventAllocations,
    /// What the event of a tab brings for called instances, and the label of what
    /// the person states.
    pub carried: Option<(&'a columns::Carried, &'a TimedLabel)>,
    pub revision: u64,
    /// Whether the event's own instance has all its rows loaded.
    pub full: bool,
}

/// A call that one of the runs made.
pub(super) struct Sent<'a> {
    /// The participant that made it.
    pub from: usize,
    pub entry: &'a Staged,
    /// The changes that the event made to rows so far.
    pub made: &'a [Made],
    /// The instances that the event creates.
    pub created: &'a [super::super::compose::Child],
    pub classes: &'a LabelStore,
    pub staged: &'a [commonfabric_core_kernel::FactoredLabel],
}

/// The run of a called verb.
pub(super) struct Called {
    /// The participant that ran it.
    pub at: usize,
    pub handler: HandlerId,
    pub role: Role,
    pub run: Run,
    pub given: super::calls::Given,
    pub disposition: Disposition,
    pub observation: Option<ObservationLabel>,
}

pub(super) enum Delivered {
    Ran(Box<Called>),
    /// The verb did not commit, so nothing of the event does.
    Refused(Disposition, Option<ObservationLabel>),
    /// The verb belongs to the event's own instance, which has only the rows
    /// that its first handler reads.
    Reload,
}

/// What the caller learns with an outcome that has this label. `None` if they
/// may not know it.
fn observed(
    labels: &mut LabelDictionary,
    viewer: &Clearance,
    label: &TimedLabel,
) -> Option<ObservationLabel> {
    let shown = labels.can_access_id(viewer, label) == Ok(true);
    let label = shown.then(|| labels.resolve(label).ok())??;
    let label = super::super::bindings::portable(label)?;
    Some(ObservationLabel { id: 0, label })
}

impl Execution<'_> {
    /// Reads the earlier edits of a text for a handler of `plan`.
    pub(super) fn edits_since<'s>(
        &'s self,
        plan: &'s ExecutablePlan,
    ) -> impl Fn(&Address, u64) -> Option<Vec<commonfabric_core_ir::collaborative::Edit>> + 's {
        use commonfabric_core_store::sequencer::text;
        move |address, version| {
            let field = crate::exec_core::collaborative::field(plan, address);
            let edits = self
                .reader
                .borrow_mut()
                .read(|s| text::since(s, field, version));
            let edits = edits.ok()?.ok()?;
            Some(edits.into_iter().map(|kept| kept.edit).collect())
        }
    }

    /// Lets the handler request the services that this server offers.
    /// `Self::service` gives the reason for a missing one, if the handler makes
    /// the request at all.
    pub(super) fn offer(registry: &Registry, plan: &ExecutablePlan, world: &mut World) {
        for (&id, effect) in &plan.effects {
            let service = registry.service(&effect.sink);
            let recipient = service.map_or(Recipient::Service, |s| s.spec.recipient);
            world.services.insert(id, recipient);
        }
    }

    /// Runs the verb that `sent` calls.
    pub(super) fn deliver(
        &self,
        calls: &Calls<'_>,
        participants: &mut Vec<Participant<'_>>,
        sent: &Sent<'_>,
        labels: &mut LabelDictionary,
        fuel: u64,
    ) -> Result<Delivered, Unprepared> {
        // What chose the receiver also decides why a call fails.
        let mut cause = None;
        let called = self.call(calls, participants, sent, labels, fuel, &mut cause);
        match (called, cause) {
            // An event that waits for a space is sent again.
            (Err(failure), Some(cause)) if !labels.is_public(&cause) => {
                let observation = observed(labels, calls.viewer, &cause);
                let disposition = match failure {
                    Unprepared::Refused(reason) if reason.class() == ReasonClass::Unavailable => {
                        return Err(Unprepared::Refused(reason));
                    }
                    _ if observation.is_none() => Disposition::Undisclosed,
                    Unprepared::Refused(reason) => Disposition::Refused { reason },
                    Unprepared::Answer(disposition) => disposition,
                };
                Ok(Delivered::Refused(disposition, observation))
            }
            (called, _) => called,
        }
    }

    fn call(
        &self,
        calls: &Calls<'_>,
        participants: &mut Vec<Participant<'_>>,
        sent: &Sent<'_>,
        labels: &mut LabelDictionary,
        fuel: u64,
        cause: &mut Option<TimedLabel>,
    ) -> Result<Delivered, Unprepared> {
        let Sent { from, entry, .. } = *sent;
        let Change::SendMember(target, interface, verb, _) = &entry.change else {
            return Err(ReasonClass::Invalid.into());
        };
        let (Some(live), Some(peer)) = (self.live, calls.peer) else {
            return Err(ReasonClass::Unsupported(Unsupported::Call).into());
        };
        let sender = &participants[from];
        let branch = sender
            .installed
            .branch
            .as_ref()
            .map(|(view, _)| view.branch_id);
        let decided = labels
            .join_ids(&entry.label, &target.label)
            .map_err(Unprepared::fault)?;
        *cause = Some(decided.clone());
        let Value::Reference(Reference::Handle(id)) = *target.value else {
            return Err(ReasonClass::Invalid.into());
        };
        if let Some(space) = sender.world.withheld.withheld_by(&id) {
            self.notes.busy_sources.borrow_mut().insert(space);
            return Err(ReasonClass::Unavailable.into());
        }
        let child = sent.created.iter().find(|child| child.id() == id);
        let mut creation = None;
        if let Some(child) = child {
            let owner = child
                .installed(live, peer, sent.classes, sent.staged)
                .ok_or(ReasonClass::NotFound)?;
            creation = Some((owner, child, sent.staged));
        }
        // Only calls within this space join the caller's overlay.
        if self.outgoing_target(calls.known, id)?.is_some() {
            return Err(ReasonClass::Unsupported(Unsupported::Call).into());
        }
        let contract_verb = sender
            .installed
            .plan
            .interface
            .requires
            .get(interface)
            .and_then(|contract| contract.verbs.get(verb))
            .ok_or(ReasonClass::Invalid)?;
        let passed = live
            .member_owner_with(
                peer,
                &live.path_reader(peer, branch),
                *id.as_bytes(),
                &contract_verb.name,
                creation,
                branch,
            )
            .map_err(|error| match error {
                AdminError::Refused(class) => class,
                _ => ReasonClass::Unavailable,
            })?;
        // The input that an instance passes the verb on through decides where the
        // receiver stores something, so everybody who may read that place would
        // learn which instance the input names (CFC §14.3.5).
        let path = labels.intern(passed.label).map_err(Unprepared::fault)?;
        let decided = labels
            .join_ids(&decided, &path)
            .map_err(Unprepared::fault)?;
        *cause = Some(decided.clone());
        let (id, owner) = passed.owner.ok_or(ReasonClass::NotFound)?;
        let child = child.filter(|child| child.id().as_bytes() == &id);
        if self.application.supplied.contains(owner.hash) {
            return Err(ReasonClass::Unsupported(Unsupported::Proposal).into());
        }
        let mut routed = entry.clone();
        let Change::SendMember(member, ..) = &mut routed.change else {
            return Err(ReasonClass::Invalid.into());
        };
        *member = Datum::new(
            Value::Reference(Reference::Handle(Id::from_bytes(id))),
            decided,
        );
        use super::super::compose::Program;
        let source = Program::load(live, &sender.installed).ok_or(ReasonClass::Invalid)?;
        let provider = Program::load(live, &owner).ok_or(ReasonClass::Invalid)?;
        let destination = provider.declaration();

        let known = participants.iter().position(|p| p.instance == id);
        let at = match known {
            Some(0) if !calls.full => return Ok(Delivered::Reload),
            Some(at) => at,
            None => {
                let mut participant = self.receiver(
                    calls,
                    (live, peer),
                    id,
                    owner,
                    child.map(|child| (child, sent.staged)),
                    labels,
                )?;
                let learned = participant.learn(sent.made, labels);
                learned.map_err(Unprepared::fault)?;
                participants.push(participant);
                participants.len() - 1
            }
        };

        let receiver = destination
            .receiver(&source.declaration(), *interface, *verb)
            .ok_or(ReasonClass::Invalid)?;
        let plan = participants[at].installed.plan.clone();
        let plan = &**plan;
        let verb = plan.handlers[&receiver.export.handler]
            .exported_verb
            .ok_or(ReasonClass::NotFound)?;
        let actor = PrincipalId(calls.event.principal);
        let (handler, role) = live.verb_access(peer, verb.0, plan)?;
        if peer.access(live).is_none_or(|r| r < role) || !live.core.admits_verb(actor, Some(role)) {
            return Err(peer.missing_role(live, role).into());
        }
        if !receiver.fits {
            let label = cause
                .as_ref()
                .ok_or_else(|| Unprepared::fault("Missing receiver label"))?;
            let observation = observed(labels, calls.viewer, label);
            return Ok(Delivered::Refused(Disposition::PlanChanged, observation));
        }
        // A press reviews what the page shows for the handler that it names. The
        // receiver has no gesture. Its field policies apply to its writes.
        if plan.interface.trusted_actions.contains_key(&handler) {
            return Err(ReasonClass::Evidence.into());
        }

        // The numbers of the patterns belong to the world of one instance.
        let sender = &mut participants[from];
        let brought_from = std::mem::take(&mut sender.origins);
        let own = (sender.installed.plan.clone(), sender.instance);
        let mut received = (at != from).then(|| std::mem::take(&mut participants[at].origins));
        let number = |number, bindings: &BTreeMap<InputId, Datum>, labels: &_| {
            let own = (&**own.0, Id::from_bytes(own.1));
            let mut brought = brought_from.find(number, bindings, own)?;
            let name = (brought.lineage, brought.hash);
            let number = match &mut received {
                Some(origins) => {
                    brought.digest = None;
                    origins.add(&plan.sub_plans, brought, labels)
                }
                None => number,
            };
            Some((number, name))
        };
        let part = &mut participants[at];
        let mut frame = composition::Frame::directory(
            part.installed.hash,
            Id::from_bytes(id),
            calls.session.clone(),
            part.caller.clone(),
            std::mem::take(&mut part.world),
            calls.revision,
        );
        let argument = frame.receive(&source.declaration(), &destination, &routed, labels, number);
        part.world = frame.world;
        match received {
            Some(origins) => {
                part.origins = origins;
                participants[from].origins = brought_from;
            }
            None => part.origins = brought_from,
        }
        let (_, mut argument) = argument.map_err(Unprepared::fault)?;
        let part = &mut participants[at];
        if known.is_some() {
            live.attach_root(
                peer,
                &part.installed,
                handler,
                calls.written,
                &mut part.world,
                labels,
            )?;
        }
        self.show_argument(calls, (live, peer), part, handler, &mut argument, labels)?;
        self.admit_calls(plan, handler, &mut part.world, labels)?;
        part.lenders.extend(self.lend(
            actor,
            (plan, handler),
            &part.borrowed,
            &part.policy,
            &mut part.world,
            labels,
        ));

        // What the callers read decided that there is a call. That the handler
        // ran shows it, even if it reads no argument.
        let shape = labels.resolve(&argument.label).map_err(Unprepared::fault)?;
        let caused = Label {
            confidentiality: shape.confidentiality().to_vec(),
            ..Default::default()
        };
        let trigger = labels.intern(caused).map_err(Unprepared::fault)?;
        let (bindings, authority) = Default::default();
        let verified = destination.plan;
        let world = &part.world;
        let mut evaluator = Evaluator::new(
            &verified,
            world,
            &part.caller,
            &self.application.identity,
            &bindings,
            &authority,
        );
        evaluator.origin = EventOrigin::Engine;
        evaluator.allocations = Some(calls.allocations);
        if !labels.is_public(&trigger) {
            evaluator.trigger = Some(&trigger);
        }
        let edits = self.edits_since(plan);
        evaluator.text_edits = Some(&edits);
        if !part.tab.may_name(&evaluator, labels) {
            return Err(ReasonClass::NotFound.into());
        }
        let mut given = super::calls::Given::new(&argument);
        let mut args = vec![argument];
        for &input in plan.handlers[&handler].state.values() {
            let value = match part.home_inputs.get(&input) {
                Some(value) => Ok(value.clone()),
                None => evaluator.input(input, labels),
            };
            let missing = value
                .as_ref()
                .map_or(true, |value| matches!(*value.value, Value::Reason(_)));
            if missing
                && world.withheld.read().is_none()
                && let Some(refusal) = evaluator.wish_refusal(input)
            {
                let observation = observed(labels, calls.viewer, &args[0].label);
                return Ok(Delivered::Refused(refusal, observation));
            }
            let value = value.map_err(|error| {
                if world.withheld.read().is_some() {
                    Unprepared::from(self.notes.unread(world, ReasonClass::Unavailable))
                } else {
                    Unprepared::from(error)
                }
            })?;
            let place = world.inputs.get(&input);
            // These can be values of the tab, or those that a caller without one
            // starts with. `Execution::call_page` says what they can hold.
            let of_tab = place
                .is_some_and(|(row, _)| plan.relations[&row.relation].scope == Scope::PerSession);
            given.add(
                plan,
                input,
                &value,
                place,
                of_tab && matches!(calls.input, Input::Verb(..)),
            );
            args.push(value);
        }
        let (execution, observation) = evaluator.invoke_labeled(
            handler,
            args,
            calls.event.ingress,
            labels,
            // Without fuel the first step is refused, with its label.
            fuel,
            calls.viewer,
        );
        if world.withheld.read().is_some() {
            return Err(self.notes.unread(world, ReasonClass::Unavailable).into());
        }
        let (run, disposition) = match execution {
            Ok(ran) => ran,
            Err(disposition) => {
                self.report_unmet(world, &part.lenders);
                return Ok(Delivered::Refused(disposition, observation));
            }
        };

        // The receiver's own policies protect what it stores.
        let (_, display) = part.policy.session(calls.session, 0, labels)?;
        let told =
            crate::exec_core::told(&part.policy, calls.limit.clone(), calls.session, labels)?;
        let display = told.unwrap_or(display);
        let space = live.core.space_id();
        if let Some(refusal) = run.refuse_foreign_files(&space, plan, &display, labels) {
            return Ok(Delivered::Refused(refusal, observation));
        }
        // What the verb did can depend on what it read.
        let refused = |class| {
            let reason = call::Reason::from_class(class)
                .ok_or_else(|| Unprepared::fault("Missing call reason"))?;
            Ok(Delivered::Refused(
                Disposition::Refused { reason },
                observation.clone(),
            ))
        };
        if client::tab_lists::leaves_row(plan, &run) {
            return refused(ReasonClass::Invalid);
        }
        // The verb runs in the tab of its caller. An event names each value there
        // that the tab has changed, unless the browser is of an earlier build. The
        // same event would lack the value again, so the client gets this refusal
        // and not `busy`.
        if calls.carried.is_some() {
            let owner = (id, part.policy.partition);
            // A replayed event has the values that its writer's tab named.
            let held = !self.replaying && live.has_page(peer, id, part.installed.hash);
            let named = peer.verified.called_values;
            if part.tab.lacks(plan, owner, &run, held, named) {
                return refused(ReasonClass::Unavailable);
            }
        }
        Ok(Delivered::Ran(Box::new(Called {
            at,
            handler,
            role,
            run,
            given,
            disposition,
            observation,
        })))
    }

    /// Loads an instance that the event calls for the first time.
    fn receiver(
        &self,
        calls: &Calls<'_>,
        (live, peer): (&Live, &Peer),
        id: [u8; 32],
        installed: InstancePlan,
        creation: Option<(
            &super::super::compose::Child,
            &[commonfabric_core_kernel::FactoredLabel],
        )>,
        labels: &mut LabelDictionary,
    ) -> Result<Participant<'static>, Unprepared> {
        let trail = match calls.carried {
            Some(_) => Trail::called(id),
            None => Trail::new(id),
        };
        let mut execution = live.execution();
        execution.creation = creation;
        execution.replaying = self.replaying;
        let mut projection = execution
            .composed(
                peer,
                &installed,
                labels,
                &trail,
                ProjectionFor::Handler(PrincipalId(calls.event.principal), calls.written),
            )
            .ok_or(ReasonClass::NotFound)?;
        *labels = std::mem::take(&mut projection.labels);
        let (mut caller, _) = projection.policy.session(&projection.session, 0, labels)?;
        if let Input::Call(call) = calls.input {
            if let Some(key) = call.session_key {
                caller.bind_session_key(key.into());
            } else {
                caller.clear_session_key();
            }
        } else if let Input::Verb(_, _, _, Origin::Replay { signer, .. }) = calls.input {
            if let Some(key) = signer {
                caller.bind_session_key(did(&key).as_str().into());
            } else {
                caller.clear_session_key();
            }
        } else if peer.detached {
            caller.clear_session_key();
        } else {
            caller.bind_session_key(peer.verified.signer().as_str().into());
        }
        if creation.is_some() {
            caller.bind_owner(did(&calls.event.principal).as_str().into());
        } else if let Some(creator) = live.core.instance_creator(Id::from_bytes(id)) {
            caller.bind_owner(did(&creator.0).as_str().into());
        }
        // The receiver owns the rows that its verb creates, whichever kind of
        // instance sent the call.
        let configured = crate::exec_core::install::is_configured(
            live.core.store(),
            installed.plan.header.lineage,
            id,
        )
        .map_err(|_| ReasonClass::Unavailable)?;
        Self::offer(calls.registry, &installed.plan, &mut projection.world);
        let mut tab = columns::Tab::default();
        if let Some((carried, supplied)) = calls.carried {
            tab.carry(
                carried,
                None,
                &installed.plan,
                &projection.policy,
                &mut projection.world,
                &caller,
                supplied,
                labels,
            )
            .ok_or(ReasonClass::Invalid)?;
            if installed.branch.is_none() && !self.replaying {
                tab.expect(self.session_lists(peer, id, installed.hash));
            }
        }
        Ok(Participant {
            instance: id,
            policy: projection.policy,
            configured,
            caller,
            world: projection.world,
            home_inputs: projection.home_inputs,
            borrowed: projection.borrowed,
            external_fields: projection.external_fields,
            lenders: Lenders::new(),
            origins: projection.origins,
            seeks: projection.seeks,
            state: Default::default(),
            contextual: Default::default(),
            tab,
            changes: vec![],
            changed: Default::default(),
            ordinals: Default::default(),
            installed: Runs::Called(Box::new(installed)),
        })
    }

    /// Lets a called handler read the instances that its argument and the values of
    /// its tab name. One that the person cannot read fails only a handler that
    /// reads it.
    fn show_argument(
        &self,
        calls: &Calls<'_>,
        (live, peer): (&Live, &Peer),
        part: &mut Participant<'_>,
        handler: HandlerId,
        argument: &mut Datum,
        labels: &mut LabelDictionary,
    ) -> Result<(), Unprepared> {
        use commonfabric_core_exec::{instances::visit_handles, issues::reads_instance};
        let plan = part.installed.plan.clone();
        let definition = &plan.handlers[&handler];
        let mut edges = BTreeSet::new();
        visit_handles(
            &plan,
            definition.argument_row_type,
            argument,
            &mut |id, interface| {
                edges.insert((id, interface));
            },
        )
        .map_err(|_| ReasonClass::Invalid)?;
        for (key, row) in &part.world.rows {
            let relation = &plan.relations[&key.relation];
            if relation.scope != Scope::PerSession || calls.carried.is_none() {
                continue;
            }
            for (id, value) in &row.fields {
                let Some(def) = relation.fields.get(id) else {
                    continue;
                };
                visit_handles(&plan, def.ty.ty, value, &mut |id, interface| {
                    edges.insert((id, interface));
                })
                .map_err(|_| ReasonClass::Invalid)?;
            }
        }
        edges.retain(|&(_, interface)| reads_instance(&plan, definition.function, interface));
        if edges.is_empty() {
            return Ok(());
        }
        let assets = self
            .application
            .assets(self.store, part.installed.hash)
            .map_err(|_| ReasonClass::Invalid)?;
        let verified = assets
            .root(part.installed.hash)
            .ok_or(ReasonClass::Invalid)?
            .installed
            .verified();
        let mut frame = composition::Frame::directory(
            part.installed.hash,
            Id::from_bytes(part.instance),
            calls.session.clone(),
            part.caller.clone(),
            std::mem::take(&mut part.world),
            calls.revision,
        );
        let trail = Trail::argument(&part.installed);
        let mut protected = BTreeMap::new();
        for (id, interface) in edges {
            let target = self.foreign_instance(calls.known, id)?;
            let mut audience = labels.public();
            let shown = live.project_handle(
                peer,
                &mut frame,
                &verified,
                (id, interface, &mut audience),
                target,
                (labels, &mut Default::default()),
                &trail,
            );
            if !matches!(shown, Some(Ok(_))) {
                let edge = (id, interface, audience);
                let reason = live.absence(target);
                live.without_projection(&mut frame.world, &plan, edge, target, reason);
            } else if target.is_none() && !labels.is_public(&audience) {
                protected.insert(id, audience);
            }
        }
        part.world = frame.world;
        if !protected.is_empty() {
            inputs::observe_instances(argument, &protected, labels)
                .ok_or_else(|| Unprepared::fault("Missing argument label"))?;
        }
        Ok(())
    }
}
