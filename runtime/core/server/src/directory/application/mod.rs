//! Executes directory instances at the space writer's durable prefix. Only
//! checked projections and durable receipts cross the socket boundary.

mod context;
mod demand;
pub(super) use context::Edit;
mod event;
mod member;
pub(super) use member::Members;
mod read;
mod ui;

pub(super) use ui::Ui;

use super::{CreationPolicy, Peer, create::Live, views::InstancePlan};
use crate::queue::journal;
use crate::{
    HostResult,
    auth::did,
    exec_core::{ExecSpaceCore, Receipts},
    lifecycle::now,
    protocol::Positions,
};
use commonfabric_core_compiler::PlanLock;
use commonfabric_core_exec::{
    World,
    client::{self, BrowserPolicy, BrowserSession, ConfirmedRow},
};
use commonfabric_core_ir::{
    identity::{Id, SpaceIdentity},
    plan::*,
};
use commonfabric_core_kernel::LabelDictionary;
use commonfabric_core_store::events::{AdmissionConfig, IngressReservations, ReadAdmission};
use commonfabric_core_store::{
    binding::Store,
    instances::{Binding, Source},
    labels::LabelStore,
    schema::RelationKey,
};
pub(super) use read::Read;
use std::collections::BTreeMap;

pub(super) struct Worker {
    mounts: std::cell::RefCell<ui::Mounts>,
    pub homes: crate::exec_core::roots::Homes,
    identity: SpaceIdentity,
    admission: ReadAdmission,
    public: u32,
    pub effects: std::sync::Arc<crate::connectors::Registry>,
    pub receipts: Receipts,
    pub pending: bool,
}

impl Worker {
    pub fn new(store: &mut Store, policy: &CreationPolicy) -> HostResult<Self> {
        // The directory owns the reader for the lifetime of the space.
        let mut core = ExecSpaceCore::new(Default::default(), vec![], Default::default());
        for (target, ceiling) in &policy.outcome_policies {
            core.set_outcome_policy(
                crate::auth::decode_hex(target).ok_or("Invalid outcome target")?,
                *ceiling,
            );
        }
        let (_, handle) = Receipts::attach(store, &core)?;
        let mut receipts = handle
            .lock()
            .expect("receipt reader")
            .take()
            .ok_or("Missing receipt reader")?;
        receipts.clock_lead_ms = policy.clock_lead_ms.unwrap_or(60_000);
        let public =
            LabelStore::open(store)?.write(store, |tx| tx.intern_class(Default::default()))?;
        // Reconcile both durable bounds before exposing the space. A read
        // needs no new ingress, and other writers may advance the bound.
        let (config, _) = reservations(store)?;
        Ok(Self {
            mounts: Default::default(),
            homes: Default::default(),
            identity: store.space_identity()?,
            receipts,
            pending: false,
            effects: Default::default(),
            admission: ReadAdmission::open(store, config, Default::default())?,
            public,
        })
    }
}

struct Projection {
    contextual: context::Rows,
    local: Vec<ConfirmedRow>,
    policy: BrowserPolicy,
    session: BrowserSession,
    world: World,
    home_inputs: BTreeMap<InputId, commonfabric_core_exec::Datum>,
    labels: LabelDictionary,
    classes: LabelStore,
    positions: Positions,
}

// The short partition selects a user clock. Check the full principal and
// instance together for row ownership, including on partition collisions.
pub(crate) fn owner(instance: [u8; 32], principal: [u8; 32], scope: Scope) -> [u8; 32] {
    if scope == Scope::PerUser {
        commonfabric_core_ir::bundle::content_hash(&[instance, principal].concat())
    } else {
        instance
    }
}

/// During merge the sequencer owns the main writer. Only branch reads
/// need the space journal in addition to the current committed snapshot.
struct Execution<'a> {
    core: Option<&'a commonfabric_core_exec::space_instance::SpaceInstance>,
    reader: &'a std::cell::RefCell<commonfabric_core_store::binding::Reader>,
    application: &'a Worker,
    generation: u64,
}

