//! Some declarations depend on the current principal or invoking handler.
//! The verified machine checks these at invocation. The store's generic
//! history policy evaluator knows no invocation and cannot check them, so
//! carry those row changes with the directory's branch event. Merge always
//! replays the input and never imports these projections into main.

use super::*;
use commonfabric_core_store::{
    binding::Row,
    history::Branch,
    log::{RebuiltState, RowHeader},
    schema::Value,
    sequencer::EventOverlay,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

#[derive(Serialize, Deserialize)]
pub(in crate::directory) struct Edit {
    lineage: [u8; 32],
    relation: u32,
    id: [u8; 32],
    value: Option<Payload>,
}

#[derive(Serialize, Deserialize)]
struct Payload {
    header: RowHeader,
    fields: BTreeMap<u32, Value>,
    labels: BTreeMap<u32, u32>,
}

pub(super) fn contextual(plan: &ExecutablePlan, relation: RelationId) -> bool {
    let def = &plan.relations[&relation];
    def.policies.authorized_writers.is_some()
        || def.fields.values().any(|f| {
            f.ty.requires_integrity.is_some()
                || [f.floor, f.write_ceiling].into_iter().flatten().any(|id| {
                    let p = &plan.policies[&id];
                    p.authorship.is_some()
                        || p.represented_principal.is_some()
                        || p.authorized_writers.is_some()
                })
        })
}

/// Takes the rows of `plan` that the store cannot check out of `overlay`. The rows of
/// other patterns that the event called stay, and the store checks them.
pub(super) fn extract(plan: &ExecutablePlan, overlay: &mut EventOverlay) -> Vec<Edit> {
    let own = |key: &RelationKey| {
        key.lineage == plan.header.lineage
            && plan.relations.contains_key(&key.relation)
            && contextual(plan, key.relation)
    };
    let mut edits = vec![];
    for (key, row) in overlay.upserts.extract_if(.., |(key, _)| own(key)) {
        let header = RowHeader {
            partition: row.partition,
            owner: row.owner,
            issuer: row.issuer,
            labels: row.labels,
            expiry: row.expiry,
            version: row.version,
            occurrence: row.occurrence,
        };
        edits.push(Edit {
            lineage: key.lineage.0,
            relation: key.relation.0,
            id: row.id,
            value: Some(Payload {
                header,
                fields: row.fields,
                labels: row.field_labels,
            }),
        });
    }
    for (key, id) in overlay.deletes.extract_if(.., |(key, _)| own(key)) {
        edits.push(Edit {
            lineage: key.lineage.0,
            relation: key.relation.0,
            id,
            value: None,
        });
    }
    edits
}

pub(super) type Rows = BTreeMap<(RelationKey, [u8; 32]), Row>;

pub(super) fn resolve(
    branch: &Branch,
    actor: commonfabric_core_store::events::PrincipalId,
    installed: &InstancePlan,
    store: &LabelStore,
    mut base: RebuiltState,
    limit: Option<&commonfabric_core_kernel::ReadLimit>,
) -> Option<Rows> {
    let plan = &installed.plan;
    let (_, image) = installed.branch.as_ref()?;
    let relations = plan
        .relations
        .iter()
        .filter_map(|(&id, d)| (d.scope != Scope::PerSession && contextual(plan, id)).then_some(id))
        .collect::<BTreeSet<_>>();
    if relations.is_empty() {
        return Some(Default::default());
    }
    let lineage = plan.header.lineage;
    // An overlay must not mask a tightening or a different live declaration.
    for (&id, def) in &plan.policies {
        if branch.overrides().contains_key(&(lineage, id))
            || store
                .policies()
                .get(&(lineage, id))
                .is_some_and(|p| p != def)
        {
            return None;
        }
    }
    for edit in image.edits.iter().filter(|e| e.lineage == lineage.0) {
        let key = RelationKey {
            lineage,
            relation: RelationId(edit.relation),
        };
        if !relations.contains(&key.relation) {
            return None;
        }
        let rows = base.entry(key).or_default();
        let old = rows.remove(&edit.id);
        if let Some(Payload {
            header: h,
            fields,
            labels: field_labels,
        }) = &edit.value
        {
            rows.insert(
                edit.id,
                Row {
                    id: edit.id,
                    owner: h.owner,
                    partition: h.partition,
                    issuer: h.issuer,
                    labels: h.labels,
                    expiry: h.expiry,
                    version: h.version,
                    occurrence: h.occurrence.clone(),
                    fields: fields.clone(),
                    field_labels: field_labels.clone(),
                    reference_labels: old
                        .as_ref()
                        .map(|r| r.reference_labels.clone())
                        .unwrap_or_default(),
                    visibility: old.map(|r| r.visibility).unwrap_or_default(),
                },
            );
        }
    }
    let clearance = crate::describe::clearance(actor, store, limit);
    let mut result = Rows::new();
    for (key, rows) in base {
        if !relations.contains(&key.relation) {
            continue;
        }
        let def = &plan.relations[&key.relation];
        let p = &def.policies;
        if p.existence.is_some()
            || p.declared_floor.is_some()
            || p.write_ceiling.is_some()
            || p.authorship.is_some()
            || p.represented_principal.is_some()
        {
            return None;
        }
        for row in rows.into_values() {
            if def.scope == Scope::PerUser
                && row.owner != actor.0
                && installed.ui.as_ref()?.configured()
            {
                continue;
            }
            let l = row.labels;
            for class in [l.declared, l.derived, l.integrity, l.existence, l.link]
                .into_iter()
                .chain(row.field_labels.values().copied())
                .chain(
                    row.reference_labels
                        .values()
                        .flat_map(|l| [l.link, l.supplier, l.requirement]),
                )
                .chain(row.visibility.values().copied())
            {
                if !clearance.allows(store.dictionary().resolve(store.label(class)?).ok()?) {
                    return None;
                }
            }
            for (field, column) in &def.fields {
                for id in [
                    column.floor,
                    column.write_ceiling,
                    column.ty.requires_integrity,
                ]
                .into_iter()
                .flatten()
                {
                    let rule = &plan.policies[&id];
                    if !rule.confidentiality.clauses.is_empty() {
                        return None;
                    }
                    if rule.integrity != IntegrityExpr::None && row.fields.contains_key(&field.0) {
                        let name = did(&actor.0);
                        let floor =
                            commonfabric_core_exec::cfc::integrity_floor(&rule.integrity, &name)
                                .ok()?;
                        let evidence = store
                            .class_shape(*row.field_labels.get(&field.0).unwrap_or(&l.derived))?
                            .integrity();
                        if !commonfabric_core_kernel::integrity_satisfies_floor(
                            evidence,
                            &floor,
                            &Default::default(),
                        ) {
                            return None;
                        }
                    }
                }
            }
            result.insert((key, row.id), row);
        }
    }
    Some(result)
}

/// A fresh fork has no shadowed rows. Check the retained declarations once
/// per relation so enumerating a public window does not decode every plan
/// once per row. Any label, declaration or overlay uses checked point reads,
/// and so does a row whose lineage has a plan that does not decode.
pub(super) fn public_base(
    branch: &Branch,
    store: &Store,
    plan: &ExecutablePlan,
    base: &mut RebuiltState,
    mut collect: impl FnMut(RelationKey, Row),
) -> Option<()> {
    if !branch.events().is_empty() || !branch.overrides().is_empty() {
        return Some(());
    }
    let retained = store.retained_declarations().ok()?;
    for (&key, rows) in base {
        if !retained.complete(key.lineage) {
            continue;
        }
        let retained = &retained.plans;
        let def = &plan.relations[&key.relation];
        let p = &def.policies;
        if p.declared_floor.is_some()
            || p.existence.is_some()
            || p.write_ceiling.is_some()
            || p.authorship.is_some()
            || p.authorized_writers.is_some()
            || p.represented_principal.is_some()
            || def.fields.values().any(|f| {
                f.floor.is_some() || f.ty.requires_integrity.is_some() || f.write_ceiling.is_some()
            })
            || !retained
                .iter()
                .any(|v| v.lineage == key.lineage && v.relations.get(&key.relation) == Some(def))
            || retained.iter().any(|v| {
                v.lineage == key.lineage && v.relations.get(&key.relation).is_some_and(|d| d != def)
            })
        {
            continue;
        }
        for (_, row) in rows.extract_if(.., |_, r| {
            r.labels == Default::default()
                && r.field_labels.values().all(|&id| id == 0)
                && r.reference_labels.is_empty()
                && r.visibility.values().all(|&id| id == 0)
        }) {
            collect(key, row);
        }
    }
    Some(())
}
