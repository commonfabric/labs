//! Delivers verified member calls inside the originating event’s overlay.

use super::*;
use crate::directory::application::Controls;
use commonfabric_core_exec::{
    Reference, VerifiedPlan,
    across::transfer,
    eval::{EventAllocations, EventOrigin},
    members::Member,
    runtime::{
        Run, Staged, Together, admit_calls, caused_by,
        collaborative::{TextWrite, durable},
    },
};
use commonfabric_core_ir::collaborative::{
    Change as Replacement, Edit as Mapping, Error as Invalid,
};
use commonfabric_core_kernel::{Clearance, LabelDictionary, TimedLabel};
use std::{cell::RefCell, collections::VecDeque};

pub(super) struct Edit<'a> {
    pub input: InputId,
    pub part: bool,
    pub base: u64,
    pub changes: Vec<Replacement>,
    pub history: &'a collaborative::History,
}

/// Stages the exact mapped text, then admits the replacement through the VM.
/// A refusal discards the whole overlay, including its text operations.
pub(super) fn edit_text(
    evaluator: &Evaluator,
    dictionary: &mut LabelDictionary,
    labels: &LabelStore,
    overlay: &OverlayView,
    result: &mut EventOverlay,
    edit: Edit,
) -> HostResult<Result<u64, Invalid>> {
    let Edit {
        input,
        part,
        base,
        changes,
        history,
    } = edit;
    let plan = evaluator.plan().executable();
    let Some(address) = evaluator.world.inputs.get(&input) else {
        return Ok(Err(Invalid::Invalid));
    };
    let field = collaborative::field(plan, address);
    let version = match overlay.edit_text_of(
        result,
        field,
        Some(base),
        changes.clone(),
        part.then_some(plan),
    )? {
        Ok(version) => version,
        Err(e) => return Ok(Err(e)),
    };
    let Some(Stored::Text(bytes)) = result
        .upserts
        .last()
        .and_then(|(_, r)| r.fields.get(&field.field))
    else {
        return Err("Missing mapped text".into());
    };
    let mapped = Text::from_index_key(bytes).map_err(|_| "Invalid mapped text")?;
    let Ok(mut entry) = evaluator.admit_text(input, mapped, dictionary) else {
        return Ok(Err(Invalid::Invalid));
    };
    let Change::Set(_, _, value) = &entry.change else {
        return Err("Expected text field write".into());
    };
    let Some(class) = labels.find_class(dictionary.resolve(&value.label)?) else {
        return Ok(Err(Invalid::Invalid));
    };
    result.set_text_label(field, class)?;

    // The sequencer keeps its pending operations private. A later event in
    // this batch reads the same edit through the execution world's history.
    let state = evaluator
        .world
        .text
        .get(address)
        .ok_or("Missing text state")?;
    if version != state.version() + 1 {
        return Err("Text version mismatch".into());
    }
    let prior = state.since(base).map_err(|_| "Text version mismatch")?;
    let Value::Text(previous) = &*evaluator.world.rows[&address.0].fields[&address.1].value else {
        return Err("Expected text field".into());
    };
    let len = prior
        .first()
        .map_or_else(|| previous.to_utf16().len() as u32, Mapping::input_len);
    let mapped = Mapping::new(len, changes)
        .and_then(|change| prior.iter().try_fold(change, |c, e| c.map(e, false)))
        .map_err(|_| "Inconsistent text history")?;
    entry.text = Some(TextWrite::Edit(mapped));
    history.stage(plan, entry);
    Ok(Ok(version))
}

pub(super) type Routes = BTreeMap<([u8; 32], InterfaceId, Id), Option<PlanHash>>;

#[derive(Default)]
pub(super) struct Edits {
    edited: BTreeSet<commonfabric_core_exec::RowKey>,
    written: BTreeSet<(commonfabric_core_exec::RowKey, FieldId)>,
    structural: bool,
    /// Whether a change is a request to a service.
    requests: bool,
    text: Vec<Staged>,
}

/// Labels of an event's writes that the space does not store yet and may add.
/// The batch adds them and runs the event again.
#[derive(Debug)]
pub(super) struct NewClasses(pub Vec<FactoredLabel>);

impl std::fmt::Display for NewClasses {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("New label classes")
    }
}

impl std::error::Error for NewClasses {}

/// What decided an event whose handlers were not all checked against it. The space runs
/// the event again with this label ([`Together`]).
#[derive(Debug)]
pub(super) struct Decided(pub FactoredLabel);

impl std::fmt::Display for Decided {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("A called handler read more than its caller")
    }
}

impl std::error::Error for Decided {}

impl Edits {
    /// Stages a defaulted singleton on its first edit. The history writer
    /// needs the same predecessor and labels that the viewer received.
    pub(super) fn seed_text(
        tx: &Transaction,
        plan: &ExecutablePlan,
        projection: &world::Projection,
        input: InputId,
        result: &mut EventOverlay,
    ) -> HostResult<()> {
        let (row, _) = projection
            .world
            .inputs
            .get(&input)
            .ok_or("Missing editor input")?;
        if tx
            .overlay
            .get(key(plan, row.relation), row.id.as_bytes())?
            .is_none()
        {
            Self {
                edited: [row.clone()].into(),
                ..Default::default()
            }
            .persist(tx, plan, projection, result)?;
        }
        Ok(())
    }

