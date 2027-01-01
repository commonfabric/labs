//! Decodes reserved administration records before entering the space writer.
//! Only the writer supplies labels, authority and history positions.

use super::{Peer, application::inputs as arguments, create::Live};
use crate::{
    lifecycle::now,
    protocol::{EventMessage, ReasonClass, Unsupported},
};
use commonfabric_core_abi::space::read_arguments;
use commonfabric_core_compiler::PlanLock;
use commonfabric_core_exec::space_instance::{
    AdminError, BindingWrites, MergeVerdict, PrincipalId, Replay, Role,
};
use commonfabric_core_ir::{
    identity::Id,
    plan::{ExecutablePlan, InputId, LineageId},
};
use commonfabric_core_kernel::Label;
use commonfabric_core_store::{
    binding::Error,
    instances::{Binding, Labeled, Source},
    log::{EventOutcome, LoggedArgument},
    schema::Value,
    sequencer::{EventOverlay, QueuedEvent},
};
use std::collections::BTreeMap;

type Result<T> = std::result::Result<T, AdminError>;
fn invalid() -> AdminError {
    ReasonClass::Invalid.into()
}

/// Keeps a failed read of the store apart from a refusal.
fn unread(error: Box<dyn std::error::Error + Send + Sync>) -> AdminError {
    AdminError::Store(match error.downcast() {
        Ok(error) => *error,
        Err(_) => Error::Format("Cannot read a plan"),
    })
}

/// Logs which row of an operation its table cannot hold, and refuses the
/// operation.
fn refuse_unfit(error: AdminError, lock: Option<&[u8]>) -> AdminError {
    let AdminError::Unfit(unfit) = error else {
        return error;
    };
    crate::auth::log_error(
        "Refused an instance with a row that its table cannot hold",
        crate::exec_core::install::unfit_place(&unfit, lock),
    );
    unfit.class().into()
}

fn bytes(v: &Value) -> Result<&[u8]> {
    let Value::Bytes(bytes) = v else {
        return Err(invalid());
    };
    Ok(bytes)
}

fn fixed<const N: usize>(v: &Value) -> Result<[u8; N]> {
    bytes(v)?.try_into().map_err(|_| invalid())
}

fn number(v: &Value) -> Result<u32> {
    let Value::Int(n) = v else {
        return Err(invalid());
    };
    (*n).try_into().map_err(|_| invalid())
}

pub(super) fn merge_id(m: &EventMessage) -> Option<u64> {
    let args = read_arguments(&m.arguments)?;
    let arg = args.get(&1).filter(|_| args.len() == 1)?;
    Some(u64::from_le_bytes(fixed(arg).ok()?))
}

impl Live {
    // RULING-PENDING(IDENT-26) Preserve the argument's declared class
    // while raising the confidentiality of each stored scalar or link.
    fn stamp_binding(&mut self, binding: &mut Binding, floor: &Label) -> Result<()> {
        let class = match &mut binding.source {
            Source::Value(v) => &mut v.label,
            Source::Reference(r) => &mut r.label,
            Source::Instance(edge) => &mut edge.label,
            _ => return Err(ReasonClass::Unsupported(Unsupported::Argument).into()),
        };
        let classes = commonfabric_core_store::labels::LabelStore::open(self.core.store())
            .map_err(|_| invalid())?;
        let shape = classes.class_shape(*class).ok_or_else(invalid)?;
        let mut label = Label {
            confidentiality: floor.confidentiality.clone(),
            integrity: shape.integrity().to_vec(),
        };
        label
            .confidentiality
            .extend_from_slice(shape.confidentiality());
        *class = self.core.admin_class(label)?;
        Ok(())
    }

