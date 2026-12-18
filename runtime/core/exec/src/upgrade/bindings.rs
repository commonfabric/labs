//! Checks the stored field and parameter identities at both ends of a binding.

use super::*;
use commonfabric_core_store::instances::{RetainedBinding, VerbSource};
use commonfabric_core_verify::{InstalledPlan, PlanSchema};

pub(crate) fn broken_binding(
    store: &Store,
    old: &PlanSchema<'_>,
    new: &VerifiedPlan<'_>,
) -> binding::Result<Option<UpgradeRejection>> {
    let mut plans = BTreeMap::new();
    let mut consumer = old.header.lineage;
    let fits = store.read(|snapshot| {
        snapshot.retained_bindings_fit(old.header.lineage, |edge| {
            let accepted = fits_edge(store, snapshot, &mut plans, old, new, &edge)?;
            if !accepted {
                consumer = edge.child.lineage;
            }
            Ok(accepted)
        })
    })?;
    Ok((!fits).then_some(UpgradeRejection::ConsumerContractBroken(consumer)))
}

fn fits_edge(
    store: &Store,
    snapshot: &binding::Snapshot<'_>,
    plans: &mut BTreeMap<PlanHash, InstalledPlan>,
    old: &PlanSchema<'_>,
    new: &VerifiedPlan<'_>,
    edge: &RetainedBinding,
) -> binding::Result<bool> {
    if edge.consumer_moves && !input_fits(old, new, edge) {
        return Ok(false);
    }
    let target = match &edge.binding.source {
        Source::Instance(t) => Some(t),
        Source::Verb(v) => Some(&v.target),
        _ => None,
    };
    if let Some(t) = target {
        if !edge.binding.fields.is_empty() || edge.binding.allow_skip {
            return Ok(false);
        }
        if edge.consumer_moves && edge.provider_moves {
            return Ok(handle_fits(new, new, old, edge));
        }
        let other = if edge.consumer_moves {
            PlanHash(t.provider)
        } else {
            edge.child.plan
        };
        if !load_plan(store, snapshot, other, plans)? {
            return Ok(false);
        }
        let peer = plans[&other].verified();
        return Ok(if edge.consumer_moves {
            handle_fits(new, &peer, &peer, edge)
        } else {
            handle_fits(&peer, new, old, edge)
        });
    }
    if !edge.provider_moves {
        return Ok(true);
    }
    match &edge.binding.source {
        Source::Reference(link) => {
            let id = RelationId(link.relation);
            let Some((a, b)) = old.relations.get(&id).zip(new.relations.get(&id)) else {
                return Ok(false);
            };
            Ok(std::iter::once(&link.field)
                .chain(edge.binding.fields.values())
                .all(|&f| {
                    let id = FieldId(f);
                    a.fields
                        .get(&id)
                        .zip(b.fields.get(&id))
                        .is_some_and(|(x, y)| {
                            x.storage == y.storage && field_fits(old, &x.ty, new, &y.ty)
                        })
                }))
        }
        Source::Query { query_id, .. } => {
            let id = QueryId(*query_id);
            let columns = edge.binding.fields.values().copied().map(FieldId).collect();
            Ok(query_fits(old, id, new, id, &columns)
                && old
                    .interface
                    .queries
                    .iter()
                    .filter(|(_, q)| q.query == id)
                    .all(|(key, _)| {
                        new.interface
                            .queries
                            .get(key)
                            .is_some_and(|q| q.query == id)
                    }))
        }
        Source::Value(_) | Source::Verb(_) | Source::Instance(_) => Ok(true),
    }
}

// Load only the pinned endpoint and its named imports. A linked child can
// retain an older plan even when both endpoints share a lineage.
fn load_plan(
    store: &Store,
    snapshot: &binding::Snapshot<'_>,
    root: PlanHash,
    plans: &mut BTreeMap<PlanHash, InstalledPlan>,
) -> binding::Result<bool> {
    let mut stack = vec![(root, None::<Vec<u8>>)];
    while let Some((hash, pending)) = stack.pop() {
        if plans.contains_key(&hash) {
            continue;
        }
        if let Some(bytes) = pending {
            let imports = plans.values().collect::<Vec<_>>();
            let Ok(plan) = InstalledPlan::install_with_imports(&bytes, hash, &imports) else {
                return Ok(false);
            };
            plans.insert(hash, plan);
        } else {
            let bytes = match snapshot.plan_bytes(hash)? {
                Some(bytes) => bytes,
                None => match crate::space_instance::following::release_bytes(store, hash)? {
                    Some(bytes) => bytes,
                    None => return Ok(false),
                },
            };
            let Ok(plan) = decode_executable(&bytes) else {
                return Ok(false);
            };
            if executable_hash(&plan).ok() != Some(hash) {
                return Ok(false);
            }
            stack.push((hash, Some(bytes)));
            for sub in plan.sub_plans.values() {
                if let SubPlanTarget::Plan { hash } = sub.target {
                    stack.push((hash, None));
                }
            }
        }
    }
    Ok(true)
}