    pub fn apply(
        &mut self,
        world: &mut commonfabric_core_exec::World,
        partition: u32,
        run: &Run,
        mut allocations: Option<&mut Vec<u8>>,
    ) -> HostResult<()> {
        let mut reordered = BTreeSet::new();
        for entry in &run.changes {
            if let Change::Set(row, field, _) = &entry.change {
                self.written.insert((row.clone(), *field));
            } else {
                self.structural = true;
            }
            if entry.text.is_some() || matches!(&entry.change, Change::Create(..)) {
                self.text.push(entry.clone());
            }
            match &entry.change {
                Change::Create(row, _) => {
                    reordered.insert(row.relation);
                    if let Some(allocations) = &mut allocations {
                        let created = run
                            .observations
                            .allocations
                            .get(&row.id)
                            .ok_or("Missing creation cause")?;
                        allocations.extend_from_slice(&created.site.0);
                        allocations.extend_from_slice(&created.ordinal.to_le_bytes());
                        allocations.extend_from_slice(row.id.as_bytes());
                    }
                    self.edited.insert(row.clone());
                }
                Change::Set(..) if matches!(entry.text, Some(TextWrite::Edit(_))) => {}
                Change::Remove(row) | Change::Set(row, ..) => {
                    self.edited.insert(row.clone());
                }
                Change::MoveAfter(row, _) => {
                    reordered.insert(row.relation);
                }
                Change::Enqueue(..) => self.requests = true,
                Change::SendMember(..) => {}
                _ => return Err("Unsupported effect destination".into()),
            }
        }
        let bounds = |relation| {
            let key = |byte| commonfabric_core_exec::RowKey {
                relation,
                id: Id::from_bytes([byte; 32]),
            };
            key(0)..=key(255)
        };
        let positions = reordered
            .iter()
            .flat_map(|&r| world.row_order.range(bounds(r)))
            .map(|(k, (pos, _))| (k.clone(), *pos))
            .collect::<BTreeMap<_, _>>();
        apply_rows(world, &run.changes, &partition.to_le_bytes());
        for relation in reordered {
            for (k, (position, _)) in world.row_order.range(bounds(relation)) {
                if positions.get(k) != Some(position) {
                    self.edited.insert(k.clone());
                }
            }
        }
        Ok(())
    }

    pub fn persist(
        self,
        tx: &Transaction,
        plan: &ExecutablePlan,
        projection: &world::Projection,
        result: &mut EventOverlay,
    ) -> HostResult<()> {
        self.persist_rows(
            &RowContext {
                instance: projection.instance,
                host: tx.host,
                actor: tx.request.session,
                labels: tx.labels,
                overlay: tx.overlay,
            },
            plan,
            projection,
            result,
        )
    }

