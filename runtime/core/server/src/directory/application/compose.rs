//! Resolves instance edges at the authenticated reader's position. Every
//! provider runs with the caller's session and its own policies and inputs.

use super::*;
use crate::{
    exec_core::composition::{Declaration, Frame},
    http::PlanAssets,
};
use commonfabric_core_exec::{Reference, Value};

pub(super) struct Program {
    assets: std::sync::Arc<PlanAssets>,
    hash: PlanHash,
    lock: PlanLock,
    name: String,
}

impl Program {
    pub(super) fn load(live: &Live, p: &InstancePlan) -> Option<Self> {
        let assets = live.application.assets(live.core.store(), p.hash).ok()?;
        let lock = PlanLock::parse(std::str::from_utf8(p.lock.as_ref()?).ok()?).ok()?;
        let name = lock
            .relations
            .active
            .iter()
            .find_map(|(path, n)| {
                p.plan
                    .relations
                    .contains_key(&RelationId(*n))
                    .then(|| path.rsplit_once('/').map(|(root, _)| root.to_owned()))?
            })
            .or_else(|| {
                // A provider can export a view without any singleton state.
                lock.views.active.iter().find_map(|(path, n)| {
                    p.plan
                        .interface
                        .outputs
                        .contains_key(&ViewId(*n))
                        .then(|| path.rsplit_once('.').map(|(root, _)| root.to_owned()))?
                })
            })?;
        Some(Self {
            assets,
            hash: p.hash,
            lock,
            name,
        })
    }

    pub(super) fn declaration(&self) -> Declaration<'_> {
        Declaration {
            plan: self.assets.entries[&self.hash].installed.verified(),
            lock: &self.lock,
            name: &self.name,
        }
    }
}

impl Projection {
    pub(super) fn frame(&mut self, hash: PlanHash) -> Option<Frame> {
        let (session, _) = self.policy.session(&self.session, 0, &self.labels).ok()?;
        Some(Frame::directory(
            hash,
            Id::from_bytes(self.policy.instance),
            self.session.clone(),
            session,
            std::mem::take(&mut self.world),
            self.positions.space,
        ))
    }
}