    /// Adds the readers that the place of a bound value declares through the
    /// person who binds it (LABEL-130).
    fn keep_readers(
        &mut self,
        plan: &ExecutablePlan,
        lock: Option<&[u8]>,
        bindings: &mut BTreeMap<InputId, Binding>,
        input: InputId,
        actor: PrincipalId,
        owner: Option<Id>,
    ) -> Result<()> {
        let value = matches!(
            bindings.get(&input).map(|binding| &binding.source),
            Some(Source::Value(_) | Source::Reference(_) | Source::Instance(_))
        );
        let mut policies = plan.policies.values();
        if !value || !policies.any(|policy| policy.confidentiality.names_actor()) {
            return Ok(());
        }
        // The lock names the columns of a plan. Without one it has none.
        let Some(lock) = lock else {
            return Ok(());
        };
        let lock = std::str::from_utf8(lock).map_err(|_| invalid())?;
        let lock = PlanLock::parse(lock).map_err(|_| invalid())?;
        let columns = super::application::input_columns(plan, &lock, bindings);
        let columns = columns.ok_or_else(invalid)?;
        let Some(place) = columns.get(&input) else {
            return Ok(());
        };
        let mut classes = commonfabric_core_store::labels::LabelStore::open(self.core.store())
            .map_err(|_| invalid())?;
        let space = Some(self.core.space_id());
        let (relation, field) = (place.relation, Some(place.field));
        let label = arguments::stored_readers(plan, space, relation, field, actor, || {
            // A role can name the person that a field of another instance holds.
            self.core.store().read(|snapshot| {
                let present = if let Some(owner) = owner {
                    let lenders = arguments::lenders(plan, bindings);
                    arguments::Present::stored(
                        snapshot,
                        plan,
                        Some(&lock),
                        owner,
                        bindings,
                        &lenders,
                    )?
                } else {
                    arguments::Present::default()
                };
                let declared = |hash| {
                    let bytes = snapshot.plan_bytes(hash)?;
                    let plans = &self.application.plans;
                    Ok(bytes.and_then(|bytes| plans.declared_in_snapshot(hash, &bytes)))
                };
                let policies = plan.policies.values().collect::<Vec<_>>();
                let roles = arguments::policy_roles(
                    snapshot,
                    &mut classes,
                    &policies,
                    bindings,
                    &present,
                    declared,
                    |_| {},
                )?;
                Ok(Some(arguments::people(roles)))
            })
        })?;
        if label.confidentiality.is_empty() {
            return Ok(());
        }
        let binding = bindings.get_mut(&input).ok_or_else(invalid)?;
        self.stamp_binding(binding, &label)
    }

    /// Records who submitted a literal (CFC §4.9.6). A class named by the
    /// caller contributes only limits, even if it also names an author.
    fn literal(&mut self, peer: &Peer, value: &Value, limits: Label) -> Result<Source> {
        let actor = peer.session.principal;
        let mut label = if peer.verified.acts_for() {
            let delegate = PrincipalId(peer.verified.principal().digest());
            let [written, _] = crate::exec_core::delegate_labels(actor, delegate);
            written
        } else {
            commonfabric_core_exec::client::supplied_label(crate::auth::did(&actor.0))
        };
        label.confidentiality = limits.confidentiality;
        Ok(Source::Value(Labeled {
            value: value.clone(),
            label: self.core.admin_class(label)?,
        }))
    }