    fn persist_rows(
        self,
        context: &RowContext,
        plan: &ExecutablePlan,
        projection: &world::Projection,
        result: &mut EventOverlay,
    ) -> HostResult<()> {
        if self.requests {
            return Err("A queued event cannot send a request to a service".into());
        }
        let RowContext {
            instance,
            host,
            actor,
            labels,
            overlay,
        } = *context;
        let partition = partition(actor.principal);
        let dictionary = &projection.dictionary;
        let world = &projection.world;
        // A row that refers to a new class is never committed, so any number
        // stands for it until the loop has found the others.
        let new = RefCell::new(Vec::<FactoredLabel>::new());
        let incomplete = std::cell::Cell::new(false);
        let find = |shape: &FactoredLabel| {
            labels.find_class(shape).or_else(|| {
                let mut new = new.borrow_mut();
                if !new.contains(shape) {
                    new.push(shape.clone());
                }
                incomplete.set(true);
                Some(0)
            })
        };
        let resolve = |label: &TimedLabel| -> HostResult<u32> {
            find(dictionary.resolve(label)?).ok_or_else(|| "Uninstalled write class".into())
        };
        let mut initial = BTreeMap::new();
        let mut edits = BTreeSet::new();
        for entry in &self.text {
            match (&entry.change, &entry.text) {
                (Change::Create(key, row), _) => {
                    initial.insert(key, row);
                }
                (Change::Set(key, field, _), Some(TextWrite::Edit(_))) => {
                    edits.insert((key, *field));
                }
                _ => {}
            }
        }
        let session_only = !self.structural
            && !self.written.is_empty()
            && self.written.iter().all(|(key, field)| {
                plan.interface.field_scopes.get(&FieldUse {
                    relation: key.relation,
                    field: *field,
                }) == Some(&Scope::PerSession)
            });
        for row_key in self.edited {
            let r = row_key.relation;
            let k = key(plan, r);
            let scope = &plan.relations[&r].scope;
            if *scope == Scope::PerSession {
                continue;
            }
            let id = *row_key.id.as_bytes();
            let before = overlay.get(k, &id)?;
            let state = &host.installations[&instance];
            let owner = if let Some(directory) = &state.selection.directory {
                // The directory takes the events that write to such a list.
                if directory.borrowed.contains_key(&r) {
                    return Err("Borrowed collection is read-only".into());
                }
                crate::directory::application::owner(instance, actor.principal.0, *scope)
            } else if *scope == Scope::PerSpace {
                instance
            } else {
                actor.principal.0
            };
            if before.as_ref().is_some_and(|row| {
                !state
                    .selection
                    .visible(r, *scope, row.partition, row.owner, actor.principal)
            }) {
                return Err("Row belongs to another instance".into());
            }
            let Some(data) = world.rows.get(&row_key) else {
                if before.is_some() {
                    if !plan.sub_plans.is_empty()
                        || plan
                            .interface
                            .field_scopes
                            .iter()
                            .any(|(column, scope)| column.relation == r && *scope == Scope::PerUser)
                    {
                        result.remove_owned.push(row_key.id);
                    }
                    result.deletes.push((k, id));
                }
                continue;
            };
            let mut row = before.unwrap_or_else(|| {
                empty(
                    id,
                    owner,
                    if *scope == Scope::PerSpace {
                        0
                    } else {
                        partition
                    },
                    &host.indexes[&k],
                )
            });
            if row.issuer.is_none() && matches!(plan.relations[&r].kind, RowKind::Statement { .. })
            {
                row.issuer = Some(actor.principal.0);
            }
            incomplete.set(false);
            row.labels.existence = resolve(&data.existence)?;
            row.occurrence = world
                .row_order
                .get(&row_key)
                .map(|(n, _)| n.to_be_bytes().to_vec());
            row.rewrite(&plan.relations[&r], initial.contains_key(&row_key));
            for (field, value) in &data.fields {
                // A borrowed value must not become local state when a
                // handler updates another field of the same singleton.
                if state.external(r, *field) {
                    row.fields.remove(&field.0);
                    row.field_labels.remove(&field.0);
                    continue;
                }
                let column = FieldUse {
                    relation: r,
                    field: *field,
                };
                let written = self.written.contains(&(row_key.clone(), *field));
                if let Some(scope) = plan.interface.field_scopes.get(&column) {
                    let def = &plan.relations[&r].fields[field];
                    // The shared occurrence stores only the declared default.
                    let default = checked(columns::default(plan, def))?;
                    if written || initial.contains_key(&row_key) {
                        let value = commonfabric_core_store::instances::Labeled {
                            label: resolve(&value.label)?,
                            value: checked(columns::encode(plan, def, value))?,
                        };
                        // Everyone reads the default, so a new row that has it
                        // needs no value of its creator.
                        let unchanged = !written && value.value == default;
                        match scope {
                            _ if unchanged && value.label == row.labels.existence => {}
                            Scope::PerUser => {
                                result
                                    .owned
                                    .push(commonfabric_core_store::sequencer::OwnedWrite {
                                        lineage: plan.header.lineage,
                                        site: columns::flag_key(plan, &column),
                                        owner: row_key.id,
                                        value,
                                    })
                            }
                            Scope::PerSession if host.directory_links.contains_key(&actor.id) => {
                                host.columns.stage(
                                    actor.id,
                                    overlay.ingress(),
                                    (
                                        host.roots.space,
                                        instance,
                                        projection.plan.ok_or("Missing occurrence plan")?,
                                        id,
                                        column,
                                    ),
                                    value,
                                );
                            }
                            // This creator has no session to keep the value in.
                            // The row's own label, which the default gets, has
                            // the confidentiality of every value in the `push`.
                            _ if unchanged => {}
                            _ => return Err("Unbound occurrence field".into()),
                        }
                    }
                    let stored = (&mut row.fields, &mut row.field_labels);
                    let existence = row.labels.existence;
                    columns::share(
                        (*field, def),
                        stored,
                        &mut row.reference_labels,
                        default,
                        existence,
                    );
                    continue;
                }
                // The event may have read less than is stored: it reads a
                // reference to a removed row as absent (DATA-15) and may
                // lack the pattern a stored reference names (DATA-72).
                if !written && row.has_stored(field.0, plan.relations[&r].fields[field].ty.optional)
                {
                    continue;
                }
                // Stage ordinary columns first. Each text edit consumes its
                // predecessor's string, including a row created in this run.
                let value = if edits.contains(&(&row_key, *field)) {
                    if row.fields.contains_key(&field.0) {
                        continue;
                    }
                    initial
                        .get(&row_key)
                        .and_then(|row| row.fields.get(field))
                        .ok_or("Missing initial text")?
                } else {
                    value
                };
                row.fields.remove(&field.0);
                row.reference_labels.remove(&field.0);
                row.field_labels.insert(field.0, resolve(&value.label)?);
                if !matches!(*value.value, Value::Undefined) {
                    row.fields.insert(
                        field.0,
                        checked(client::encode_field(
                            plan,
                            plan.relations[&r].fields[field].ty.ty,
                            value,
                        ))?,
                    );
                }
            }
            if session_only {
                continue;
            }
            let def = &plan.relations[&r];
            let lacks = |(id, column): (&FieldId, &FieldDef)| {
                !column.ty.optional
                    && !row.fields.contains_key(&id.0)
                    && !row.field_labels.contains_key(&id.0)
            };
            if def.fields.iter().any(lacks) {
                let lock = state.selection.directory.as_ref();
                let lock = lock.and_then(|directory| directory.lock.as_deref());
                let wished = crate::directory::application::wish_columns(plan, lock);
                let labeled: BTreeSet<_> = row.field_labels.keys().copied().collect();
                crate::directory::application::label_absent(def, &mut row, |field| {
                    let column = FieldUse { relation: r, field };
                    labeled.contains(&field.0)
                        || wished.contains(&column)
                        || state.external(r, field)
                });
            }
            // The label of an index follows from the classes of the fields.
            if !incomplete.get() {
                index_classes(&mut row, def, labels, find)?;
            }
            result.upserts.push((k, row));
        }
        for entry in self.text {
            let (Change::Set(row, ..) | Change::Create(row, _)) = &entry.change else {
                continue;
            };
            if entry.text.is_none()
                || plan.relations[&row.relation].scope == Scope::PerSession
                || !world.rows.contains_key(row)
            {
                continue;
            }
            durable::stage(
                overlay,
                result,
                &entry,
                |address| Ok(collaborative::field(plan, address)),
                |label| resolve(label).map_err(|_| binding::Error::Format("Missing text class")),
            )?;
            projection.history.stage(plan, entry);
        }
        match new.into_inner() {
            new if new.is_empty() => Ok(()),
            new => Err(NewClasses(new).into()),
        }
    }
}

