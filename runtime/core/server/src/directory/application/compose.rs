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
    pub(super) fn load(store: &Store, p: &InstancePlan) -> Option<Self> {
        let assets = PlanAssets::from_store(store, p.hash).ok()?;
        let lock = PlanLock::parse(std::str::from_utf8(p.lock.as_ref()?).ok()?).ok()?;
        let name = lock.relations.active.iter().find_map(|(path, n)| {
            p.plan
                .relations
                .contains_key(&RelationId(*n))
                .then(|| path.rsplit_once('/').map(|(root, _)| root.to_owned()))?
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
                let Value::Reference(Reference::Handle(id)) = *v.value else {
                    continue;
                };
                let ty = installed.plan.relations[&key.relation].fields[&field].ty.ty;
                if let TypeDef::Reference {
                    kind: RefKind::Instance { interface },
                } = installed.plan.types[ty.0 as usize]
                {
                    targets.entry(id).or_insert_with(Vec::new).push((
                        key.clone(),
                        field,
                        interface,
                    ));
                }
            }
        }
        if targets.is_empty() {
            return Some(current);
        }
        let program = Program::load(self.core.store(), installed)?;
        let d = program.declaration();
        let mut host = current.frame(installed.hash)?;
        let mut counters = Default::default();
        let mut providers = BTreeMap::new();
        let mut exports = BTreeMap::new();
        for (id, edges) in targets {
            let target = self.instance_plan(peer, *id.as_bytes(), None)?;
            current.dependencies.insert(*id.as_bytes());
            if edges.iter().all(|(_, _, interface)| {
                d.plan
                    .interface
                    .requires
                    .get(interface)
                    .is_none_or(|c| c.outputs.is_empty())
            }) {
                continue;
            }
            let provider = Program::load(self.core.store(), &target)?;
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
            for (row, field, interface) in edges {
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
                for (&export, required) in &contract.outputs {
                    let name = String::from_utf16(&required.name.current.to_utf16()).ok()?;
                    let Ok(value) = frame.export(
                        &pd,
                        &self.application.identity,
                        &mut current.labels,
                        &name,
                        &mut counters,
                    ) else {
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
    pub child: Option<Child>,
    pub edits: Vec<(commonfabric_core_store::sequencer::text::Field, Staged, u32)>,
    pub patterns: Vec<(LineageId, pattern::Configuration)>,
    pub destination: Option<([u8; 32], InstancePlan)>,
    flags: Vec<(LineageId, SiteId, Id, Labeled)>,
}

pub(super) struct Child {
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
    ) -> binding::Result<()> {
        if self.flags.is_empty() && self.child.is_none() && self.patterns.is_empty() {
            return Ok(());
        }
        let Some(batch) = writer.applied_batch(ingress, actor)? else {
            return Ok(());
        };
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
            writer.install_child(&child.plan)?;
            writer.create_linked(child.instance, &child.bindings)?;
            writer.record_admin(
                batch,
                actor,
                AdminChange::Instantiate {
                    id: *child.instance.id.as_bytes(),
                    lineage: child.instance.lineage.0,
                    root: false,
                },
            )?;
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
    let Change::CreateInstance { target, instance } = &entry.change else {
        return Err("Missing creation".into());
    };
    let (
        Value::Reference(Reference::Pattern { use_id, bindings }),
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
    let source = Program::load(live.core.store(), installed).ok_or("Missing source")?;
    let d = source.declaration();
    let SubPlanTarget::Plan { hash } = d.plan.sub_plans.get(use_id).ok_or("Missing site")?.target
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
    let mut values = BTreeMap::new();
    for (&input, (row, field)) in &world.inputs {
        if !matches!(
            d.plan.types[d.plan.inputs[&input].ty.0 as usize],
            TypeDef::Reference {
                kind: RefKind::Writable { .. } | RefKind::Collection { .. }
            }
        ) && let Some(v) = world.rows.get(row).and_then(|r| r.fields.get(field))
        {
            values.insert(input, v.clone());
        }
    }
    let state =
        crate::exec_core::composition::State::new(&d, Id::from_bytes(parent), values, labels)?;
    state.instantiate(&d, &provider, entry, labels)?;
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
                provider: installed.hash.0,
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
    Ok(Child {
        instance: Instance {
            id: *id,
            owner: None,
            lineage: provider.plan.header.lineage,
            plan: hash,
        },
        plan: provider.plan.executable().clone(),
        bindings: inputs,
    })
}

impl Child {
    pub(super) fn prepare(&self, store: &mut Store, actor: PrincipalId) -> binding::Result<()> {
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