impl Live {
    /// Reserves the first application ingress under the exclusive space turn.
    fn with_ingress(mut self, settings: &CreationPolicy) -> HostResult<Self> {
        if self.application.admission.needs_ingress() {
            let mut store = self.core.into_store()?;
            self.application.admission = admission(&mut store)?;
            self.core = commonfabric_core_exec::space_instance::SpaceInstance::open(
                store,
                settings.sender_role,
            )?;
            settings.configure(&mut self.core);
        }
        Ok(self)
    }

    fn execution(&self) -> Execution<'_> {
        Execution {
            core: Some(&self.core),
            reader: &self.reader,
            application: &self.application,
            generation: self.generation,
        }
    }

    fn projection(
        &self,
        peer: &Peer,
        instance: [u8; 32],
        installed: &InstancePlan,
        skip: bool,
    ) -> Option<Projection> {
        self.execution().project_for(
            peer.session.principal,
            Some(peer),
            instance,
            installed,
            skip,
        )
    }
}

impl Execution<'_> {
    fn project_for(
        &self,
        actor: commonfabric_core_store::events::PrincipalId,
        peer: Option<&Peer>,
        instance: [u8; 32],
        installed: &InstancePlan,
        skip: bool,
    ) -> Option<Projection> {
        let plan = &installed.plan;
        let delegated = peer.filter(|_| installed.branch.is_none()).and_then(|p| {
            let core = self.core?;
            let person = p.verified.reader(&core.space_id())?;
            core.role(person)?.can_read().then_some(person)
        });
        let principal = actor.0;
        let partition = u32::from_le_bytes(principal[..4].try_into().ok()?).max(1);
        let mut reader = self.reader.borrow_mut();
        let (store, head) = reader
            .read(|s| Ok((LabelStore::load(s), s.image_positions()?)))
            .ok()?;
        let store = store.ok()?;
        let mut rows = vec![];
        let configured = installed.ui.as_ref().is_some_and(Ui::configured);
        let owns = |relation: RelationId, id| {
            let scope = plan.relations[&relation].scope;
            if configured {
                // A configured root owns its lineage. Its shared collection
                // rows carry their authors and user rows carry the full DID.
                match scope {
                    Scope::PerSpace => true,
                    Scope::PerUser => id == principal,
                    Scope::PerSession => false,
                }
            } else {
                scope != Scope::PerSession && id == owner(instance, principal, scope)
            }
        };
        let mut collect = |key: RelationKey, row: commonfabric_core_store::binding::Row| {
            let scope = plan.relations[&key.relation].scope;
            if owns(key.relation, row.owner)
                && row.partition
                    == if scope == Scope::PerSpace {
                        0
                    } else {
                        partition
                    }
            {
                rows.push(ConfirmedRow {
                    relation: key.relation,
                    row: row.into(),
                });
            }
        };
        let mut contextual = context::Rows::new();
        let (bindings, positions) = if let Some((view, image)) = &installed.branch {
            // The store offers checked point reads on a branch. Enumerate
            // candidates from the retained base and the staged overlay keys.
            let mut base = reader
                .read(|s| {
                    let relations = s
                        .relations()
                        .into_iter()
                        .filter(|key| {
                            key.lineage == plan.header.lineage
                                && plan
                                    .relations
                                    .get(&key.relation)
                                    .is_some_and(|d| d.scope != Scope::PerSession)
                        })
                        .collect::<Vec<_>>();
                    commonfabric_core_store::log::rebuild_at_batch(
                        s,
                        head.generation,
                        view.base_batch,
                        &relations,
                    )
                })
                .ok()?;
            for (key, rows) in &mut base {
                rows.retain(|_, row| owns(key.relation, row.owner));
            }
            let core = self.core?;
            let branch =
                commonfabric_core_store::history::Branch::open(core.store(), actor, view.branch_id)
                    .ok()?;
            if installed.ui.is_some() {
                context::public_base(&branch, core.store(), plan, &mut base, &mut collect)?;
            }
            let mut keys = base
                .iter()
                .flat_map(|(&key, rows)| rows.keys().map(move |&id| (key, id)))
                .collect::<std::collections::BTreeSet<_>>();
            if installed.ui.is_some() {
                contextual = context::resolve(&branch, actor, installed, &store, base)?;
                for (&(key, _), row) in &contextual {
                    collect(key, row.clone());
                }
            }
            keys.extend(image.candidates.iter().filter_map(|&(owner, number, id)| {
                let relation = RelationId(number);
                (plan.relations.contains_key(&relation) && owns(relation, owner)).then_some((
                    RelationKey {
                        lineage: plan.header.lineage,
                        relation,
                    },
                    id,
                ))
            }));
            if installed.ui.is_some() {
                keys.retain(|(key, _)| !context::contextual(plan, key.relation));
            }
            let clearance = crate::describe::clearance(actor, &store);
            for (key, id) in keys {
                if let Some(row) = branch.get(core.store(), actor, &clearance, key, &id).ok()? {
                    collect(key, row.clone());
                }
            }
            let bindings = core
                .bindings_at(actor, Id::from_bytes(instance), view.base_batch)
                .ok()?;
            let position = view.event_count as u64;
            (
                bindings,
                Positions {
                    space: position,
                    user: Some(position),
                },
            )
        } else {
            let bindings =
                reader
                    .read(|snapshot| {
                        let relations = snapshot.relations();
                        for (&relation, def) in &plan.relations {
                            if def.scope == Scope::PerSession {
                                continue;
                            }
                            let key = RelationKey {
                                lineage: plan.header.lineage,
                                relation,
                            };
                            // A release can introduce a relation before it has any rows.
                            if !relations.contains(&key) && self.core.is_some_and(|core| {
                                commonfabric_core_exec::space_instance::following::release_bytes(
                                    core.store(),
                                    installed.hash,
                                )
                                .is_ok_and(|r| r.is_some())
                            }) {
                                continue;
                            }
                            for row in snapshot.scan_relation(key)? {
                                collect(key, row);
                            }
                        }
                        snapshot.bindings(Id::from_bytes(instance))
                    })
                    .ok()?;
            (
                bindings,
                Positions {
                    space: head.space_position,
                    user: Some(*head.partitions.get(&partition).unwrap_or(&0)),
                },
            )
        };
        let mut policy = BrowserPolicy {
            instance,
            partition,
            time: now() / 1000,
            position: store.position(),
            ..Default::default()
        };
        let mut labels = LabelDictionary::new();
        let clearance = crate::describe::clearance(actor, &store);
        // Skip queries operate on the visible set before windowing. Keep
        // exact queries and invocation inputs intact for their release check.
        if skip {
            let mut visible = Vec::new();
            for row in rows {
                let class = store
                    .dictionary()
                    .resolve(store.label(row.row.labels.existence)?)
                    .ok()?;
                if !plan.relations[&row.relation].allow_skip
                    || clearance.allows(class)
                    || delegated
                        .is_some_and(|p| crate::describe::clearance(p, &store).allows(class))
                {
                    visible.push(row);
                }
            }
            rows = visible;
        }
        for binding in bindings.values() {
            let Source::Value(value) = &binding.source else {
                return None;
            };
            if !clearance.allows(store.dictionary().resolve(store.label(value.label)?).ok()?) {
                return None;
            }
        }
        if let Some(ui) = &installed.ui {
            ui.bind(plan, &mut policy, &store, actor)?;
        } else if plan
            .policies
            .values()
            .any(|p| p.authorized_writers.is_some())
        {
            Ui {
                inputs: None,
                edits: Default::default(),
            }
            .bind(plan, &mut policy, &store, actor)?;
        }
        if !configured || (!bindings.is_empty() && policy.inputs.is_empty()) {
            bind_inputs(
                plan,
                installed.lock.as_deref(),
                &mut policy,
                &bindings,
                &mut rows,
                &labels.public(),
            )?;
        }
        let local = if installed.ui.is_some() && skip {
            ui::local_rows(plan, &policy, &rows)
        } else {
            vec![]
        };
        labels.advance_positions(store.position()).ok()?;
        let mut classes = BTreeMap::new();
        for &id in policy.bindings.values() {
            let shape = store.class_shape(id)?;
            classes.insert(id, labels.intern(ui::portable(shape)?).ok()?);
        }
        for row in &rows {
            let row = &row.row;
            for &id in row
                .field_labels
                .values()
                .chain([&row.labels.existence, &row.labels.derived])
            {
                if let std::collections::btree_map::Entry::Vacant(slot) = classes.entry(id) {
                    let shape = store.dictionary().resolve(store.label(id)?).ok()?;
                    if !shape.exchange_units().is_empty() {
                        return None;
                    }
                    let label = commonfabric_core_kernel::Label {
                        confidentiality: shape.confidentiality().to_vec(),
                        integrity: shape.integrity().to_vec(),
                    };
                    if id == 0 && label != Default::default()
                        || peer.is_some_and(|p| !p.verified.admits_label(&label))
                    {
                        return None;
                    }
                    slot.insert(labels.intern(label).ok()?);
                }
            }
        }
        let mut world = client::materialize(&policy, plan, rows, &mut labels, &classes).ok()?;
        if let Some(id) = self.core.map(|c| c.space_id()) {
            world.wishes.reset(id);
        }
        let session = BrowserSession {
            principal: did(&principal),
            id: peer.map_or_else(Vec::new, |p| p.id.to_vec()),
        };
        if !plan.rules.is_empty() && installed.branch.is_none() {
            let (caller, _) = policy.session(&session, 0, &labels).ok()?;
            self.join_responses(installed, instance, &caller, &mut world, &mut labels)?;
        }
        let homes = &self.application.homes;
        let fallback = homes.attach(actor, peer.map(|p| &p.verified), plan, &mut world);
        let home_inputs = if fallback.needs_binding() {
            let (caller, _) = policy.session(&session, 0, &labels).ok()?;
            let verified = commonfabric_core_verify::verify_plan(plan).ok()?;
            fallback
                .bind(
                    &verified,
                    &mut world,
                    &caller,
                    &self.application.identity,
                    &mut labels,
                )
                .ok()?
        } else {
            BTreeMap::new()
        };
        if let Some(person) = delegated.or(fallback.person) {
            let permitted = crate::describe::clearance(person, &store);
            for value in classes.values() {
                let shape = labels.resolve(value).ok()?;
                if !clearance.allows(shape)
                    && (delegated != Some(person)
                        || !permitted.allows(shape)
                        || !peer?
                            .verified
                            .admits_read_label(&commonfabric_core_kernel::Label {
                                confidentiality: shape.confidentiality().to_vec(),
                                integrity: shape.integrity().to_vec(),
                            }))
                {
                    return None;
                }
            }
            let fact = commonfabric_core_kernel::Atom::User(did(&person.0));
            policy.access.facts.push(fact.clone());
            policy.access.display.push(fact);
        }
        Some(Projection {
            contextual,
            local,
            policy,
            world,
            labels,
            classes: store,
            session,
            home_inputs,
            positions,
        })
    }
}

