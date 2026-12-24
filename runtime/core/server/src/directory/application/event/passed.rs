//! Writes to state that another instance passed to this one (LANG-59). The
//! rows keep the owner that they have, and the write obeys the policies that
//! the owner's current plan declares for them.

use super::*;
use crate::plans::verified::PlanAsset;
use commonfabric_core_ir::plan::PolicyDef;
use commonfabric_core_store::instances::Source;
use std::sync::Arc;

/// The policies that decide a write to one of the fields, or to the membership
/// of the relation if there is no field.
fn policies(
    plan: &ExecutablePlan,
    relation: &RelationDef,
    field: Option<FieldId>,
) -> Option<Vec<Option<PolicyDef>>> {
    let p = &relation.policies;
    let mut ids = vec![
        p.existence,
        p.declared_floor,
        p.write_ceiling,
        p.authorship,
        p.represented_principal,
        p.authorized_writers,
    ];
    if let Some(field) = field {
        let column = relation.fields.get(&field)?;
        ids.extend([
            column.floor,
            column.write_ceiling,
            column.ty.requires_integrity,
        ]);
    }
    let resolve = |id: Option<PolicyId>| match id {
        Some(id) => plan.policies.get(&id).cloned().map(Some),
        None => Some(None),
    };
    ids.into_iter().map(resolve).collect()
}

/// Loads the running plan of an instance that the person can see.
fn owner_plan(
    live: Option<&Live>,
    peer: Option<&Peer>,
    owner: [u8; 32],
) -> Result<InstancePlan, ReasonClass> {
    let (live, peer) = live.zip(peer).ok_or(ReasonClass::Policy)?;
    live.instance_plan(peer, owner, None)
        .ok_or(ReasonClass::Policy)
}

/// Returns the plan of the instance that owns a passed list. A linked child
/// keeps the plan that created it, so the owner can declare other policies by
/// now. The child does not enforce those, and its write is refused.
pub(super) fn list_owner(
    live: Option<&Live>,
    peer: Option<&Peer>,
    owner: [u8; 32],
    plan: &ExecutablePlan,
    relation: RelationId,
) -> Result<Arc<PlanAsset>, ReasonClass> {
    let provider = owner_plan(live, peer, owner)?.plan;
    let theirs = provider
        .relations
        .get(&relation)
        .ok_or(ReasonClass::Policy)?;
    let ours = &plan.relations[&relation];
    let scope = |plan: &ExecutablePlan, field| {
        let column = FieldUse { relation, field };
        plan.interface.field_scopes.get(&column).copied()
    };
    let equal = |field: FieldId| {
        let expected = policies(&provider, theirs, Some(field));
        expected.is_some()
            && policies(plan, ours, Some(field)) == expected
            && scope(plan, field) == scope(&provider, field)
    };
    if !ours.fields.keys().copied().all(equal)
        || policies(plan, ours, None) != policies(&provider, theirs, None)
    {
        return Err(ReasonClass::Policy);
    }
    Ok(provider)
}

/// Sets the field that a scalar input of this instance is bound to, and takes
/// the row that holds it out of the overlay if the event changed it already.
#[allow(clippy::too_many_arguments)]
pub(super) fn field(
    execution: &Execution<'_>,
    peer: Option<&Peer>,
    instance: [u8; 32],
    plan: &ExecutablePlan,
    policy: &client::BrowserPolicy,
    column: &FieldUse,
    value: &Datum,
    class: impl Fn(&commonfabric_core_kernel::TimedLabel) -> Result<u32, ReasonClass>,
    overlay: &mut EventOverlay,
) -> Result<(RelationKey, Row, Arc<PlanAsset>), ReasonClass> {
    let bindings = execution
        .reader
        .borrow_mut()
        .read(|s| s.bindings(Id::from_bytes(instance)))
        .map_err(|_| ReasonClass::Unavailable)?;
    let edge = bindings.iter().find_map(|(input, binding)| {
        let Source::Reference(edge) = &binding.source else {
            return None;
        };
        // A protected reference would have to label the value too.
        (policy.inputs.get(input) == Some(column) && edge.label == 0).then_some(edge)
    });
    let edge = edge.ok_or(ReasonClass::Policy)?;
    let provider = owner_plan(execution.live, peer, edge.instance)?.plan;
    let target = FieldUse {
        relation: RelationId(edge.relation),
        field: FieldId(edge.field),
    };
    let def = provider.relations.get(&target.relation);
    let def = def.ok_or(ReasonClass::Policy)?;
    let theirs = policies(&provider, def, Some(target.field)).ok_or(ReasonClass::Policy)?;
    let ours = &plan.relations[&column.relation];
    // A handler of another pattern is not one that the field's author named.
    if policies(plan, ours, Some(column.field)) != Some(theirs)
        || def.policies.authorized_writers.is_some()
        || def.fields[&target.field].storage != StorageClass::Column
        || def.scope != Scope::PerSpace
        || !matches!(def.kind, RowKind::Record)
        || provider.interface.field_scopes.contains_key(&target)
    {
        return Err(ReasonClass::Policy);
    }
    let key = RelationKey {
        lineage: provider.header.lineage,
        relation: target.relation,
    };
    if overlay.deletes.contains(&(key, edge.row)) {
        return Err(ReasonClass::NotFound);
    }
    let changed = |(k, row): &(RelationKey, Row)| *k == key && row.id == edge.row;
    let mut row = match overlay.upserts.iter().position(changed) {
        Some(index) => overlay.upserts.swap_remove(index).1,
        None => execution
            .reader
            .borrow_mut()
            .read(|s| s.get(key, &edge.row))
            .map_err(|_| ReasonClass::Unavailable)?
            .ok_or(ReasonClass::NotFound)?,
    };
    if row.owner != edge.instance
        || row.partition != 0
        || row.reference_labels.contains_key(&edge.field)
    {
        return Err(ReasonClass::NotFound);
    }
    let ty = &def.fields[&target.field].ty;
    if ty.optional && matches!(*value.value, Value::Undefined) {
        row.fields.remove(&edge.field);
    } else {
        let stored = client::encode_field(&provider, ty.ty, value)?;
        row.fields.insert(edge.field, stored);
    }
    row.field_labels.insert(edge.field, class(&value.label)?);
    Ok((key, row, provider))
}