    /// Labeled inputs use a value and a label class. A row link also names
    /// the provider, relation, field and structural field mapping.
    fn binding(&mut self, peer: &Peer, v: &Value) -> Result<Binding> {
        let mut fields = BTreeMap::new();
        let source = if let Value::Record(record) = v
            && record.contains_key(&1)
            && record.contains_key(&2)
        {
            let get = |id| record.get(&id).ok_or_else(invalid);
            let label = number(get(2)?)?;
            let classes = commonfabric_core_store::labels::LabelStore::open(self.core.store())
                .map_err(|_| invalid())?;
            // An unknown class and one that the caller may not read have the
            // same answer.
            let shape = classes.class_shape(label).ok_or(ReasonClass::Policy)?;
            if !shape.exchange_units().is_empty()
                || !crate::describe::clearance(
                    peer.session.principal,
                    &classes,
                    peer.limit(self).as_ref(),
                )
                .allows(shape)
            {
                return Err(ReasonClass::Policy.into());
            }
            let limits = Label {
                confidentiality: shape.confidentiality().to_vec(),
                ..Default::default()
            };
            match get(1)? {
                Value::Ref(row) if record.len() == 6 => {
                    let instance = fixed(get(3)?)?;
                    let relation = number(get(4)?)?;
                    let field = number(get(5)?)?;
                    let Value::Record(map) = get(6)? else {
                        return Err(invalid());
                    };
                    let installed = self
                        .instance_plan(peer, instance, None)
                        .ok_or(ReasonClass::NotFound)?;
                    let key = commonfabric_core_store::schema::RelationKey {
                        lineage: installed.plan.header.lineage,
                        relation: commonfabric_core_ir::plan::RelationId(relation),
                    };
                    let column = commonfabric_core_ir::plan::FieldUse {
                        relation: key.relation,
                        field: commonfabric_core_ir::plan::FieldId(field),
                    };
                    let interface = &installed.plan.interface;
                    if !installed.plan.relations.contains_key(&key.relation) {
                        return Err(ReasonClass::NotFound.into());
                    }
                    // A link has one value for every reader. Each person or
                    // session has its own value of such a field.
                    if interface.field_scopes.contains_key(&column) {
                        return Err(ReasonClass::Unsupported(Unsupported::Linked).into());
                    }
                    let stored = self
                        .reader
                        .borrow_mut()
                        .read(|s| s.get(key, row))?
                        .ok_or(ReasonClass::NotFound)?;
                    let roles =
                        commonfabric_core_exec::roles::SpaceRoles::new(self.core.store().members());
                    let resolver = crate::resolve::Resolver {
                        verified: Some(&peer.verified),
                        authority: &peer.authority,
                        space: self.core.space_id(),
                        actor: peer.session.principal,
                        roles: &roles,
                    };
                    let visible = resolver
                        .row(
                            self.core.store(),
                            &peer.ids.lock().unwrap(),
                            self.instance,
                            *row,
                        )
                        .ok_or(ReasonClass::NotFound)?;
                    if stored.owner != instance || !visible.fields.contains_key(&field) {
                        return Err(ReasonClass::NotFound.into());
                    }
                    for (&local, provider) in map {
                        let column = number(provider)?;
                        if !visible.fields.contains_key(&column) {
                            return Err(ReasonClass::NotFound.into());
                        }
                        fields.insert(local, column);
                    }
                    Source::Reference(commonfabric_core_store::instances::Link {
                        instance,
                        relation,
                        row: *row,
                        field,
                        label: self.core.admin_class(limits)?,
                        supplier: 0,
                        writable: false,
                    })
                }
                value if record.len() == 2 => self.literal(peer, value, limits)?,
                _ => return Err(invalid()),
            }
        } else {
            self.literal(peer, v, Label::default())?
        };
        Ok(Binding {
            source,
            fields,
            allow_skip: false,
        })
    }