impl Live {
    // Never wait for another writer while holding this space. Keep successful
    // turns until publication so source membership cannot change at commit.
    fn source(&self, space: super::super::SpaceId) -> Option<std::cell::Ref<'_, Live>> {
        let worker = &self.application;
        worker.remote_dependencies.borrow_mut().insert(space);
        let directory = worker.directory.upgrade()?;
        let mut sources = worker.sources.borrow_mut();
        let turn = match sources.entry(space) {
            std::collections::btree_map::Entry::Occupied(slot) => slot.into_mut(),
            std::collections::btree_map::Entry::Vacant(slot) => {
                let Some(turn) = directory.available(space) else {
                    worker.busy_sources.borrow_mut().insert(space);
                    return None;
                };
                slot.insert(turn)
            }
        };
        turn.slot.wake(&directory, space).ok()?;
        turn.slot.live.as_mut()?.application.homes = directory.homes.clone();
        drop(sources);
        std::cell::Ref::filter_map(self.application.sources.borrow(), |s| {
            s[&space].slot.live.as_deref()
        })
        .ok()
    }

    pub(super) fn project_handle(
        &self,
        peer: &Peer,
        host: &mut Frame,
        reader: &commonfabric_core_exec::VerifiedPlan,
        edge: (Id, InterfaceId, &mut commonfabric_core_kernel::TimedLabel),
        external: Option<commonfabric_core_store::instances::ExternalInstance>,
        labels: &mut LabelDictionary,
    ) -> Option<()> {
        let (handle, interface, label) = edge;
        let remote;
        let (live, id) = if let Some(address) = external {
            if !peer.verified.covers(&address.space) || address.space == self.core.space_id() {
                return None;
            }
            remote = self.source(address.space)?;
            (&*remote, address.instance)
        } else {
            (self, handle)
        };
        let role = peer.access(live).filter(|role| role.can_read())?;
        // SPACE-10 is implicit only inside the source. Guard availability
        // before checking the instance, including absent optional exports.
        let audience = if external.is_some() {
            let readers = super::super::views::members_label(live);
            if readers.confidentiality.iter().any(Vec::is_empty) {
                return None;
            }
            let audience = labels.intern(readers).ok()?;
            *label = labels.observe(label, &audience).ok()?;
            audience
        } else {
            labels.public()
        };
        let target = live.instance_plan(peer, *id.as_bytes(), None)?;
        // A public handle must never reveal a protected existence label.
        if target.existence != Default::default() {
            return None;
        }
        let provider = Program::load(live, &target)?;
        let pd = provider.declaration();
        if !reader.accepts_slot(interface, &pd.plan) {
            return None;
        }
        let mut nested = live.projection(peer, *id.as_bytes(), &target, true)?;
        let frame = nested.frame(target.hash)?;
        let members = if external.is_some() && reader.reads_space_members() {
            Some(
                commonfabric_core_exec::runtime::MemberSnapshot::project(
                    live.core.store(),
                    &did(&peer.session.principal.0),
                    labels,
                )
                .ok()?,
            )
        } else {
            None
        };
        let site = crate::exec_core::composition::ReferenceSite {
            handle,
            interface,
            label: label.clone(),
            role,
        };
        frame
            .project_reference(
                reader,
                site,
                &pd,
                &live.application.identity,
                labels,
                Some((&mut nested.labels, audience)),
                &mut host.world,
                &host.session,
            )
            .ok()?;
        if let Some(members) = members {
            host.world.instance_members.insert(
                handle,
                (did(&peer.session.principal.0).as_str().into(), members),
            );
        }
        Some(())
    }

    pub(super) fn composed(
        &self,
        peer: &Peer,
        instance: [u8; 32],
        installed: &InstancePlan,
        skip: bool,
        labels: LabelDictionary,
        depth: usize,
    ) -> Option<Projection> {
        if depth >= 12 {
            return None;
        }
        let mut current = self.execution().project_with(
            peer.session.principal,
            Some(peer),
            instance,
            installed,
            skip,
            labels,
        )?;
        if installed.branch.is_some()
            || installed.plan.interface.requires.is_empty()
            || installed.ui.as_ref().is_some_and(Ui::configured)
        {
            return Some(current);
        }
        let mut targets = BTreeMap::new();
        for (key, row) in &current.world.rows {
            for (&field, v) in &row.fields {
                let ty = installed.plan.relations[&key.relation].fields[&field].ty.ty;
                commonfabric_core_exec::instances::visit_handles(
                    &installed.plan,
                    ty,
                    v,
                    &row.existence,
                    &mut current.labels,
                    &mut |id, interface, mark| {
                        targets.entry(id).or_insert_with(Vec::new).push((
                            key.clone(),
                            field,
                            interface,
                            mark,
                        ));
                    },
                )
                .ok()?;
            }
        }
        if targets.is_empty() {
            return Some(current);
        }
        let program = Program::load(self, installed)?;
        let d = program.declaration();
        let mut host = current.frame(installed.hash)?;
        let mut counters = Default::default();
        let mut providers = BTreeMap::new();
        let mut exports = BTreeMap::new();
        for (id, edges) in targets {
            current.dependencies.insert(*id.as_bytes());
            let external = self
                .reader
                .borrow_mut()
                .read(|s| s.external_instance(id))
                .ok()?;
            if let Some(address) = external {
                current.dependencies.insert(address.space);
                for (_, _, interface, mut mark) in edges {
                    if self
                        .project_handle(
                            peer,
                            &mut host,
                            &d.plan,
                            (id, interface, &mut mark),
                            external,
                            &mut current.labels,
                        )
                        .is_none()
                    {
                        for export in std::iter::once(None).chain(
                            d.plan.interface.requires[&interface]
                                .outputs
                                .keys()
                                .copied()
                                .map(Some),
                        ) {
                            host.world.member_unavailable.insert(
                                (id, interface, export),
                                commonfabric_core_exec::Datum::new(Value::Bool(true), mark.clone()),
                            );
                        }
                    }
                }
                continue;
            }
            let Some(target) = self.instance_plan(peer, *id.as_bytes(), None) else {
                for (_, _, interface, mark) in edges {
                    let contract = d.plan.interface.requires.get(&interface)?;
                    for export in
                        std::iter::once(None).chain(contract.outputs.keys().copied().map(Some))
                    {
                        host.world.member_unavailable.insert(
                            (id, interface, export),
                            commonfabric_core_exec::Datum::new(Value::Bool(true), mark.clone()),
                        );
                    }
                }
                continue;
            };
            if installed.plan.reads_membership() {
                host.world.instance_roles.insert(
                    id,
                    (
                        current.session.principal.as_str().into(),
                        self.core.role(peer.session.principal)?,
                    ),
                );
            }
            if edges.iter().all(|(row, field, interface, _)| {
                matches!(
                    *host.world.rows[row].fields[field].value,
                    Value::Reference(Reference::Handle(_))
                ) && d
                    .plan
                    .interface
                    .requires
                    .get(interface)
                    .is_none_or(|c| c.outputs.is_empty())
            }) {
                continue;
            }
            let provider = Program::load(self, &target)?;
            let pd = provider.declaration();
            let mut nested = self.composed(
                peer,
                *id.as_bytes(),
                &target,
                true,
                current.labels,
                depth + 1,
            )?;
            let frame = nested.frame(target.hash)?;
            current.labels = nested.labels;
            current.dependencies.extend(nested.dependencies);
            for (row, field, interface, mark) in edges {
                // Nested occurrences have no column of their own to bind.
                if !matches!(
                    *host.world.rows[&row].fields[&field].value,
                    Value::Reference(Reference::Handle(_))
                ) {
                    let site = crate::exec_core::composition::ReferenceSite {
                        handle: id,
                        interface,
                        label: mark,
                        role: peer.access(self)?,
                    };
                    frame
                        .project_reference(
                            &d.plan,
                            site,
                            &pd,
                            &self.application.identity,
                            &mut current.labels,
                            None,
                            &mut host.world,
                            &host.session,
                        )
                        .ok()?;
                    continue;
                }
                let contract = d.plan.interface.requires.get(&interface)?;
                let input = host.world.inputs.iter().find_map(|(i, (k, f))| {
                    if *k != row || *f != field {
                        return None;
                    }
                    let prefix = format!("input:{}.", d.name);
                    d.lock.exports.active.iter().find_map(|(name, &n)| {
                        if n == i.0 {
                            name.strip_prefix(&prefix)
                        } else {
                            None
                        }
                    })
                });
                let has_view = crate::http::root_view(&target.plan).is_some();
                let flag = |b| commonfabric_core_exec::Datum::new(Value::Bool(b), mark.clone());
                host.world
                    .member_unavailable
                    .insert((id, interface, None), flag(false));
                host.world.member_values.insert(
                    (id, interface, None),
                    commonfabric_core_exec::Datum::new(
                        if has_view {
                            Value::Some(flag(true))
                        } else {
                            Value::Undefined
                        },
                        mark.clone(),
                    ),
                );
                for (&export, required) in &contract.outputs {
                    let missing = !pd
                        .plan
                        .interface
                        .outputs
                        .values()
                        .any(|o| o.name.accepts(&required.name));
                    let absent = |ty: TypeId| matches!(d.plan.types[ty.0 as usize],TypeDef::Optional{value} if missing || matches!(d.plan.types[value.0 as usize],TypeDef::Reference{kind:RefKind::Writable{..}}));
                    if absent(required.ty.ty) {
                        host.world.member_values.insert(
                            (id, interface, Some(export)),
                            commonfabric_core_exec::Datum::new(Value::Undefined, mark.clone()),
                        );
                    }
                    let name = String::from_utf16(&required.name.current.to_utf16()).ok()?;
                    // A read does not grant a writable endpoint. An optional
                    // setter stays absent until the host supplies a grant.
                    // A declared value that fails its read remains unavailable.
                    if let Some(slot) = input
                        && let Some(&number) = d
                            .lock
                            .exports
                            .active
                            .get(&format!("member:{}.{}.{}", d.name, slot, name))
                        && let Some(def) = d.plan.inputs.get(&InputId(number))
                        && absent(def.ty)
                    {
                        let argument = InputId(number);
                        let absent =
                            commonfabric_core_exec::Datum::new(Value::Undefined, mark.clone());
                        current.home_inputs.insert(argument, absent.clone());
                        for (&q, query) in &d.plan.queries {
                            for param in &query.parameters {
                                if matches!(param.source,ParameterSource::Input{input} if input==argument)
                                {
                                    host.world
                                        .query_parameters
                                        .insert((q, param.id), absent.clone());
                                }
                            }
                        }
                        continue;
                    }
                    let Ok(value) = frame.export(
                        &pd,
                        &self.application.identity,
                        &mut current.labels,
                        &name,
                        &mut counters,
                    ) else {
                        host.world
                            .member_unavailable
                            .insert((id, interface, Some(export)), flag(true));
                        continue;
                    };
                    if let Some(input) = input {
                        if d.lock
                            .exports
                            .active
                            .contains_key(&format!("member:{}.{}.{}", d.name, input, name))
                        {
                            host.bind_export(&d, input, &pd, &value).ok()?;
                        }
                    } else {
                        match host.project(&d, &row, field, &pd, &value, &mut current.labels) {
                            Ok(true) => {
                                exports.insert((id, interface, export), value);
                            }
                            Ok(false) => {}
                            Err(_)
                                if required.ty.optional
                                    || matches!(
                                        d.plan.types[required.ty.ty.0 as usize],
                                        TypeDef::Optional { .. }
                                    ) => {}
                            Err(_) => return None,
                        }
                    }
                }
            }
            providers.insert(id, provider);
        }
        let declarations = providers
            .iter()
            .map(|(id, p)| (*id, p.declaration()))
            .collect::<BTreeMap<_, _>>();
        for &query in d.plan.interface.listing_reads.keys() {
            if !skip
                || commonfabric_core_exec::eval::composition::map_floors(&d.plan, query).is_empty()
            {
                continue;
            }
            let (via, interface, field) =
                commonfabric_core_exec::eval::composition::listing_export(&d.plan, query)?;
            let mut audit = |q: QueryId, key: &commonfabric_core_exec::RowKey, source| {
                current.omissions.insert((q, key.clone()), source);
                Ok(())
            };
            let mut options = crate::exec_core::composition::Listing {
                skip_for_integrity: self.application.composition.skip_for_integrity,
                audit: &mut audit,
            };
            host.listing(&d, query, via, &mut current.labels, &mut options, |id| {
                Ok((
                    declarations.get(&id).ok_or("Unknown provider")?,
                    exports
                        .get(&(id, interface, field))
                        .ok_or("Missing listing export")?,
                ))
            })
            .ok()?;
        }
        current.home_inputs.extend(host.bound_arguments().clone());
        current.world = host.world;
        Some(current)
    }
}

