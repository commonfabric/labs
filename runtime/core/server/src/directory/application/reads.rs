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
use commonfabric_core_exec::eval::indexed::{Bound, SortedWindow, sorted_window_for};
use commonfabric_core_ir::plan::*;
use commonfabric_core_kernel::{Clearance, FactoredLabel, Label};
use commonfabric_core_store::{
    binding::{Row, Snapshot},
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
    seeks: BTreeSet<(RelationId, SearchIndexId)>,
    relations: BTreeSet<RelationId>,
    window: Option<SortedWindow>,
    search: Option<(QueryId, RelationId)>,
    /// The relations an event appends to. It creates rows in them and has no
    /// other effect on them, where a move counts as a removal.
    appends: BTreeSet<RelationId>,
}

impl Named {
    pub(super) fn demand(
        &mut self,
        demand: &commonfabric_core_exec::eval::indexed::groups::Demand,
    ) {
        if let Some(first) = self.window.as_mut().and_then(|w| w.first.as_mut()) {
            first.demand = demand.clone();
        }
    }

    pub(super) fn indexed(&self) -> bool {
        self.window.is_some() || self.search.is_some()
    }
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
pub(super) fn view(
    plan: &ExecutablePlan,
    view: ViewId,
    caller: &[Literal],
    count: Option<u32>,
) -> Option<Named> {
    let view = plan.views.get(&view)?;
    // A field kept for each session is joined to a row after the load, by
    // the row's identifier, so such a relation is loaded whole.
    let window = sorted_window_for(plan, view.query, caller)
        .filter(|window| local_fields(plan, window.relation))
        .map(|mut window| {
            // A client cursor needs the rows through the anchor. A first
            // page can stop at its count when the index supplies the order.
            if window.sorted && window.rows.is_none() {
                window.rows = count;
            }
            window
        });
    let query = plan.queries.get(&view.query)?;
    let search = commonfabric_core_exec::eval::postings::Site::windowed(plan, query)
        .filter(|site| local_fields(plan, site.relation))
        .map(|site| (view.query, site.relation));
    view.template.is_none().then(|| Named {
        seeks: Default::default(),
        relations: collections(plan, view.inputs.iter().cloned()),
        window,
        search,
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
    let mut mandatory = arguments.iter().copied().collect::<BTreeSet<_>>();
    include_type_targets(plan, parameters, &mut mandatory)?;
    for query in &effects.reads.queries {
        mandatory.extend(collections(
            plan,
            plan.queries.get(query)?.inputs.iter().cloned(),
        ));
    }
    let mut seeks = commonfabric_core_exec::eval::indexed::handler_seeks(plan, handler)?;
    seeks.retain(|(r, _)| {
        !mandatory.contains(r)
            && local_fields(plan, *r)
            && plan.relations[r].scope == Scope::PerSpace
            && commonfabric_core_exec::eval::indexed::plain_columns(plan, &plan.relations[r])
    });
    relations.extend(mandatory);
    Some(Named {
        seeks,
        appends: effects.creates.difference(&relations).copied().collect(),
        relations,
        window: None,
        search: None,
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
        (scope == def.scope_name()).then_some((root, number, relation, def))
    })
}

/// What a projection loads for a request: the relations it scans, and the
/// relation it reads the start of an index of.
pub(super) struct Loaded {
    pub seeks: BTreeSet<(RelationId, SearchIndexId)>,
    pub scanned: BTreeSet<RelationId>,
    pub window: Option<SortedWindow>,
    pub search: Option<(QueryId, RelationId)>,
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
        mut seeks,
        mut relations,
        window,
        search,
        appends,
    } = named;
    if let Some((_, r)) = search {
        relations.remove(&r);
    }
    if let Some(window) = &window {
        relations.remove(&window.relation);
    }
    for (r, _) in &seeks {
        relations.remove(r);
    }
    let scanned = scanned(plan, lock, relations)?;
    seeks.retain(|(r, _)| !scanned.contains(r));
    Some(Loaded {
        seeks,
        search: search.filter(|(_, r)| !scanned.contains(r)),
        window: window.filter(|window| !scanned.contains(&window.relation)),
        appends: appends.difference(&scanned).copied().collect(),
        scanned,
    })
}

/// The same two alternatives as the projection's row check. A grant
/// supplies its own clearance and ceiling, never one half of either test.
pub(super) struct Viewer<'a> {
    pub store: &'a LabelStore,
    pub clearance: &'a Clearance,
    pub has_read_grant: bool,
    pub grant: Option<Clearance>,
    pub admits: &'a dyn Fn(&Label) -> bool,
    pub delegated: &'a dyn Fn(&Label) -> bool,
}

impl Viewer<'_> {
    /// A read bound applies to every stored label before evaluation.
    /// Check headers only when a class in the dictionary could refuse
    /// the projection, even on a row outside the requested range.
    pub(super) fn admits_projection_class(&self, id: u32) -> bool {
        if self.has_read_grant {
            self.allows(id)
        } else {
            admits_class(id, resolved_class(self.store, id), self.admits)
        }
    }