    pub(super) fn admin(
        &mut self,
        peer: &Peer,
        m: &EventMessage,
        branch: Option<u64>,
        compiled: &super::source::Compilations,
    ) -> Result<Value> {
        let session = peer.session;
        let actor = session.principal;
        let args = read_arguments(&m.arguments).ok_or_else(invalid)?;
        let arg = |id| args.get(&id).ok_or_else(invalid);
        let first = arg(1)?;
        let n = || Ok::<_, AdminError>(u64::from_le_bytes(fixed(first)?));
        let time = now() as i64;
        // RULING-PENDING(IDENT-26) Check visibility before ownership
        // and refuse a write down even for the creator or an owner.
        let floor = peer.verified.write_bound();
        if matches!(m.handler, 10 | 11) {
            let (_, target) = self
                .visible_instance(peer, Id::from_bytes(fixed(first)?), None)
                .ok_or(ReasonClass::NotFound)?;
            if floor
                .as_ref()
                .is_some_and(|l| !commonfabric_core_kernel::can_write(l, &target))
            {
                return Err(ReasonClass::Policy.into());
            }
        }
        if let Some(id) = branch {
            let view = self.branch(peer, id).ok_or(ReasonClass::NotFound)?;
            // Rehearse removal as a private instance tombstone. Only merge
            // can re-admit that input to the main instance journal.
            if m.handler != 11 || args.len() != 1 || m.evidence.is_some() {
                return Err(ReasonClass::Unsupported(Unsupported::Branch).into());
            }
            let instance = Id::from_bytes(fixed(first)?);
            let image = super::branch::Image::load(self, view)?;
            if image.removed.contains(instance.as_bytes()) {
                return Err(ReasonClass::NotFound.into());
            }
            if !self
                .core
                .instances(actor)?
                .iter()
                .any(|v| v.instance_id == instance && v.created_at_position <= view.base_batch)
            {
                return Err(ReasonClass::NotFound.into());
            }
            let event = QueuedEvent {
                ingress: self.core.branch_ingress(actor)?,
                principal: actor.0,
                target: b"cf-space/remove".to_vec(),
                retry_key: None,
                plan_hash: super::views::plan().0,
                arguments: vec![LoggedArgument {
                    value: instance.as_bytes().to_vec(),
                    label: 0,
                }],
                evidence: None,
                admitted_at_ms: time,
                random_seed: [0; 32],
                provenance: None,
            };
            self.core.branch_event(
                session,
                id,
                event,
                EventOverlay::new(EventOutcome::Invocation {
                    applied: true,
                    receipt: Box::new(crate::protocol::call::Outcome {
                        not_kept: vec![],
                        observation: None,
                        generation: self.generation,
                        event: Some(m.client_event_id.clone()),
                        request: None,
                        disposition: crate::protocol::Disposition::Committed {
                            positions: crate::protocol::call::Positions {
                                space: view.event_count as u64 + 1,
                                user: None,
                            },
                            result: crate::protocol::Shown::Value(Value::Unit),
                            minted: vec![],
                        },
                    }),
                }),
            )?;

            return Ok(Value::Unit);
        }
        if matches!(m.handler, 10 | 11)
            && self.core.role(actor).is_some_and(|r| r.is_owner())
            && !peer.access(self).is_some_and(|r| r.is_owner())
            && !self.core.instances(actor)?.iter().any(|v| {
                v.created_by == actor
                    && v.instance_id.as_bytes().as_slice() == bytes(first).unwrap_or_default()
            })
        {
            return Err(peer.missing_role(self, Role::Owner).into());
        }
        match (m.handler, args.len()) {
            (6, 1) => {
                let report = self.core.recover(session, n()?, time)?;
                return Ok(commonfabric_core_exec::space_instance::recovery_result(
                    &report,
                ));
            }
            (9, 3 | 4) => {
                let Value::Record(inputs) = arg(2)? else {
                    return Err(invalid());
                };
                let Value::Bool(root) = arg(3)? else {
                    return Err(invalid());
                };
                if *root && !peer.access(self).is_some_and(|r| r.is_owner()) {
                    return Err(peer.missing_role(self, Role::Owner).into());
                }
                if *root && floor.is_some() {
                    return Err(ReasonClass::Policy.into());
                }
                let lineage = LineageId(fixed(first)?);
                let (hash, plan) = self.core.creation_plan(actor, lineage)?;
                let executable = self.core.executable_bytes(hash)?;
                let executable = executable.ok_or(ReasonClass::NotFound)?;
                let store = self.core.store();
                let plans = &self.application.plans;
                if plans
                    .plan(store, hash, &executable)
                    .map_err(unread)?
                    .is_none()
                    && plans.refusal(hash).is_some()
                    && self
                        .core
                        .creation_receipt(actor, &m.client_event_id)
                        .is_none()
                {
                    return Err(ReasonClass::Unavailable.into());
                }
                let lock = self.core.lineage_lock(lineage)?;
                let defaults;
                let inputs = if let Some(purpose) = args.get(&5) {
                    if !*root || !inputs.is_empty() {
                        return Err(invalid());
                    }
                    defaults = super::system::defaults::bindings(
                        purpose,
                        lineage,
                        lock.as_deref().ok_or_else(invalid)?,
                        actor,
                    )
                    .ok_or_else(invalid)?;
                    &defaults
                } else {
                    inputs
                };
                let mut resolved = arguments::Inputs::new(&plan, lock.as_deref())?;
                for (&id, value) in inputs {
                    let input = InputId(id);
                    if !resolved.resolve(self, peer, &plan, hash, input, value)? {
                        let binding = self.binding(peer, value)?;
                        if matches!(&binding.source,Source::Value(v) if arguments::has_reference(&v.value))
                        {
                            return Err(invalid());
                        }
                        resolved.bindings.insert(input, binding);
                    }
                }
                if !*root {
                    resolved
                        .derived
                        .extend(resolved.empty_members.iter().copied());
                }
                let given = resolved.bindings.keys().copied().collect::<Vec<_>>();
                for input in given {
                    self.keep_readers(
                        &plan,
                        lock.as_deref(),
                        &mut resolved.bindings,
                        input,
                        actor,
                        None,
                    )?;
                }
                // RULING-PENDING(IDENT-26) A non-root creation has no
                // separate declared existence argument on this wire.
                let existence = if let Some(floor) = &floor {
                    resolved.floor = Some(floor.clone());
                    for binding in resolved.bindings.values_mut() {
                        self.stamp_binding(binding, floor)?;
                    }
                    Some(self.core.admin_class(floor.clone())?)
                } else {
                    None
                };
                let bindings = &resolved.bindings;
                let initial = match args.get(&5) {
                    Some(_) => (!inputs.is_empty()).then_some(b"[]".as_slice()),
                    None if args.len() == 4 => Some(bytes(arg(4)?)?),
                    None => None,
                };
                if initial.is_some() {
                    if !*root || actor.0 != self.core.space_id() {
                        return Err(invalid());
                    }
                    if !peer.verified.permits_creation() {
                        return Err(ReasonClass::SCOPE.into());
                    }
                }
                let request = commonfabric_core_exec::space_instance::Creation {
                    session,
                    lineage,
                    bindings,
                    is_root: *root,
                    now_ms: time,
                    operation: Some((&m.client_event_id, self.position + 1)),
                };
                let instance = self.core.instantiate_resolved(
                    request,
                    &resolved.derived,
                    existence,
                    |store, instance| {
                        if initial.is_none()
                            && (!resolved.derived.is_empty()
                                || !resolved.external.is_empty()
                                || arguments::uses_roles(&plan)
                                || *root && resolved.directory_members(&plan))
                        {
                            return resolved.prepare(store, instance, &plan, actor).map(Some);
                        }
                        if !*root || initial.is_none() && !bindings.is_empty() {
                            return Ok(None);
                        }
                        if initial.is_none()
                            && store
                                .source_bundle(instance.plan)
                                .map_err(|_| invalid())?
                                .and_then(|source| source.files)
                                .is_none()
                        {
                            return Ok(None);
                        }
                        let mut state = crate::exec_core::install::initial_state(
                            store,
                            instance,
                            actor,
                            bindings,
                            lock.as_deref().ok_or_else(invalid)?,
                            initial,
                        )
                        .map_err(|_| invalid())?;
                        resolved.add_root_collections(store, instance, &plan, actor, &mut state)?;
                        Ok(Some(state))
                    },
                );
                let instance = instance.map_err(|e| refuse_unfit(e, lock.as_deref()))?;
                return Ok(Value::Bytes(instance.instance_id.as_bytes().to_vec()));
            }
            (10, 3) => {
                let Value::Int(input) = arg(2)? else {
                    return Err(invalid());
                };
                let instance = fixed(first)?;
                let input = InputId((*input).try_into().map_err(|_| invalid())?);
                let installed = self
                    .instance_plan(peer, instance, None)
                    .ok_or(ReasonClass::NotFound)?;
                let mut resolved = arguments::Inputs::default();
                let binding = if resolved.instance(
                    self,
                    peer,
                    &installed.plan,
                    installed.hash,
                    input,
                    arg(3)?,
                )? {
                    resolved.bindings.remove(&input).ok_or_else(invalid)?
                } else {
                    self.binding(peer, arg(3)?)?
                };
                // The other inputs name the people of each role.
                let owner = Id::from_bytes(instance);
                let mut bindings = self.core.store().read(|s| s.bindings(owner))?;
                bindings.insert(input, binding);
                self.keep_readers(
                    &installed.plan,
                    installed.lock.as_deref(),
                    &mut bindings,
                    input,
                    actor,
                    Some(owner),
                )?;
                let mut binding = bindings.remove(&input).ok_or_else(invalid)?;
                if let Some(floor) = &floor {
                    self.stamp_binding(&mut binding, floor)?;
                }
                if matches!(&binding.source,Source::Value(v) if arguments::has_reference(&v.value))
                {
                    return Err(invalid());
                }
                let updates = arguments::rebind(self, peer, instance, input, &binding)?;
                let bound = self.core.bind_with(
                    session,
                    Id::from_bytes(instance),
                    input,
                    &binding,
                    time,
                    BindingWrites {
                        external: resolved.external,
                        rows: updates,
                    },
                );
                bound.map_err(|e| refuse_unfit(e, installed.lock.as_deref()))?;
            }
            (11, 1) => self
                .core
                .remove(session, Id::from_bytes(fixed(first)?), time)?,
            (12, 1) => self.core.forget(session, LineageId(fixed(first)?), time)?,
            (34, 2) => {
                let Value::Bool(never_relax) = arg(2)? else {
                    return Err(invalid());
                };
                let lineage = LineageId(fixed(first)?);
                self.core
                    .set_runtime_updates(session, lineage, *never_relax, time)?;
            }
            (13, 1) => {
                let image = super::branch::Image::fork(self, actor)?;
                let id = self.core.fork(
                    session,
                    n()?,
                    crate::persistence::encode(&image).map_err(|_| invalid())?,
                    time,
                )?;
                return Ok(Value::Bytes(id.to_le_bytes().to_vec()));
            }
            (14, 1) => {
                let id = n()?;
                let view = self.branch(peer, id).ok_or(ReasonClass::NotFound)?;
                if compiled.branch_len != Some(view.event_count)
                    || compiled.needs_retry(self.core.runtime_update_statements(actor)?)
                {
                    return Err(ReasonClass::Guard.into());
                }
                super::branch::Image::load(self, view)?;
                let mut previous = self.previous_locks(actor)?;
                let mut releases = BTreeMap::new();
                let directory = self
                    .application
                    .directory
                    .upgrade()
                    .ok_or(ReasonClass::Guard)?;
                let result = (|| {
                    let mut merge = self.core.begin_merge(session, id, time)?;
                    while let Some(mut replay) = merge.next(self, |live| &mut live.core)? {
                        let (live, step) = replay.parts();
                        let result = match step.input(&mut live.core) {
                            Ok(Replay::Apply(core, event)) => directory.replay_apply(
                                core,
                                &mut releases,
                                peer,
                                event,
                                live.instance,
                                id,
                            ),
                            Ok(Replay::Save(save)) => {
                                super::source::replay(save, compiled, peer, &mut previous)
                            }
                            Ok(Replay::Removed) => Ok(EventOutcome::Accepted(vec![])),
                            Ok(Replay::Event(..)) => live.replay(peer, step, id, &directory.policy),
                            Err(error) => Err(error),
                        };
                        replay.record(result)?;
                    }
                    let value = merge_value(&merge.report().outcomes);
                    merge.finish(&mut self.core, value)
                })();
                // Each replayed release commits independently of later steps.
                // Checkpoint even a committed prefix before leaving the turn.
                if !releases.is_empty() {
                    self.stages.extend(releases);
                    directory.refresh_following(self).map_err(|error| {
                        commonfabric_core_store::binding::Error::Io(std::io::Error::other(error))
                    })?;
                }
                return Ok(merge_value(&result?.outcomes));
            }
            (15, 1) => self.core.discard_branch(session, n()?)?,
            (16, 1 | 2) => {
                let sender = if args.len() == 2 {
                    PrincipalId(fixed(arg(2)?)?)
                } else {
                    actor
                };
                if sender != actor && !peer.access(self).is_some_and(|r| r.is_owner()) {
                    return Err(peer.missing_role(self, Role::Owner).into());
                }
                let mut text = crate::exec_core::PublishedText::default();
                let report = self
                    .core
                    .undo(session, sender, bytes(first)?, time, Some(&mut text));
                if text.refused {
                    return Err(ReasonClass::Unavailable.into());
                }
                return Ok(commonfabric_core_exec::space_instance::undo_result(
                    &report?,
                ));
            }
            _ => return Err(invalid()),
        }
        Ok(Value::Unit)
    }
}