use commonfabric_core_exec::runtime::{Change, Staged};
use commonfabric_core_store::{
    binding::{self, Writer},
    events::PrincipalId,
    instances::{Instance, InstanceSource, Labeled},
    space::AdminChange,
};

#[derive(Default)]
pub(super) struct Effects {
    pub external: BTreeMap<Id, commonfabric_core_store::instances::ExternalInstance>,
    pub basis: Vec<commonfabric_core_store::log::RemoteBasisEntry>,
    pub removed_owners: Vec<Id>,
    pub file_labels: Vec<commonfabric_core_kernel::FactoredLabel>,
    pub session_columns: SessionColumns,
    pub child: Option<Child>,
    pub edits: Vec<(commonfabric_core_store::sequencer::text::Field, Staged, u32)>,
    pub patterns: Vec<(LineageId, pattern::Configuration)>,
    pub destination: Option<([u8; 32], InstancePlan)>,
    flags: Vec<(LineageId, SiteId, Id, Labeled)>,
}

/// A checked creation staged for the parent invocation's transaction.
pub struct Child {
    label: u32,
    plan: ExecutablePlan,
    instance: Instance,
    bindings: BTreeMap<InputId, Binding>,
}

impl Effects {
    pub(super) fn commit(
        &self,
        writer: &Writer<'_>,
        ingress: u64,
        actor: PrincipalId,
        delegate: Option<PrincipalId>,
    ) -> binding::Result<()> {
        if self.external.is_empty()
            && self.flags.is_empty()
            && self.removed_owners.is_empty()
            && self.child.is_none()
            && self.patterns.is_empty()
        {
            return Ok(());
        }
        let Some(batch) = writer.applied_batch(ingress, actor)? else {
            return Ok(());
        };
        for &target in self.external.values() {
            writer.bind_external_instance(target)?;
        }
        for &owner in &self.removed_owners {
            writer.remove_owned(owner)?;
        }
        for (lineage, pattern) in &self.patterns {
            pattern.save(writer, *lineage)?;
        }
        for (lineage, site, owner, value) in &self.flags {
            let key = StateKey {
                lineage: *lineage,
                site: *site,
                partition: &actor.0,
            };
            writer.handle_state(key, *owner, value, |_, _| Ok(value.clone()))?;
        }
        if let Some(child) = &self.child {
            child.install(writer, batch, actor, delegate)?;
        }
        Ok(())
    }
}