fn field_fits(old: &PlanSchema<'_>, a: &FieldType, new: &PlanSchema<'_>, b: &FieldType) -> bool {
    a.optional == b.optional && old.accepts_export(a.ty, new, b.ty)
}

fn referenced_row(ty: &TypeDef) -> Option<(TypeId, Option<FieldId>, bool)> {
    let TypeDef::Reference { kind } = ty else {
        return None;
    };
    match *kind {
        RefKind::RowRef { row_type } => Some((row_type, None, false)),
        RefKind::FieldRef { row_type, field } => Some((row_type, Some(field), false)),
        RefKind::Writable { row_type, field } => Some((row_type, Some(field), true)),
        _ => None,
    }
}

fn input_fits(old: &PlanSchema<'_>, new: &VerifiedPlan<'_>, edge: &RetainedBinding) -> bool {
    let Some((a, b)) = old.inputs.get(&edge.input).zip(new.inputs.get(&edge.input)) else {
        return false;
    };
    let binding = &edge.binding;
    let before = &old.types[a.ty.0 as usize];
    let after = &new.types[b.ty.0 as usize];
    match &binding.source {
        Source::Reference(_) => {
            let InputKind::Reference { reads, writes } = &b.kind else {
                return false;
            };
            if !crate::space_instance::compatible(new, b, binding) {
                return false;
            }
            let Some(((x, previous, was_writable), (y, current, writable))) =
                referenced_row(before).zip(referenced_row(after))
            else {
                return false;
            };
            let (TypeDef::Row { fields: left }, TypeDef::Row { fields: right }) =
                (&old.types[x.0 as usize], &new.types[y.0 as usize])
            else {
                return false;
            };
            previous == current
                && was_writable == writable
                && reads.union(writes).chain(current.as_ref()).all(|f| {
                    left.get(f)
                        .zip(right.get(f))
                        .is_some_and(|(x, y)| field_fits(old, x, new, y))
                })
        }
        Source::Query { .. } => {
            let (InputKind::Query { parameters: x }, InputKind::Query { parameters: y }) =
                (&a.kind, &b.kind)
            else {
                return false;
            };
            same_parameters(old, x, new, y)
                && crate::space_instance::compatible(new, b, binding)
                && old.accepts_export(a.ty, new, b.ty)
        }
        Source::Instance(t) => {
            let number = match before {
                TypeDef::Reference {
                    kind: RefKind::Instance { interface },
                } => interface.0,
                TypeDef::Reference {
                    kind: RefKind::Collection { row_type },
                } => row_type.0,
                _ => return false,
            };
            t.interface == number && old.accepts_export(a.ty, new, b.ty)
        }
        Source::Verb(v) => {
            let TypeDef::Reference {
                kind: RefKind::Verb { signature },
            } = before
            else {
                return false;
            };
            v.target.interface == signature.0 && old.accepts_export(a.ty, new, b.ty)
        }
        Source::Value(_) => true,
    }
}

