//! The stored relations of an instance that one request reads.
//!
//! A projection loads the rows of the relations a request names and of the
//! relations every evaluation needs, and scans no other relation. A request
//! names relations through the plan's verified summaries: a view through its
//! inputs, and an event through its handler's effects. Where a request cannot
//! be bounded this way, the functions here return `None` and the projection
//! loads every relation.
//!
//! A view that is a window over a sort of a relation, with an index declared
//! for the sort, names the relation and reads only the rows at the start of
//! the index (STORE-38).

#[cfg(test)]
mod tests;

use std::collections::BTreeSet;

use commonfabric_core_compiler::PlanLock;
use commonfabric_core_exec::eval::indexed::{SortedWindow, sorted_window};
use commonfabric_core_ir::plan::*;
use commonfabric_core_kernel::{Clearance, Label};
use commonfabric_core_store::{
    binding::{Row, Snapshot, Window},
    labels::LabelStore,
    schema::{RelationKey, Value},
};

use crate::{
    directory::Peer,
    exec_core::demand::{collections, include_targets, include_type_targets},
};

/// The relations a request names, and the one among them that it reads only
/// as a window of an index.
pub(in crate::directory) struct Named {
    relations: BTreeSet<RelationId>,
    window: Option<SortedWindow>,
    /// The relations an event appends to. It creates rows in them and has no
    /// other effect on them, where a move counts as a removal.
    appends: BTreeSet<RelationId>,
}

/// Both views and verbs can reach additional rows through imported interfaces.
pub(super) fn local(plan: &ExecutablePlan, named: Option<Named>) -> Option<Named> {
    named.filter(|_| plan.interface.requires.is_empty())
}

/// Only a live peer's direct verb has a complete local effect summary.
pub(super) fn direct<L, P>(
    live: Option<L>,
    peer: Option<P>,
    branch: bool,
    queued: bool,
) -> Option<(L, P)> {
    live.zip(peer).filter(|_| !branch && !queued)
}

/// A read grant checks loaded rows individually. A mounted or configured
/// root can read rows outside the input summary.
pub(super) fn bounded(
    mounted: bool,
    configured: bool,
    granted: Option<bool>,
    admits: impl FnOnce() -> bool,
) -> bool {
    !mounted && !configured && granted == Some(false) && admits()
}

fn local_fields(plan: &ExecutablePlan, relation: RelationId) -> bool {
    plan.interface
        .field_scopes
        .keys()
        .all(|field| field.relation != relation)
}

/// The relations a read of `view` names. A view with a template mounts
/// further views, so a read of one is not bounded.
pub(super) fn view(plan: &ExecutablePlan, view: ViewId) -> Option<Named> {
    let view = plan.views.get(&view)?;
    // A field kept for each session is joined to a row after the load, by
    // the row's identifier, so such a relation is loaded whole.
    let window =
        sorted_window(plan, view.query).filter(|window| local_fields(plan, window.relation));
    view.template.is_none().then(|| Named {
        relations: collections(plan, view.inputs.iter().cloned()),
        window,
        appends: BTreeSet::new(),
    })
}

/// The relations an event of `handler` names: those of its effect summary,
/// and those of the rows its argument and state inputs can reference. A
/// handler that sends an event or creates an instance is not bounded.
pub(super) fn handler(
    plan: &ExecutablePlan,
    handler: HandlerId,
    arguments: PlanSet<RelationId>,
) -> Option<Named> {
    if plan.interface.reviewed_writers.contains(&handler) {
        return None;
    }
    let handler = plan.handlers.get(&handler)?;
    let effects = &handler.effects;
    if !effects.sends.is_empty() || !effects.creates_instances.is_empty() {
        return None;
    }
    let mut relations = effects
        .reads
        .relations
        .iter()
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
        // A collection the handler is given is not read by being given. A
        // read of its rows is in the effects.
        let ty = plan.inputs.get(input)?.ty;
        let collection = matches!(plan.types.get(ty.0 as usize)?, TypeDef::Array { element }
        if matches!(plan.types.get(element.0 as usize), Some(TypeDef::Reference {
            kind: RefKind::RowRef { .. },
        })));
        if !collection {
            parameters.push(ty);
        }
    }
    relations.extend(arguments);
    include_type_targets(plan, parameters, &mut relations)?;
    Some(Named {
        appends: effects.creates.difference(&relations).copied().collect(),
        relations,
        window: None,
    })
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
        // The compiler gives presence its own singleton within the session.
        let presence = scope == "Presence"
            && def.scope == Scope::PerSession
            && def
                .fields
                .values()
                .all(|f| f.storage == StorageClass::Presence);
        (presence || scope == format!("{:?}", def.scope)).then_some((root, number, relation, def))
    })
}