// Only a public, unambiguous binding in the sender's installed collection
// can select a destination for a public send. Occurrence IDs are not handles.
pub(super) fn prepare(
    store: &Store,
    state: &install::State,
    assets: &PlanAssets,
    reader: &VerifiedPlan,
    target: &EventTarget,
    routes: &mut Routes,
    pending: &mut Vec<([u8; 32], PlanHash, HandlerId)>,
) -> HostResult<()> {
    let EventTarget::Member { interface, verb } = *target else {
        return Ok(());
    };
    let plan = reader.executable();
    let mut candidates = BTreeSet::new();
    store.read(|snapshot| {
        for (&id, binding) in &state.members {
            let Some(input) = plan.inputs.get(&InputId(id)) else {
                continue;
            };
            if plan.types[input.ty.0 as usize]
                != (TypeDef::Reference {
                    kind: RefKind::Members { interface },
                })
            {
                continue;
            }
            let collection = Id::from_bytes(binding.collection);
            let order = FieldId(binding.order);
            let mut count = 0;
            snapshot.scan_interface(collection, order, false, |_, row| {
                count += 1;
                if count > 65_536 {
                    return Err(binding::Error::Format("Member input limit exceeded"));
                }
                if row.existence != 0 {
                    return Ok(true);
                }
                let id = Id::from_bytes(row.instance);
                if snapshot.instance_label(id)?.is_some_and(|class| class != 0) {
                    return Ok(true);
                }
                let hash = PlanHash(row.plan);
                let route = routes
                    .entry((state.owner, interface, id))
                    .or_insert(Some(hash));
                if *route != Some(hash) {
                    *route = None;
                }
                candidates.insert((row.instance, hash));
                Ok(true)
            })?;
        }
        Ok(())
    })?;
    for (instance, hash) in candidates {
        if let Some(asset) = assets.installed_plan(hash)
            && let Ok(handler) = reader.member_verb(interface, verb, &asset.installed.verified())
        {
            pending.push((instance, hash, handler));
        }
    }
    Ok(())
}

struct RowContext<'a, 'store> {
    instance: [u8; 32],
    host: &'a BrowserBindings,
    actor: ActingSession,
    labels: &'a LabelStore,
    overlay: &'a OverlayView<'store>,
}

pub(super) struct Transaction<'a, 'store> {
    pub host: &'a BrowserBindings,
    pub request: &'a AdmittedRequest,
    pub labels: &'a LabelStore,
    pub overlay: &'a OverlayView<'store>,
    pub allocations: &'a EventAllocations,
}

pub(super) struct Participant {
    pub projection: world::Projection,
    pub edits: Edits,
    pub tab: columns::Tab,
}

fn sends(
    hash: ([u8; 32], PlanHash),
    run: Run,
) -> impl Iterator<Item = (([u8; 32], PlanHash), Staged)> {
    run.changes
        .into_iter()
        .filter(|entry| matches!(entry.change, Change::SendMember(..)))
        .map(move |entry| (hash, entry))
}