/// Accepts only the linked declaration at this verified creation site.
/// A collection argument must be one of the source's actual bound inputs.
pub(super) fn child(
    live: &Live,
    installed: &InstancePlan,
    parent: [u8; 32],
    entry: &Staged,
    world: &World,
    labels: &LabelDictionary,
    classes: &LabelStore,
) -> HostResult<Child> {
    let source = Program::load(live, installed).ok_or("Missing source")?;
    let commonfabric_core_exec::runtime::Destination::Instance(site) = entry.destination else {
        return Err("Missing creation site".into());
    };
    let d = source.declaration();
    let SubPlanTarget::Plan { hash } = d.plan.sub_plans.get(&site).ok_or("Missing site")?.target
    else {
        return Err("Dynamic target".into());
    };
    let plan = source
        .assets
        .entries
        .get(&hash)
        .ok_or("Missing child")?
        .installed
        .verified();
    let name = source
        .lock
        .relations
        .active
        .iter()
        .find_map(|(path, n)| {
            plan.relations
                .contains_key(&RelationId(*n))
                .then(|| path.rsplit_once('/').map(|(root, _)| root))?
        })
        .ok_or("Missing child declaration")?;
    let provider = Declaration {
        plan,
        lock: &source.lock,
        name,
    };
    Child::linked(&d, &provider, parent, entry, world, labels, classes).map(|(child, _)| child)
}