pub(super) fn merge_value(outcomes: &[(u64, EventOutcome)]) -> Value {
    Value::Array(
        outcomes
            .iter()
            .map(|(ingress, outcome)| Some(merge_outcome(*ingress, outcome)))
            .collect(),
    )
}

fn merge_outcome(ingress: u64, outcome: &EventOutcome) -> Value {
    let (status, reason) = match MergeVerdict::from(outcome) {
        MergeVerdict::Committed => ("committed", None),
        MergeVerdict::Refused(class) => ("refused", Some(class)),
        MergeVerdict::Undisclosed => ("undisclosed", None),
    };
    let mut fields = BTreeMap::from([
        (1, Value::Bytes(ingress.to_le_bytes().to_vec())),
        (2, Value::text(&status.into())),
    ]);
    if let Some(class) = reason {
        fields.insert(3, Value::Enum(class.code().into()));
    }
    Value::Record(fields)
}

/// Describes the ordered outcomes returned by the reserved merge verb.
pub(super) fn merge_result() -> commonfabric_core_abi::describe::Type {
    use commonfabric_core_abi::describe::{Field, Type};
    let fields = [
        (1, "ingress", "bytes"),
        (2, "status", "text"),
        (3, "reason", "enum"),
    ]
    .into_iter()
    .map(|(id, name, ty)| Field {
        id,
        name: name.into(),
        optional: id == 3,
        label: "public".into(),
        ty: Type::Scalar(ty.into()),
    })
    .collect();
    Type::Array(Box::new(Type::Record(fields)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use commonfabric_core_ir::plan::RelationId;
    use commonfabric_core_store::{schema::RelationKey, sequencer::Unfit};

    #[test]
    fn the_log_names_the_field_that_its_table_cannot_hold() {
        let source = r#"
import {pattern, UI, type Default, type PatternState} from "@commonfabric/pattern-language";
type State = {tasks: Default<{title: string}[], []>};
export const Page = pattern((s: PatternState<State>) => ({[UI]: <p>{s.tasks.length}</p>}));
"#;
        let (_, compiled) = crate::directory::remote::tests::compile(source);
        let lock = compiled.updated_lock;
        let (path, &relation) = lock.relations.active.iter().next().unwrap();
        assert!(path.contains("tasks"), "{path}");
        let field = lock.fields[&relation].active["title"];
        let unfit = |field| {
            AdminError::Unfit(Unfit {
                relation: RelationKey {
                    lineage: LineageId([7; 32]),
                    relation: RelationId(relation),
                },
                field,
                reason: "why",
            })
        };
        let bytes = lock.to_json().unwrap().into_bytes();
        let named = format!("{:?}: ", format!("{path}.title"));
        let unnamed = format!("\"field {field} of relation {relation}\": ");
        for (field, lock, named) in [
            (Some(field), Some(&*bytes), named),
            (None, Some(&*bytes), "table cannot hold: lineage=".into()),
            (Some(field), Some(&b"{}"[..]), unnamed.clone()),
            (Some(field), None, unnamed),
        ] {
            let refused = refuse_unfit(unfit(field), lock);
            let class = ReasonClass::Unsupported(Unsupported::Tables);
            assert!(matches!(refused, AdminError::Refused(found) if found == class));
            let lines = crate::auth::LOGGED.take();
            assert!(lines.len() == 1 && lines[0].contains(&named), "{lines:?}");
        }
        let other = refuse_unfit(invalid(), Some(&bytes));
        assert!(matches!(other, AdminError::Refused(ReasonClass::Invalid)));
        assert!(crate::auth::LOGGED.take().is_empty());
    }
}