    pub(super) fn projection_admitted(
        &self,
        snapshot: &Snapshot<'_>,
        key: RelationKey,
        owner: &[u8; 32],
    ) -> commonfabric_core_store::binding::Result<bool> {
        let allowed = (0..)
            .map_while(|id| {
                self.store
                    .class_shape(id)
                    .map(|_| self.admits_projection_class(id))
            })
            .collect::<Vec<_>>();
        if allowed.iter().all(|&ok| ok) {
            return Ok(true);
        }
        snapshot.projection_admitted(key, owner, |id| allowed.get(id as usize) == Some(&true))
    }

    pub(super) fn withheld_membership(
        &self,
        snapshot: &Snapshot<'_>,
        key: RelationKey,
        owner: &[u8; 32],
        time: i64,
    ) -> commonfabric_core_store::binding::Result<Option<u32>> {
        use commonfabric_core_store::schema::Index;
        Ok(snapshot
            .projection_classes(key, Index::Owner, time, owner)?
            .into_iter()
            .find(|&class| !self.allows(class)))
    }

    fn allows(&self, id: u32) -> bool {
        let shape = resolved_class(self.store, id);
        admits_class(id, shape, |label| {
            let Some(shape) = shape else { return false };
            (self.admits)(label)
                && (self.clearance.allows(shape)
                    || self.grant.as_ref().is_some_and(|c| c.allows(shape))
                        && (self.delegated)(label))
        })
    }
}

/// A strict query cannot silently omit a withheld contributor (LABEL-39).
/// The ordinary evaluator decides ambiguous cases. No seek, including a
/// NaN probe, runs in a class outside the viewer's authority.
pub(super) fn window_rows(
    snapshot: &Snapshot<'_>,
    viewer: &Viewer<'_>,
    key: RelationKey,
    window: &SortedWindow,
    time: i64,
    owner: &[u8; 32],
    prefix: &[Option<Value>],
) -> commonfabric_core_store::binding::Result<Option<Vec<Row>>> {
    window.seek(snapshot, key, owner, time, prefix, |class| {
        viewer.allows(class)
    })
}

/// Resolves the same singleton and default as the evaluator. A missing
/// value, an expired binding or withheld provenance requires ordinary evaluation.
pub(super) fn prefix(
    window: &SortedWindow,
    policy: &super::BrowserPolicy,
    rows: &[super::ConfirmedRow],
    viewer: &Viewer<'_>,
) -> Option<Vec<Option<Value>>> {
    let value = match &window.equality {
        None => return Some(vec![]),
        Some((_, Bound::Value(v))) => v,
        Some((_, Bound::Input(input))) => {
            let addr = policy.inputs.get(input)?;
            let row = &rows.iter().find(|r| r.relation == addr.relation)?.row;
            if row.expiry.is_some_and(|end| end < policy.time as i64)
                || !viewer.allows(row.labels.existence)
                || !viewer.allows(
                    *row.field_labels
                        .get(&addr.field.0)
                        .unwrap_or(&row.labels.derived),
                )
            {
                return None;
            }
            row.fields.get(&addr.field.0)?
        }
    };
    Some(vec![Some(value.clone())])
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
            admits_class(id, resolved_class(store, id), |label| {
                peer.verified.admits_label(label)
            })
        })
}

/// A class with unbound expiry slots has no label for projection admission.
pub(super) fn resolved_class(store: &LabelStore, id: u32) -> Option<&FactoredLabel> {
    store.dictionary().resolve(store.label(id)?).ok()
}

fn admits_class(
    id: u32,
    shape: Option<&FactoredLabel>,
    admits: impl FnOnce(&Label) -> bool,
) -> bool {
    let Some(shape) = shape else { return false };
    let label = Label {
        confidentiality: shape.confidentiality().to_vec(),
        integrity: shape.integrity().to_vec(),
    };
    shape.exchange_units().is_empty() && (id != 0 || label == Label::default()) && admits(&label)
}