impl Child {
    /// Checks a static creation and builds its durable bindings and initial state.
    pub fn linked(
        caller: &Declaration,
        provider: &Declaration,
        parent: [u8; 32],
        entry: &Staged,
        world: &World,
        labels: &LabelDictionary,
        classes: &LabelStore,
    ) -> HostResult<(Self, crate::exec_core::composition::State)> {
        if !entry.bound_verbs.is_empty() {
            return Err("Creation requires captured endpoints".into());
        }
        let hash = provider.plan.hash();
        let Change::CreateInstance { target, instance } = &entry.change else {
            return Err("Missing creation".into());
        };
        let (
            Value::Reference(Reference::Pattern { bindings, .. }),
            Value::Reference(Reference::Handle(id)),
        ) = (&*target.value, &*instance.value)
        else {
            return Err("Invalid creation".into());
        };
        if [&entry.label, &target.label, &instance.label]
            .iter()
            .any(|l| **l != labels.public())
        {
            return Err("Protected creation requires a labeled instance".into());
        }
        let mut values = BTreeMap::new();
        for (&input, (row, field)) in &world.inputs {
            if !matches!(
                caller.plan.types[caller.plan.inputs[&input].ty.0 as usize],
                TypeDef::Reference {
                    kind: RefKind::Writable { .. } | RefKind::Collection { .. }
                }
            ) && let Some(v) = world.rows.get(row).and_then(|r| r.fields.get(field))
            {
                values.insert(input, v.clone());
            }
        }
        let state = crate::exec_core::composition::State::new(
            caller,
            Id::from_bytes(parent),
            values,
            labels,
        )?;
        let child = state.instantiate(caller, provider, entry, labels)?;
        let mut inputs = BTreeMap::new();
        for (&input, v) in bindings {
            let ty = provider.plan.inputs[&input].ty;
            let label = classes
                .find_class(labels.resolve(&v.label)?)
                .ok_or("Unknown child label")?;
            let source = match provider.plan.types[ty.0 as usize] {
                TypeDef::Reference {
                    kind: RefKind::Collection { row_type },
                } if label == 0 => Source::Instance(InstanceSource {
                    instance: parent,
                    consumer: hash.0,
                    provider: caller.plan.hash().0,
                    interface: row_type.0,
                    input: input.0,
                    label,
                }),
                TypeDef::Reference { .. } => return Err("Unresolved binding".into()),
                _ => Source::Value(Labeled {
                    value: client::encode_field(&provider.plan, ty, v)
                        .map_err(|_| "Invalid child argument")?,
                    label,
                }),
            };
            inputs.insert(
                input,
                Binding {
                    source,
                    fields: Default::default(),
                    allow_skip: false,
                },
            );
        }
        Ok((
            Child {
                label: 0,
                instance: Instance {
                    id: *id,
                    owner: None,
                    lineage: provider.plan.header.lineage,
                    plan: hash,
                },
                plan: provider.plan.executable().clone(),
                bindings: inputs,
            },
            child,
        ))
    }