/// Resolves the compiler's paired value and writable slots to the same
/// singleton column. The evaluator reads these through `World::inputs`.
pub(crate) fn bind_inputs(
    plan: &ExecutablePlan,
    lock: Option<&[u8]>,
    policy: &mut BrowserPolicy,
    bindings: &BTreeMap<InputId, Binding>,
    rows: &mut Vec<ConfirmedRow>,
    public: &commonfabric_core_kernel::TimedLabel,
) -> Option<()> {
    // Configured plans can expose parameter-only views without a source
    // lock. Leave their singleton inputs unresolved until a use needs them.
    if bindings.is_empty()
        && ((lock.is_none()
            && plan
                .rules
                .values()
                .any(|r| matches!(r.trigger, RuleTrigger::Demand { .. })))
            || !plan.inputs.values().any(|i| {
                matches!(
                    plan.types[i.ty.0 as usize],
                    TypeDef::Reference {
                        kind: RefKind::Writable { .. }
                    }
                )
            }))
    {
        return Some(());
    }
    let lock = PlanLock::parse(std::str::from_utf8(lock?).ok()?).ok()?;
    let mut resolved = 0;
    for (path, &number) in &lock.relations.active {
        let relation = RelationId(number);
        let Some(def) = plan.relations.get(&relation) else {
            continue;
        };
        let Some((root, scope)) = path.rsplit_once('/') else {
            continue;
        };
        if scope != format!("{:?}", def.scope) {
            continue;
        }
        let mut seed = commonfabric_core_store::image::Row::default();
        for (name, &field) in &lock.fields.get(&number)?.active {
            let field = FieldId(field);
            let column = def.fields.get(&field)?;
            let slot = |prefix| {
                lock.exports
                    .active
                    .get(&format!("{prefix}:{root}.{name}"))
                    .copied()
                    .map(InputId)
            };
            let input = slot("input")?;
            let writable = slot("state")?;
            let state = plan.inputs.get(&writable)?;
            if !matches!(plan.types[state.ty.0 as usize], TypeDef::Reference {
                kind: RefKind::Writable { row_type, field: f }
            } if row_type == def.row_type && f == field)
            {
                return None;
            }
            // An unbound wish reads the designated root. A synthetic
            // singleton containing undefined would shadow that lookup.
            if plan.inputs.get(&input)?.wish.is_none() || bindings.contains_key(&input) {
                policy.inputs.insert(input, FieldUse { relation, field });
            }
            policy.inputs.insert(writable, FieldUse { relation, field });
            if let Some(binding) = bindings.get(&input) {
                let Source::Value(value) = &binding.source else {
                    return None;
                };
                seed.fields.insert(field.0, value.value.clone());
                seed.field_labels.insert(field.0, value.label);
                resolved += 1;
            } else if let Some(id) = column.default {
                let Constant::Value { value, .. } = &plan.constants[id.0 as usize] else {
                    return None;
                };
                let value = commonfabric_core_exec::eval::constant_datum(value, public);
                seed.fields.insert(
                    field.0,
                    client::encode_field(plan, column.ty.ty, &value).ok()?,
                );
            }
        }
        if let Some(existing) = rows.iter_mut().find(|r| r.relation == relation) {
            for (&id, &label) in &seed.field_labels {
                existing.row.fields.insert(id, seed.fields[&id].clone());
                existing.row.field_labels.insert(id, label);
            }
        } else {
            seed.partition = if def.scope == Scope::PerSpace {
                0
            } else {
                policy.partition
            };
            seed.id = *client::session_key(policy.instance, relation, seed.partition)
                .id
                .as_bytes();
            rows.push(ConfirmedRow {
                relation,
                row: seed,
            });
        }
    }
    (resolved == bindings.len()).then_some(())
}

fn reservations(store: &mut Store) -> HostResult<(AdmissionConfig, IngressReservations<'static>)> {
    // Administration and application turns share the durable ingress bound.
    let config = AdmissionConfig {
        block_size: 1.try_into()?,
        ..Default::default()
    };
    let (bound, append) = journal(store)?;
    let reservations = IngressReservations::open(store, config.block_size, bound, append)?;
    Ok((config, reservations))
}

fn admission(store: &mut Store) -> HostResult<ReadAdmission> {
    let (config, mut reservations) = reservations(store)?;
    let block = reservations.take_block(store)?;
    Ok(ReadAdmission::open(store, config, block)?)
}