/// What a projection loads for a request: the relations it scans, and the
/// relation it reads the start of an index of.
pub(super) struct Loaded {
    pub scanned: BTreeSet<RelationId>,
    pub window: Option<SortedWindow>,
    pub appends: BTreeSet<RelationId>,
}

impl Loaded {
    pub(super) fn scan(&self, relation: RelationId, borrowed: bool) -> bool {
        borrowed || self.scanned.contains(&relation)
    }
}

/// The relations to scan for a request that names `named`: those, the input
/// singletons, the inputs of every rule's query, the sources of a relation
/// that is not stored, and the relations their rows can reference. A
/// relation the request reads as a window of an index is scanned only where
/// one of those needs it too. Returns `None` where the plan does not bound
/// them.
pub(super) fn loaded(plan: &ExecutablePlan, lock: Option<&[u8]>, named: Named) -> Option<Loaded> {
    let Named {
        mut relations,
        window,
        appends,
    } = named;
    if let Some(window) = &window {
        relations.remove(&window.relation);
    }
    let scanned = scanned(plan, lock, relations)?;
    Some(Loaded {
        window: window.filter(|window| !scanned.contains(&window.relation)),
        appends: appends.difference(&scanned).copied().collect(),
        scanned,
    })
}

/// The rows a window reads through its index: from the start of the index
/// in each class, as many of the instance's live rows as the window can
/// hold. `keep` says whether a row is one the projection loads. Returns
/// `None` where the projection has to scan the relation to answer as it
/// would have: a class of the index is withheld from `clearance`, a row's
/// sort field is NaN, which the comparison and the index order differently,
/// or the rows of other instances outnumber this one's at the start of the
/// index.
pub(super) fn window_rows(
    snapshot: &Snapshot<'_>,
    store: &LabelStore,
    clearance: &Clearance,
    key: RelationKey,
    window: &SortedWindow,
    time: i64,
    keep: impl Fn(&Row) -> bool,
) -> commonfabric_core_store::binding::Result<Option<Vec<Row>>> {
    // A projection keeps a row through the second it expires in, and the
    // store's seek counts that row as expired, so the seek starts a second
    // earlier.
    let classes = snapshot.live_classes(key, window.index, time.saturating_sub(1))?;
    let readable = |class: &u32| {
        store
            .label(*class)
            .and_then(|label| store.dictionary().resolve(label).ok())
            .is_some_and(|shape| clearance.allows(shape))
    };
    if !classes.iter().all(readable) {
        return Ok(None);
    }
    let page = |class, prefix, limit, after: Option<&_>| {
        snapshot.ordered_page(
            key,
            Window {
                index: window.index,
                class,
                prefix,
                reverse: false,
                limit,
            },
            after,
        )
    };
    // The comparison finds NaN equal to every number, where the index
    // orders it after every number. The index ties the two zeros, as the
    // comparison does.
    let unordered = [Some(Value::Number(Number::new(f64::NAN).bits()))];
    let mut rows = vec![];
    // Rows read past the window, before the scan is the cheaper answer.
    let spare = 4 * window.rows + 64;
    for class in classes {
        if !page(class, &unordered, 1, None)?.is_empty() {
            return Ok(None);
        }
        let (mut kept, mut read, mut after) = (0, 0, None);
        while kept < window.rows {
            let batch = page(class, &[], (window.rows - kept) as u32, after.as_ref())?;
            if batch.is_empty() {
                break;
            }
            for (_, cursor, row) in batch {
                read += 1;
                if keep(&row) {
                    kept += 1;
                    rows.push(row);
                }
                after = Some(cursor);
            }
            if read > window.rows + spare {
                return Ok(None);
            }
        }
    }
    Ok(Some(rows))
}

/// The relations a projection scans for a request that names `named`.
fn scanned(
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
            let shape = store
                .label(id)
                .and_then(|label| store.dictionary().resolve(label).ok());
            admits_class(id, shape, |label| peer.verified.admits_label(label))
        })
}

fn admits_class(
    id: u32,
    shape: Option<&commonfabric_core_kernel::FactoredLabel>,
    admits: impl FnOnce(&Label) -> bool,
) -> bool {
    let Some(shape) = shape else { return false };
    let label = Label {
        confidentiality: shape.confidentiality().to_vec(),
        integrity: shape.integrity().to_vec(),
    };
    shape.exchange_units().is_empty() && (id != 0 || label == Label::default()) && admits(&label)
}