    /// Records a local creation only if the sequencer applied its parent event.
    pub fn commit(
        &self,
        writer: &Writer<'_>,
        ingress: u64,
        actor: PrincipalId,
    ) -> binding::Result<()> {
        if let Some(batch) = writer.applied_batch(ingress, actor)? {
            self.install(writer, batch, actor, None)?;
        }
        Ok(())
    }

    fn install(
        &self,
        writer: &Writer<'_>,
        batch: u64,
        actor: PrincipalId,
        delegate: Option<PrincipalId>,
    ) -> binding::Result<()> {
        writer.install_child(&self.plan)?;
        writer.create_linked(self.instance, &self.bindings)?;
        if self.label != 0 {
            writer.label_instance(self.instance.id, self.label)?;
        }
        writer.record_admin(
            batch,
            actor,
            AdminChange::Instantiate {
                id: *self.instance.id.as_bytes(),
                lineage: self.instance.lineage.0,
                root: false,
                delegate,
            },
        )?;
        Ok(())
    }

    /// Registers the child’s input labels before the sequencer opens its transaction.
    pub fn prepare(&self, store: &mut Store, actor: PrincipalId) -> binding::Result<()> {
        let mut inputs = inputs::Inputs::default();
        inputs.bindings = self.bindings.clone();
        inputs
            .prepare(store, self.instance, &self.plan, actor)
            .map_err(|_| binding::Error::Format("Child labels"))?;
        Ok(())
    }
}

use commonfabric_core_ir::identity::SiteId;
use commonfabric_core_store::instances::StateKey;

fn flag_key(plan: &ExecutablePlan, column: &FieldUse) -> SiteId {
    let mut bytes = b"CF/directory/user-column/1".to_vec();
    bytes.extend(column.relation.0.to_le_bytes());
    bytes.extend(column.field.0.to_le_bytes());
    SiteId(commonfabric_core_ir::bundle::content_hash(
        &[&plan.header.lineage.0[..], &bytes].concat(),
    ))
}

/// Only the full principal selects a durable override. A session override
/// must never turn into an ordinary field of a shared occurrence.
pub(super) fn flags(
    snapshot: &binding::Snapshot,
    plan: &ExecutablePlan,
    principal: &[u8; 32],
    rows: &mut [ConfirmedRow],
) -> binding::Result<()> {
    for (column, scope) in &plan.interface.field_scopes {
        if *scope != Scope::PerUser || plan.relations[&column.relation].scope != Scope::PerSpace {
            continue;
        }
        let ids = rows
            .iter()
            .filter(|r| r.relation == column.relation)
            .map(|r| Id::from_bytes(r.row.id))
            .collect::<Vec<_>>();
        let key = StateKey {
            site: flag_key(plan, column),
            lineage: plan.header.lineage,
            partition: principal,
        };
        for chunk in ids.chunks(256) {
            let values = snapshot.owned_state(key, chunk)?;
            for row in rows.iter_mut().filter(|r| r.relation == column.relation) {
                if let Some(v) = values.get(&Id::from_bytes(row.row.id)) {
                    row.row.fields.insert(column.field.0, v.value.clone());
                    row.row.field_labels.insert(column.field.0, v.label);
                }
            }
        }
    }
    Ok(())
}

impl Effects {
    pub(super) fn flag(
        &mut self,
        plan: &ExecutablePlan,
        key: &commonfabric_core_exec::RowKey,
        column: &FieldUse,
        value: Labeled,
    ) {
        self.flags
            .push((plan.header.lineage, flag_key(plan, column), key.id, value))
    }
}