impl Transaction<'_, '_> {
    /// Runs the member calls of `run`, and those that they cause. Returns the
    /// tab's values that they left, or the disposition of an event that it
    /// refuses. `together` has the run of the event's own handler. What `viewer`
    /// learns of the outcome joins `observation`.
    ///
    /// A called verb runs in the tab of its caller. It reads the session fields
    /// that the server holds for the member, under those in `carried`, which the
    /// browser holds. No row of the store has what it changes there (CLIENT-54).
    /// The evaluator checks each write without a gesture (T-LABEL-38).
    #[allow(clippy::too_many_arguments)]
    pub fn deliver(
        &self,
        worlds: &mut Worlds,
        (root, parent): (PlanHash, Participant),
        (run, mut together): (Run, Together),
        decided: Option<&FactoredLabel>,
        carried: Option<&columns::Carried>,
        (viewer, observation): (&Clearance, &mut Option<ObservationLabel>),
        budget: u64,
        result: &mut EventOverlay,
    ) -> HostResult<Delivery> {
        let mut hidden = false;
        let host = self.host;
        let actor = self.request.session;
        let root = (self.request.target.instance, root);
        let mut participants = BTreeMap::from([(root, parent)]);
        // Without fuel the first step is refused, with its label.
        let mut fuel = budget.saturating_sub(run.fuel_used.max(1));
        let mut pending = VecDeque::from_iter(sends(root, run));
        while let Some((hash, entry)) = pending.pop_front() {
            let reader = host.assets.entries[&hash.1].installed.verified();
            let Change::SendMember(target, interface, _, _) = &entry.change else {
                continue;
            };
            let stopped = |error: commonfabric_core_exec::Refusal| {
                Delivery::stopped(hidden, error.disposition())
            };
            let Value::Reference(Reference::Handle(instance)) = *target.value else {
                return Ok(stopped(commonfabric_core_exec::Refusal::InvalidInput));
            };
            let Some(plan) = host
                .routes
                .get(&(hash.0, *interface, instance))
                .copied()
                .flatten()
            else {
                return Ok(stopped(commonfabric_core_exec::Refusal::Missing));
            };
            let provider = host
                .assets
                .installed_plan(plan)
                .ok_or("Uninstalled provider")?
                .installed
                .verified();
            let definition = provider.executable();
            let destination = (*instance.as_bytes(), plan);
            let policy = host.policy(
                destination.0,
                definition,
                self.labels,
                actor,
                self.request.admitted_at_ms(),
                None,
            )?;
            if !participants.contains_key(&destination) {
                let projection = &mut *worlds.project(
                    &provider,
                    host.viewer(
                        actor,
                        policy.instance,
                        columns::Source::Overlay(self.overlay),
                    ),
                    &policy,
                    self.labels,
                    host.root.as_ref().ok_or("Missing image")?,
                    Some(self.overlay),
                )?;
                let mut projection = std::mem::take(projection);
                let mut tab = columns::Tab::default();
                if let Some(carried) = carried {
                    let dictionary = &mut projection.dictionary;
                    let world = &mut projection.world;
                    host.show_fields(
                        actor.id,
                        &provider,
                        &policy,
                        Some(self.overlay),
                        world,
                        dictionary,
                    )?;
                    let supplied = client::supplied_label(subject(actor.principal));
                    let supplied = dictionary.intern(supplied)?;
                    let (session, _) =
                        checked(policy.session(&host.browser(actor), 0, dictionary))?;
                    let source = &participants[&root].projection.dictionary;
                    let brought = tab.carry(
                        carried,
                        Some(source),
                        definition,
                        &policy,
                        world,
                        &session,
                        &supplied,
                        dictionary,
                    );
                    if brought.is_none() {
                        return Ok(Delivery::stopped(hidden, refused(ReasonClass::Invalid)));
                    }
                    tab.expect(host.session_lists(actor.id, destination, Some(self.overlay)));
                }
                let participant = Participant {
                    projection,
                    edits: Edits::default(),
                    tab,
                };
                participants.insert(destination, participant);
            }
            let source = &mut participants.get_mut(&hash).unwrap().projection.dictionary;
            let (handler, argument) = match (Member { instance, plan })
                .resolve_send(&reader, &provider, &entry, source)
            {
                Ok(arguments) => arguments,
                Err(error) => return Ok(stopped(error)),
            };
            // What chose the receiver also decides why a call fails.
            let told = observed(source, viewer, &argument.label);
            let mut learned = |more| {
                let own = observation.take();
                *observation = joined(own, more);
            };
            let person = role(actor.principal, &host.roots.roles);
            if definition.interface.owner_handlers.contains(&handler) && person != Some(Role::Owner)
            {
                let class = ReasonClass::missing_role(person, Role::Owner);
                learned(told);
                return Ok(Delivery::stopped(hidden, refused(class)));
            }
            let mut target = participants.remove(&destination).unwrap();
            let projection = &mut target.projection;
            let dictionary = &mut projection.dictionary;
            let argument = if destination == hash {
                argument
            } else {
                match transfer(
                    &argument,
                    &participants[&hash].projection.dictionary,
                    dictionary,
                ) {
                    Ok(argument) => argument,
                    Err(error) => return Ok(stopped(error)),
                }
            };
            let connection = host.browser(actor);
            let (mut session, actor_display) = checked(policy.session(&connection, 0, dictionary))?;
            let display = checked(super::told(
                &policy,
                host.roots.limit(actor),
                &connection,
                dictionary,
            ))?
            .unwrap_or(actor_display);
            if let Some(directory) = &host.installations[&policy.instance].selection.directory {
                session.bind_owner(subject(directory.creator).as_str().into());
            }
            if let Some(auth) = host.roots.sessions.get(&actor.id) {
                session.bind_session_key(auth.signer().as_str().into());
            }
            let world = &mut projection.world;
            admit_calls(definition, handler, world, dictionary)?;
            let bindings = Default::default();
            let authority = Default::default();
            let mut evaluator = Evaluator::new(
                &provider,
                world,
                &session,
                host.identity.as_ref().ok_or("Missing mint")?,
                &bindings,
                &authority,
            );
            evaluator.origin = EventOrigin::Engine;
            evaluator.allocations = Some(self.allocations);
            let trigger = caused_by(&argument.label, dictionary)?;
            evaluator.trigger = Some(&trigger);
            let decided = decided.map(|label| dictionary.intern(label.clone()));
            let decided = decided.transpose()?;
            evaluator.together = decided.as_ref();
            if !target.tab.may_name(&evaluator, dictionary) {
                learned(told);
                return Ok(Delivery::stopped(hidden, refused(ReasonClass::NotFound)));
            }
            let handler_def = &definition.handlers[&handler];
            let mut args = vec![argument];
            for &id in handler_def.state.values() {
                match evaluator.input(id, dictionary) {
                    Ok(input) => args.push(input),
                    Err(error) => return Ok(stopped(error)),
                }
            }
            let (execution, outcome) = evaluator.invoke_labeled(
                handler,
                args,
                self.request.ingress(),
                dictionary,
                fuel,
                &display,
            );
            learned(outcome);
            let mut next = match execution {
                Ok((next, disposition)) => {
                    hidden |= matches!(disposition, Disposition::Undisclosed);
                    next
                }
                Err(disposition) => {
                    return Ok(Delivery::stopped(hidden, disposition));
                }
            };
            fuel = fuel.saturating_sub(next.fuel_used.max(1));
            // An event names each value that the tab has changed, unless the browser
            // is of an earlier build.
            let sessions = &host.roots.sessions;
            let named = sessions.get(&actor.id).is_some_and(|s| s.called_values);
            let held = host.browser_holds(actor.id, destination.0, plan);
            let owner = (destination.0, policy.partition);
            if carried.is_some() && target.tab.lacks(definition, owner, &next, held, named) {
                return Ok(Delivery::stopped(hidden, refused(ReasonClass::Unavailable)));
            }
            if client::tab_lists::leaves_row(definition, &next) {
                return Ok(Delivery::stopped(hidden, refused(ReasonClass::Invalid)));
            }
            let space = &host.roots.space;
            if let Some(disposition) =
                next.refuse_foreign_files(space, definition, &display, dictionary)
            {
                return Ok(Delivery::stopped(hidden, disposition));
            }
            together.ran(&next, dictionary)?;
            let left = target.tab.record(definition, handler, &mut next, |_| false);
            let partition = policy.partition.to_le_bytes();
            commonfabric_core_exec::runtime::apply_rows(world, left, &partition);
            target.edits.apply(world, policy.partition, &next, None)?;
            participants.insert(destination, target);
            pending.extend(sends(destination, next));
        }
        let root = participants.get_mut(&root).unwrap();
        if let Some(more) = together.missing(&mut root.projection.dictionary)? {
            // The second run gives every handler the label of all of them.
            return Err(match decided {
                None => Decided(more).into(),
                Some(_) => "A change does not carry what the event's handlers read".into(),
            });
        }
        let mut left = Vec::new();
        for (&(instance, hash), participant) in &mut participants {
            let plan = host.assets.entries[&hash].installed.verified();
            let Participant {
                projection, tab, ..
            } = participant;
            let world = &projection.world;
            let labels = &mut projection.dictionary;
            match host.left_in_tab(actor, instance, &plan, tab, world, labels)? {
                Ok(of_instance) => left.push(of_instance),
                Err(class) if carried.is_some() => {
                    return Ok(Delivery::stopped(hidden, refused(class)));
                }
                Err(_) => {}
            }
        }
        let mut new = Vec::new();
        for ((_, hash), participant) in participants {
            let plan = host.assets.entries[&hash].installed.verified();
            let Participant {
                projection, edits, ..
            } = participant;
            match edits.persist(self, plan.executable(), &projection, result) {
                Ok(()) => {}
                Err(error) => new.extend(error.downcast::<NewClasses>()?.0),
            }
        }
        if !new.is_empty() {
            return Err(NewClasses(new).into());
        }
        Ok(Delivery::Applied { hidden, left })
    }
}

