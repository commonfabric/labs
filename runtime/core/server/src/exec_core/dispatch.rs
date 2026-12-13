//! Delivers verified member calls inside the originating event’s overlay.

#[path = "outbox.rs"]
mod outbox;

use super::*;
use commonfabric_core_exec::{
    Reference, VerifiedPlan,
    across::transfer,
    eval::EventAllocations,
    members::Member,
    runtime::{Run, Staged},
};
use std::collections::VecDeque;

pub(super) type Routes = BTreeMap<(PlanHash, InterfaceId, Id), Option<PlanHash>>;

#[derive(Default)]
pub(super) struct Edits {
    edited: BTreeSet<commonfabric_core_exec::RowKey>,
    enqueues: Vec<Staged>,
}

impl Edits {
    pub fn apply(
        &mut self,
        world: &mut commonfabric_core_exec::World,
        partition: u32,
        run: &Run,
        mut allocations: Option<&mut Vec<u8>>,
    ) -> HostResult<()> {
        let mut reordered = BTreeSet::new();
        for entry in &run.changes {
            match &entry.change {
                Change::Create(row, _) => {
                    reordered.insert(row.relation);
                    if let Some(allocations) = &mut allocations {
                        let &(site, ordinal) = run
                            .observations
                            .allocations
                            .get(&row.id)
                            .ok_or("Missing creation cause")?;
                        allocations.extend_from_slice(&site.0);
                        allocations.extend_from_slice(&ordinal.to_le_bytes());
                        allocations.extend_from_slice(row.id.as_bytes());
                    }
                    self.edited.insert(row.clone());
                }
                Change::Remove(row) | Change::Set(row, ..) => {
                    self.edited.insert(row.clone());
                }
                Change::MoveAfter(row, _) => {
                    reordered.insert(row.relation);
                }
                Change::Enqueue(..) => self.enqueues.push(entry.clone()),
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
        if !self.enqueues.is_empty() {
            return Err("Missing checked outbox".into());
        }
        let RowContext {
            host,
            actor,
            labels,
            overlay,
        } = *context;
        let partition = partition(actor.principal);
        let dictionary = &projection.dictionary;
        let world = &projection.world;
        for row_key in self.edited {
            let r = row_key.relation;
            let k = key(plan, r);
            let scope = &plan.relations[&r].scope;
            if *scope == Scope::PerSession {
                continue;
            }
            let id = *row_key.id.as_bytes();
            let before = overlay.get(k, &id)?;
            let Some(data) = world.rows.get(&row_key) else {
                if before.is_some() {
                    result.deletes.push((k, id));
                }
                continue;
            };
            let mut row = before.unwrap_or_else(|| {
                empty(
                    id,
                    actor.principal.0,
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
            let resolve = |l: &commonfabric_core_kernel::TimedLabel| -> HostResult<u32> {
                labels
                    .find_class(dictionary.resolve(l)?)
                    .ok_or_else(|| "Uninstalled write class".into())
            };
            row.labels.existence = resolve(&data.existence)?;
            row.occurrence = world
                .row_order
                .get(&row_key)
                .map(|(n, _)| n.to_be_bytes().to_vec());
            row.fields.clear();
            for (field, value) in &data.fields {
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
            for (index, class) in &mut row.visibility {
                *class = match index {
                    Index::Inverse(f) => *row.field_labels.get(f).unwrap_or(&row.labels.existence),
                    _ => row.labels.existence,
                };
            }
            result.upserts.push((k, row));
        }
        Ok(())
    }
}

// Only a public, unambiguous binding in the sender's installed collection
// can select a destination for a public send. Occurrence IDs are not handles.
pub(super) fn prepare(
    store: &Store,
    seed: &Bootstrap,
    assets: &PlanAssets,
    reader: &VerifiedPlan,
    target: &EventTarget,
    routes: &mut Routes,
    pending: &mut Vec<(PlanHash, HandlerId)>,
) -> HostResult<()> {
    let EventTarget::Member { interface, verb } = *target else {
        return Ok(());
    };
    let plan = reader.executable();
    let mut candidates = BTreeSet::new();
    store.reader()?.read(|snapshot| {
        for (&id, binding) in &seed.members {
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
                let hash = PlanHash(row.plan);
                let route = routes
                    .entry((reader.hash(), interface, id))
                    .or_insert(Some(hash));
                if *route != Some(hash) {
                    *route = None;
                }
                candidates.insert(hash);
                Ok(true)
            })?;
        }
        Ok(())
    })?;
    for hash in candidates {
        if let Some(asset) = assets.installed_plan(hash)
            && let Ok(handler) = reader.member_verb(interface, verb, &asset.installed.verified())
        {
            pending.push((hash, handler));
        }
    }
    Ok(())
}

struct RowContext<'a, 'store> {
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
}

fn sends(hash: PlanHash, run: Run) -> impl Iterator<Item = (PlanHash, Staged)> {
    run.changes
        .into_iter()
        .filter(|entry| matches!(entry.change, Change::SendMember(..)))
        .map(move |entry| (hash, entry))
}

impl Transaction<'_, '_> {
    pub fn deliver(
        &self,
        worlds: &mut Worlds,
        root: PlanHash,
        parent: Participant,
        run: Run,
        budget: u64,
        result: &mut EventOverlay,
    ) -> HostResult<()> {
        let host = self.host;
        let actor = self.request.session;
        let mut participants = BTreeMap::from([(root, parent)]);
        let mut fuel = budget
            .checked_sub(run.fuel_used)
            .ok_or("Member fuel exhausted")?;
        let mut pending = VecDeque::from_iter(sends(root, run));
        while let Some((hash, entry)) = pending.pop_front() {
            let reader = host.assets.entries[&hash].installed.verified();
            let Change::SendMember(target, interface, _, _) = &entry.change else {
                continue;
            };
            let Value::Reference(Reference::Handle(instance)) = *target.value else {
                return Err("Invalid member handle".into());
            };
            let plan = host
                .routes
                .get(&(hash, *interface, instance))
                .copied()
                .flatten()
                .ok_or("Unknown member")?;
            let provider = host
                .assets
                .installed_plan(plan)
                .ok_or("Uninstalled provider")?
                .installed
                .verified();
            let definition = provider.executable();
            let policy = host.policy(
                definition,
                self.labels,
                actor,
                self.request.admitted_at_ms(),
            )?;
            if let std::collections::btree_map::Entry::Vacant(slot) = participants.entry(plan) {
                let projection = worlds.project(
                    &provider,
                    actor.principal,
                    &policy,
                    self.labels,
                    host.root.as_ref().ok_or("Missing image")?,
                    Some(self.overlay),
                )?;
                slot.insert(Participant {
                    projection: std::mem::take(projection),
                    edits: Edits::default(),
                });
            }
            let source = &mut participants.get_mut(&hash).unwrap().projection.dictionary;
            let (handler, argument) = checked(
                Member { instance, plan }.resolve_send(&reader, &provider, &entry, source),
            )?;
            let mut target = participants.remove(&plan).unwrap();
            let projection = &mut target.projection;
            let dictionary = &mut projection.dictionary;
            let argument = if plan == hash {
                argument
            } else {
                checked(transfer(
                    &argument,
                    &participants[&hash].projection.dictionary,
                    dictionary,
                ))?
            };
            let (session, _) =
                checked(policy.session(&browser(&host.connections, actor), 0, dictionary))?;
            let world = &mut projection.world;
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
            evaluator.allocations = Some(self.allocations);
            let handler_def = &definition.handlers[&handler];
            let mut args = vec![argument];
            for &id in handler_def.state.values() {
                args.push(checked(evaluator.input(id, dictionary))?);
            }
            let next = checked(evaluator.run_handler(
                handler,
                args,
                self.request.ingress(),
                dictionary,
                fuel,
            ))?;
            fuel = fuel
                .checked_sub(next.fuel_used.max(1))
                .ok_or("Member fuel exhausted")?;
            if next
                .observations
                .fields
                .keys()
                .any(|(k, _)| definition.relations[&k.relation].scope == Scope::PerSession)
                || next.changes.iter().any(|entry| match &entry.change {
                    Change::Set(k, ..)
                    | Change::Remove(k)
                    | Change::Create(k, _)
                    | Change::MoveAfter(k, _) => {
                        definition.relations[&k.relation].scope == Scope::PerSession
                    }
                    _ => false,
                })
            {
                return Err("Unbound provider session".into());
            }
            target.edits.apply(world, policy.partition, &next, None)?;
            participants.insert(plan, target);
            pending.extend(sends(plan, next));
        }
        for (hash, participant) in participants {
            let plan = host.assets.entries[&hash].installed.verified();
            participant
                .edits
                .persist(self, plan.executable(), &participant.projection, result)?;
        }
        Ok(())
    }
}
