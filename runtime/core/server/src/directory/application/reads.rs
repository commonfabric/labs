//! The stored relations of an instance that one request reads.
//!
//! A projection loads the rows of the relations a request names and of the
//! relations every evaluation needs, and scans no other relation. A request
//! names relations through the plan's verified summaries: a view through its
//! inputs, and an event through its handler's effects. Where a request cannot
//! be bounded this way, the functions here return `None` and the projection
//! loads every relation.

use std::collections::BTreeSet;

use commonfabric_core_compiler::PlanLock;
use commonfabric_core_ir::plan::*;
use commonfabric_core_kernel::Label;
use commonfabric_core_store::labels::LabelStore;

use crate::{
    directory::Peer,
    exec_core::demand::{collections, include_targets, include_type_targets},
};

/// The relations a read of `view` names. A view with a template mounts
/// further views, so a read of one is not bounded.
pub(super) fn view(plan: &ExecutablePlan, view: ViewId) -> Option<BTreeSet<RelationId>> {
    let view = plan.views.get(&view)?;
    view.template
        .is_none()
        .then(|| collections(plan, view.inputs.iter().cloned()))
}

/// The relations an event of `handler` names: those of its effect summary,
/// and those of the rows its argument and state inputs can reference. A
/// handler that sends an event or creates an instance is not bounded.
pub(super) fn handler(plan: &ExecutablePlan, handler: HandlerId) -> Option<BTreeSet<RelationId>> {
    let handler = plan.handlers.get(&handler)?;
    let effects = &handler.effects;
    if !effects.sends.is_empty() || !effects.creates_instances.is_empty() {
        return None;
    }
    let mut relations = effects
        .reads
        .relations
        .iter()
        .chain(&effects.creates)
        .chain(&effects.removes)
        .copied()
        .collect::<BTreeSet<_>>();
    relations.extend(
        effects
            .reads
            .fields
            .iter()
            .chain(&effects.writes)
            .map(|field| field.relation),
    );
    for query in &effects.reads.queries {
        relations.extend(collections(
            plan,
            plan.queries.get(query)?.inputs.iter().cloned(),
        ));
    }
    let mut parameters = vec![handler.argument_row_type];
    for input in handler.state.values() {
        parameters.push(plan.inputs.get(input)?.ty);
    }
    include_type_targets(plan, parameters, &mut relations);
    Some(relations)
}

/// The relations whose one row for each scope holds the plan's inputs, as the
/// lock names them: the root each is named under, and its number in the lock.
pub(super) fn singletons<'a>(
    plan: &'a ExecutablePlan,
    lock: &'a PlanLock,
) -> impl Iterator<Item = (&'a str, u32, RelationId, &'a RelationDef)> {
    lock.relations.active.iter().filter_map(|(path, &number)| {
        let relation = RelationId(number);
        let def = plan.relations.get(&relation)?;
        let (root, scope) = path.rsplit_once('/')?;
        (scope == format!("{:?}", def.scope)).then_some((root, number, relation, def))
    })
}

/// The relations to scan for a request that names `named`: those, the input
/// singletons, the inputs of every rule's query, the sources of a relation
/// that is not stored, and the relations their rows can reference. Returns
/// `None` where the plan does not bound them.
pub(super) fn scanned(
    plan: &ExecutablePlan,
    lock: Option<&[u8]>,
    mut named: BTreeSet<RelationId>,
) -> Option<BTreeSet<RelationId>> {
    // A member collection held in a field or bound from another instance
    // reaches rows that no input summary names.
    let unbounded = |input: &ViewInput| {
        matches!(
            input,
            ViewInput::Members {
                collection: CollectionSource::Binding { .. } | CollectionSource::Field { .. },
                ..
            }
        )
    };
    if plan
        .views
        .values()
        .flat_map(|view| view.inputs.iter())
        .chain(plan.queries.values().flat_map(|query| query.inputs.iter()))
        .any(unbounded)
    {
        return None;
    }
    let lock = PlanLock::parse(std::str::from_utf8(lock?).ok()?).ok()?;
    named.extend(singletons(plan, &lock).map(|(_, _, relation, _)| relation));
    for rule in plan.rules.values() {
        named.extend(collections(
            plan,
            plan.queries.get(&rule.query)?.inputs.iter().cloned(),
        ));
    }
    loop {
        let before = named.len();
        for relation in named.clone() {
            match &plan.relations.get(&relation)?.source {
                RelationSource::Stored | RelationSource::Occurrences { .. } => {}
                RelationSource::Derived { query, .. }
                | RelationSource::Interface {
                    collection: CollectionSource::Query { query },
                    ..
                } => named.extend(collections(
                    plan,
                    plan.queries.get(query)?.inputs.iter().cloned(),
                )),
                RelationSource::Interface {
                    collection: CollectionSource::Relation { relation },
                    ..
                } => {
                    named.insert(*relation);
                }
                RelationSource::Interface { .. } => return None,
            }
        }
        include_targets(plan, &mut named);
        if named.len() == before {
            return Some(named);
        }
    }
}

/// Whether a row of every label class in the space passes the checks a
/// projection makes on the labels of each row it loads. Where one class
/// fails, a row the request does not read can refuse the whole projection,
/// so the projection has to load that row to decide.
pub(super) fn admits_every_class(store: &LabelStore, peer: &Peer) -> bool {
    (0..)
        .map_while(|id| store.class_shape(id).map(|_| id))
        .all(|id| {
            let Some(shape) = store
                .label(id)
                .and_then(|label| store.dictionary().resolve(label).ok())
            else {
                return false;
            };
            let label = Label {
                confidentiality: shape.confidentiality().to_vec(),
                integrity: shape.integrity().to_vec(),
            };
            shape.exchange_units().is_empty()
                && (id != 0 || label == Label::default())
                && peer.verified.admits_label(&label)
        })
}