/// Resolve the configured declaration at the same snapshot that selected the
/// picker entry. The new statement must already exist in the staged world.
#[allow(clippy::too_many_arguments)]
pub(super) fn capture(
    live: &Live,
    peer: &Peer,
    installed: &InstancePlan,
    entry: &Staged,
    frame: &Frame,
    origins: &BTreeMap<SubPlanUseId, pattern::Origin>,
    labels: &LabelDictionary,
    classes: &LabelStore,
) -> HostResult<Child> {
    let Change::CreateInstance { target, instance } = &entry.change else {
        return Err("Missing application".into());
    };
    let Value::Reference(Reference::Pattern { use_id, bindings }) = &*target.value else {
        return Err("Missing configuration".into());
    };
    let origin = origins.get(use_id).ok_or("Unknown configuration")?;
    let source = live
        .instance_plan(peer, *origin.id.as_bytes(), None)
        .ok_or("Missing configurator")?;
    let host = Program::load(live, installed).ok_or("Missing host")?;
    let source = Program::load(live, &source).ok_or("Missing origin")?;
    let d = source.declaration();
    let SubPlanTarget::Plan { hash } = d.plan.sub_plans[use_id].target else {
        return Err("Invalid configuration".into());
    };
    let plan = source
        .assets
        .entries
        .get(&hash)
        .ok_or("Missing child")?
        .installed
        .verified();
    let name = source
        .lock
        .relations
        .active
        .iter()
        .find_map(|(path, n)| {
            plan.relations
                .contains_key(&RelationId(*n))
                .then(|| path.rsplit_once('/').map(|(root, _)| root))?
        })
        .ok_or("Missing declaration")?;
    let child = Declaration {
        plan,
        lock: &source.lock,
        name,
    };
    let mut endpoints = BTreeMap::new();
    for v in bindings.values() {
        let Value::Reference(Reference::Handle(id)) = *v.value else {
            return Err("Missing handle".into());
        };
        if !entry.bound_verbs.contains_key(&id) {
            endpoints.insert(
                id,
                live.instance_plan(peer, *id.as_bytes(), None)
                    .ok_or("Missing provider")?
                    .hash,
            );
        }
    }
    let class = |l: &commonfabric_core_kernel::TimedLabel| -> HostResult<u32> {
        classes
            .find_class(labels.resolve(l)?)
            .ok_or_else(|| "Missing capture label".into())
    };
    if target.label != entry.label || instance.label != entry.label {
        return Err("Inconsistent instance label".into());
    }
    let captured = frame.capture(&host.declaration(), &d, &child, entry, &endpoints, class)?;
    Ok(Child {
        label: class(&entry.label)?,
        plan: child.plan.executable().clone(),
        instance: captured.instance,
        bindings: captured.inputs,
    })
}

#[tokio::test]
async fn a_busy_provider_is_a_dependency_even_when_it_cannot_be_projected() {
    use commonfabric_core_abi::space::{CreateResult, Genesis};
    use commonfabric_core_identity::SigningKey;
    let root = tempfile::tempdir().unwrap();
    let directory = crate::directory::Directory::open(
        root.path(),
        CreationPolicy {
            default: Some(2),
            ..Default::default()
        },
    )
    .unwrap();
    let create = |seed| {
        let key = SigningKey::from_seed(&[seed; 32]);
        let id = key.did().digest();
        let mut genesis = Genesis {
            space_id: id,
            first_owner: id,
            root: None,
            created_at_ms: 0,
            signature: vec![],
        };
        genesis.signature = key.try_sign(&genesis.signing_bytes()).unwrap().to_vec();
        assert!(matches!(
            directory.create(PrincipalId(id), &genesis).unwrap(),
            CreateResult::Created { .. }
        ));
        id
    };
    let target = create(1);
    let provider = create(2);
    let mut turn = directory.shared.turn(target).await;
    let held = directory.shared.turn(provider).await;
    let live = turn.slot.live.as_mut().unwrap();
    live.application.directory = Arc::downgrade(&directory.shared);
    assert!(live.source(provider).is_none());
    assert!(live.application.busy_sources.borrow().contains(&provider));
    assert!(
        live.application
            .remote_dependencies
            .borrow()
            .contains(&provider)
    );
    drop(held);
    assert_eq!(live.source(provider).unwrap().core.space_id(), provider);
    assert!(directory.shared.available(provider).is_none());
    live.application.sources.get_mut().clear();
    assert!(directory.shared.available(provider).is_some());
}