fn handle_fits(
    reader: &VerifiedPlan<'_>,
    provider: &VerifiedPlan<'_>,
    bound: &PlanSchema<'_>,
    edge: &RetainedBinding,
) -> bool {
    let Some(slot) = reader.inputs.get(&edge.input) else {
        return false;
    };
    let TypeDef::Reference { kind } = &reader.types[slot.ty.0 as usize] else {
        return false;
    };
    let id = match (&edge.binding.source, kind) {
        (Source::Verb(v), RefKind::Verb { signature }) => {
            let TypeDef::Signature { parameters, result } = &reader.types[signature.0 as usize]
            else {
                return false;
            };
            let Some(h) = provider.handlers.get(&HandlerId(v.handler)) else {
                return false;
            };
            return (edge.consumer_moves || v.target.interface == signature.0)
                && accepts_arguments(reader, parameters[0], provider, h.argument_row_type)
                && reader.accepts_export(*result, provider, h.result)
                && verb_fits(bound, provider, v);
        }
        (Source::Instance(t), RefKind::Collection { .. }) => {
            return reader.hash() == provider.hash() && t.label == 0;
        }
        (Source::Instance(t), RefKind::Instance { interface }) if t.interface == interface.0 => {
            interface
        }
        _ => return false,
    };
    if !reader.accepts_slot(*id, provider) {
        return false;
    }
    let minimum = &reader.interface.requires[id];
    let mut contract = ConsumerContract {
        consumer: reader.header.lineage,
        bound,
        verbs: Default::default(),
        views: Default::default(),
        queries: Default::default(),
    };
    for field in minimum.outputs.values() {
        for (&view, output) in &bound.interface.outputs {
            if output.name.accepts(&field.name) {
                for (&column, f) in &output.fields {
                    if f.name.accepts(&field.name) {
                        contract.views.entry(view).or_default().insert(column);
                    }
                }
            }
        }
    }
    for verb in minimum.verbs.values() {
        let Some((&key, _)) = bound
            .interface
            .verbs
            .iter()
            .find(|(_, v)| v.name.accepts(&verb.name))
        else {
            return false;
        };
        let Some(v) = provider.interface.verbs.get(&key) else {
            return false;
        };
        if !accepts_arguments(
            reader,
            verb.argument_row_type,
            provider,
            v.argument_row_type,
        ) || !reader.accepts_export(verb.result, provider, v.result)
        {
            return false;
        }
        contract.verbs.insert(key);
    }
    for query in minimum.queries.values() {
        let Some((&key, _)) = bound
            .interface
            .queries
            .iter()
            .find(|(_, q)| q.name.accepts(&query.name))
        else {
            return false;
        };
        let Some(q) = provider.interface.queries.get(&key) else {
            return false;
        };
        if !same_parameters(
            reader,
            &query.parameters,
            provider,
            &provider.queries[&q.query].parameters,
        ) {
            return false;
        }
        let (TypeDef::Row { fields }, TypeDef::Row { fields: actual }) = (
            &reader.types[query.row_type.0 as usize],
            &provider.types[q.row_type.0 as usize],
        ) else {
            return false;
        };
        if !fields.iter().all(|(id, f)| {
            actual
                .get(id)
                .is_some_and(|a| accepts_field(reader, f, provider, a))
        }) {
            return false;
        }
        contract
            .queries
            .insert(key, fields.keys().copied().collect());
    }
    contract.accepts(provider)
}

fn verb_fits(old: &PlanSchema<'_>, new: &VerifiedPlan<'_>, v: &VerbSource) -> bool {
    let id = HandlerId(v.handler);
    let Some((a, b)) = old.handlers.get(&id).zip(new.handlers.get(&id)) else {
        return false;
    };
    let captures = |plan: &ExecutablePlan| {
        plan.interface
            .verb_captures
            .values()
            .flat_map(|map| map.values())
            .any(|capture| capture.handler == id && capture.input.0 == v.captured_input)
    };
    let contract = ConsumerContract {
        consumer: old.header.lineage,
        bound: old,
        verbs: a.exported_verb.into_iter().collect(),
        views: Default::default(),
        queries: Default::default(),
    };
    contract.accepts(new)
        && accepts_arguments(old, a.argument_row_type, new, b.argument_row_type)
        && old.accepts_export(a.result, new, b.result)
        && a.bound == b.bound
        && a.exported_verb == b.exported_verb
        && new.relations.contains_key(&RelationId(v.relation))
        && (!a.bound
            || (captures(old)
                && captures(new)
                && a.state == b.state
                && old
                    .inputs
                    .get(&InputId(v.captured_input))
                    .zip(new.inputs.get(&InputId(v.captured_input)))
                    .is_some_and(|(input, next)| old.accepts_export(input.ty, new, next.ty))))
        && old.interface.owner_handlers.contains(&id) == new.interface.owner_handlers.contains(&id)
        && old.interface.sender_handlers.contains(&id)
            == new.interface.sender_handlers.contains(&id)
}