/// The tab's values that one event left for one instance.
pub(super) struct Left {
    pub instance: [u8; 32],
    pub plan: PlanHash,
    /// The fields that the server keeps for the session.
    pub fields: Controls,
    /// The fields that the page of the event shows now.
    pub edits: Controls,
    /// The lists that called handlers changed, and the fields that they set.
    pub lists: BTreeSet<RelationId>,
    pub given: BTreeSet<FieldUse>,
    /// What the browser learns.
    pub changes: Option<client::TabChanges>,
}

impl BrowserBindings {
    /// Collects what the runs of an event left for one instance.
    pub(super) fn left_in_tab(
        &self,
        actor: ActingSession,
        instance: [u8; 32],
        plan: &VerifiedPlan,
        tab: &columns::Tab,
        world: &commonfabric_core_exec::World,
        labels: &mut commonfabric_core_kernel::LabelDictionary,
    ) -> HostResult<Result<Left, ReasonClass>> {
        let hash = plan.hash();
        let owner = (instance, super::partition(actor.principal));
        let own = tab.of_event;
        let session = self.roots.sessions.get(&actor.id);
        let named = session.is_some_and(|session| session.called_values);
        let told = match session {
            // An older browser cannot read what a call left.
            Some(session) if own || named => session.told(),
            _ => client::Told::Nothing,
        };
        let changes = match tab.left(plan.executable(), world, owner, (told, named), labels) {
            Ok(changes) => changes,
            Err(class) => return Ok(Err(class)),
        };
        // The browser keeps the values of the page that sent the event.
        let kept = !own || tab.called() || !self.browser_holds(actor.id, instance, hash);
        let fields = if kept {
            checked(tab.kept(plan.executable(), owner, labels))?
        } else {
            Controls::new()
        };
        let edits = if own {
            checked(tab.edits(plan.executable(), owner, labels))?
        } else {
            Controls::new()
        };
        Ok(Ok(Left {
            instance,
            plan: hash,
            fields,
            edits,
            lists: tab.changed_lists(owner),
            given: tab.given(owner),
            changes: changes.filter(|changes| own || !changes.is_empty()),
        }))
    }
}

pub(super) enum Delivery {
    Applied { hidden: bool, left: Vec<Left> },
    Stopped(Disposition),
}

impl Delivery {
    /// Withholds a failure that depends on an undisclosed call.
    fn stopped(hidden: bool, disposition: Disposition) -> Self {
        Self::Stopped(if hidden {
            Disposition::Undisclosed
        } else {
            disposition
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use commonfabric_core_compiler::{
        CompileRequest, CompileResponse, LockMode, compile_in_process,
    };
    use commonfabric_core_exec::Datum;
    use commonfabric_core_store::sequencer::text;

    #[test]
    fn a_handler_and_two_editors_share_one_batch_and_restore_its_range() {
        let source = r#"
import {handler,pattern,type PatternState,type Default,type Text,type TextRange,UI} from "@commonfabric/pattern-language";
interface Note {body:Default<Text,"abc">;mark?:TextRange;title:Default<string,"note">}
const stamp=handler<void,Note>((_,s)=>{
  s.mark=s.body.range(1,2,0);
  s.body.applyChanges([{from:0,to:0,insert:"!"}]);
});
export default pattern((s:PatternState<Note>)=>({body:s.body,[UI]:<cf-code-editor $value={s.body}/>,stamp:stamp(s)}));
"#;
        let response = compile_in_process(&CompileRequest {
            entry: "main.tsx".into(),
            modules: [("main.tsx".into(), source.into())].into(),
            lock: None,
            edits: Default::default(),
            lock_mode: LockMode::Init,
            limits: Default::default(),
        });
        let CompileResponse::Analyzed {
            executable: Some(executable),
            ..
        } = response
        else {
            panic!("{response:?}")
        };
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("note.plan");
        let mut note = decode_executable(&executable.plan_bytes).unwrap();
        let interface = InterfaceId(42);
        let export = ExportFieldId(0);
        let view = note.interface.text_exports.keys().next().unwrap();
        let body = &note.interface.outputs[view];
        let column = ContractField {
            name: body.name.clone(),
            ty: body.fields.values().next().unwrap().ty.clone(),
        };
        note.interface.provides.insert(
            interface,
            MinimumInterface {
                inputs: Default::default(),
                outputs: [(export, column)].into(),
                queries: Default::default(),
                verbs: Default::default(),
                allow_skip: false,
            },
        );
        note.interface
            .text_contracts
            .insert(interface, [(export, false)].into());
        std::fs::write(&path, encode_executable(&note).unwrap()).unwrap();
        let assets = Arc::new(PlanAssets::load(&[path]).unwrap());
        let verified = assets.roots().next().unwrap().1.installed.verified();
        let plan = verified.executable();
        let input = *plan
            .interface
            .text_editors
            .values()
            .next()
            .unwrap()
            .values()
            .next()
            .unwrap();
        let mut columns = plan.relations.values().flat_map(|r| &r.fields);
        let (&title, _) = columns
            .find(|(_, f)| f.storage == StorageClass::Column && f.default.is_some())
            .unwrap();
        let mut boot = Bootstrap::default();
        for (&id, def) in &plan.inputs {
            if let TypeDef::Reference {
                kind: RefKind::Writable { row_type, field } | RefKind::FieldRef { row_type, field },
            } = plan.types[def.ty.0 as usize]
            {
                let (&relation, _) = plan
                    .relations
                    .iter()
                    .find(|(_, r)| r.row_type == row_type)
                    .unwrap();
                boot.inputs.push([id.0, relation.0, field.0]);
            }
        }
        let alice = PrincipalId([1; 32]);
        let bob = PrincipalId([2; 32]);
        let mut core = ExecSpaceCore::new(assets.clone(), vec![alice, bob], boot);
        let database = dir.path().join("note.db");
        let mut store = Store::open(&database).unwrap();
        core.open(&mut store).unwrap();
        let host = &core.bindings;
        let labels = LabelStore::open(&store).unwrap();
        let image = core.image.as_mut().unwrap();
        world::promote(
            &Default::default(),
            image,
            &store,
            plan,
            plan.relations.keys().copied().collect(),
        )
        .unwrap();
        let mut worlds = Worlds::default();
        let before = commonfabric_core_store::binding::thread_io();
        worlds.batch.begin();
        let events = [alice, bob, bob]
            .into_iter()
            .enumerate()
            .map(|(i, principal)| QueuedEvent {
                ingress: i as u64 + 1,
                principal: principal.0,
                target: vec![1],
                retry_key: None,
                plan_hash: verified.hash().0,
                arguments: vec![],
                evidence: None,
                admitted_at_ms: 0,
                random_seed: [0; 32],
                provenance: None,
            })
            .collect();
        let mut target = None;
        assert_eq!(
            commonfabric_core_store::binding::thread_io().opens,
            before.opens
        );
        let report = Sequencer::open(&mut store, Default::default())
            .unwrap()
            .submit(
                events,
                &mut |event: &QueuedEvent, overlay: &mut OverlayView| {
                    let actor = ActingSession {
                        id: SessionId(event.ingress),
                        principal: PrincipalId(event.principal),
                    };
                    let policy = host
                        .policy(
                            host.configured_state(plan.header.lineage).unwrap().owner,
                            plan,
                            &labels,
                            actor,
                            0,
                            None,
                        )
                        .unwrap();
                    let before = commonfabric_core_store::binding::thread_io();
                    let mut guard = worlds
                        .project(
                            &verified,
                            actor.principal,
                            &policy,
                            &labels,
                            image.sequenced(),
                            Some(overlay),
                        )
                        .unwrap();
                    assert_eq!(
                        commonfabric_core_store::binding::thread_io().opens,
                        before.opens
                    );
                    let projection = &mut *guard;
                    let world = &mut projection.world;
                    let address = &world.inputs[&input];
                    target = Some(collaborative::field(plan, address));
                    assert_eq!(world.text[address].version(), event.ingress - 1);
                    let dictionary = &mut projection.dictionary;
                    let (session, viewer) =
                        policy.session(&host.browser(actor), 0, dictionary).unwrap();
                    let bindings = Default::default();
                    let authority = Default::default();
                    let evaluator = Evaluator::new(
                        &verified,
                        world,
                        &session,
                        host.identity.as_ref().unwrap(),
                        &bindings,
                        &authority,
                    );
                    let mut result = EventOverlay::new(EventOutcome::Accepted(vec![]));
                    if event.ingress == 2 {
                        let (&handler, def) = plan.handlers.iter().next().unwrap();
                        let mut args = vec![Datum::new(
                            Value::Record(Default::default()),
                            dictionary.public(),
                        )];
                        for &binding in def.state.values() {
                            args.push(evaluator.input(binding, dictionary).unwrap());
                        }
                        let (run, _) = evaluator
                            .invoke(handler, args, event.ingress, dictionary, 1_000_000, &viewer)
                            .unwrap();
                        let mut edits = Edits::default();
                        edits.apply(world, policy.partition, &run, None).unwrap();
                        // The title reads as absent, as a reference to a removed
                        // row does. The handler does not write it.
                        let absent = Datum::new(Value::Undefined, dictionary.public());
                        for row in world.rows.values_mut() {
                            row.fields.insert(title, absent.clone());
                        }
                        edits
                            .persist_rows(
                                &RowContext {
                                    instance: policy.instance,
                                    host,
                                    actor,
                                    labels: &labels,
                                    overlay,
                                },
                                plan,
                                projection,
                                &mut result,
                            )
                            .unwrap();
                    } else {
                        let edit = Edit {
                            input,
                            part: false,
                            base: 0,
                            history: &projection.history,
                            changes: vec![Replacement {
                                from: 0,
                                to: 0,
                                insert: vec![if event.ingress == 1 { 65 } else { 66 }],
                            }],
                        };
                        assert_eq!(
                            edit_text(&evaluator, dictionary, &labels, overlay, &mut result, edit)
                                .unwrap(),
                            Ok(event.ingress)
                        );
                    }
                    drop(guard);
                    worlds.observe(&result);
                    Ok(result)
                },
                Default::default(),
            )
            .unwrap();
        assert_eq!(report.physical_row_writes, 1);
        worlds.batch.finish();
        drop(store);
        let store = Store::open(database).unwrap();
        let target = target.unwrap();
        store
            .reader()
            .unwrap()
            .read(|snapshot| {
                assert_eq!(text::version(snapshot, target)?, 3);
                let row = snapshot.get(target.relation, &target.row)?.unwrap();
                assert_eq!(row.fields[&target.field], Stored::Text(b"!ABabc".to_vec()));
                assert_eq!(row.fields[&title.0], Stored::Text(b"note".to_vec()));
                let positions = text::anchors(snapshot, target)?;
                assert_eq!(
                    positions.iter().map(|a| a.offset).collect::<Vec<_>>(),
                    [4, 5]
                );
                Ok(())
            })
            .unwrap();

        let actor = ActingSession {
            id: SessionId(8),
            principal: bob,
        };
        let policy = host
            .policy(
                host.configured_state(plan.header.lineage).unwrap().owner,
                plan,
                &labels,
                actor,
                0,
                None,
            )
            .unwrap();
        let mut reopened = world::load(&store).unwrap();
        world::promote(
            &Default::default(),
            &mut reopened,
            &store,
            plan,
            plan.relations.keys().copied().collect(),
        )
        .unwrap();
        let mut worlds = Worlds::default();
        let mut projection = worlds
            .project(&verified, bob, &policy, &labels, reopened.sequenced(), None)
            .unwrap();
        store
            .reader()
            .unwrap()
            .read(|s| projection.restore_text(plan, &labels, s, true))
            .unwrap();
        let text = &projection.world.text[&projection.world.inputs[&input]];
        assert_eq!(text.version(), 3);
        assert_eq!(
            text.anchors
                .keys()
                .map(|(offset, ..)| *offset)
                .collect::<Vec<_>>(),
            [4, 5]
        );

        // A page gets the same version and positions without the edits.
        let whole = text.clone();
        store
            .reader()
            .unwrap()
            .read(|s| projection.restore_text(plan, &labels, s, false))
            .unwrap();
        let text = &projection.world.text[&projection.world.inputs[&input]];
        assert_eq!((whole.edits.len(), text.edits.len()), (3, 0));
        assert_eq!(text.version(), whole.version());
        assert_eq!(text.anchors, whole.anchors);

        drop(projection);
        let query = projection::Read {
            host,
            roots: &host.roots,
            sites: &host.sites,
            assets: &host.assets,
            root: reopened.sequenced(),
            actor,
            session: &host.browser(actor),
            labels: &labels,
            policy: &policy,
            identity: host.identity.as_ref().unwrap(),
            revisions: &host.revisions,
            reshaped: &host.reshaped,
            store: &store,
        };
        let mut dictionary = LabelDictionary::default();
        let mut read = |instance| {
            query.member_text(
                &verified,
                Member {
                    instance,
                    plan: verified.hash(),
                },
                interface,
                export,
                &mut worlds,
                &mut dictionary,
            )
        };
        assert!(read(Id::from_bytes([99; 32])).is_err());
        let value = read(Id::from_bytes(policy.instance)).unwrap();
        assert!(matches!(&*value.value,Value::Text(text) if *text == Text::from("!ABabc")));
    }
}
