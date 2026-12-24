//! The stored relations of an instance that one request reads.
//!
//! A projection loads the rows of the relations a request names and of the
//! relations every evaluation needs, and scans no other relation. A request
//! names relations through the plan's verified summaries: a view through its
//! inputs, an event through its handler's effects, and a rule through its
//! trigger query. Where a request cannot be bounded this way, the functions here
//! return `None` and the projection loads every relation.
//!
//! A view that is a window over a sort of a relation, with an index declared
//! for the sort, names the relation and reads only the rows at the start of
//! the index (STORE-38).

#[cfg(test)]
mod tests;

use std::collections::{BTreeMap, BTreeSet};

use commonfabric_core_compiler::PlanLock;
use commonfabric_core_exec::{
    eval::indexed::{
        Bound, HandlerReads, SortedWindow, handler_reads, plain_columns, sorted_window_for,
    },
    issues::markers,
};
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

/// The relations a request names and the indexes that can supply them.
#[derive(Clone)]
pub(crate) struct Named {
    pub(crate) posting_query: Option<QueryId>,
    seeks: BTreeSet<(RelationId, SearchIndexId)>,
    /// The relations that an event reads only one row at a time, by a reference
    /// or by an index of `seeks`. Absent for a request that is not an event.
    keyed: Option<BTreeSet<RelationId>>,
    relations: BTreeSet<RelationId>,
    windows: BTreeMap<RelationId, SortedWindow>,
    search: Option<(QueryId, RelationId)>,
    /// The relations an event appends to. It creates rows in them and has no
    /// other effect on them, where a move counts as a removal.
    appends: BTreeSet<RelationId>,
    /// Whether the request evaluates a view. Any call in it reads its marker.
    evaluates: bool,
}

impl Named {
    /// A request for the rows of `relations`. The rows that hold the plan's
    /// inputs are loaded for every request.
    pub(crate) fn rows(relations: BTreeSet<RelationId>) -> Self {
        Self {
            posting_query: None,
            seeks: Default::default(),
            keyed: None,
            relations,
            windows: Default::default(),
            search: None,
            appends: Default::default(),
            evaluates: false,
        }
    }

    pub(crate) fn window_relations(&self) -> impl Iterator<Item = RelationId> + '_ {
        self.windows.keys().copied()
    }

    /// Each collection needs its own bounded order. A second use of a
    /// collection removes its window in `view`. Scalar bindings are loaded
    /// separately, before the viewer's equality keys are resolved.
    pub(crate) fn independent_windows(&self) -> bool {
        self.relations.iter().all(|r| {
            self.windows.get(r).is_some_and(|window| {
                window.sorted && window.rows.is_some() && window.first.is_none()
            })
        })
    }

    pub(crate) fn demand(
        &mut self,
        demand: &commonfabric_core_exec::eval::indexed::groups::Demand,
    ) {
        for first in self.windows.values_mut().filter_map(|w| w.first.as_mut()) {
            first.demand = demand.clone();
        }
    }

    /// The reference load for a scan that exhausts the evaluator budget.
    /// Keep only the verified index operations and include every relation.
    pub(crate) fn window_reference(&self, plan: &ExecutablePlan) -> Option<Self> {
        (!self.windows.is_empty()).then(|| Self {
            relations: plan.relations.keys().copied().collect(),
            windows: self.windows.clone(),
            posting_query: None,
            seeks: Default::default(),
            keyed: None,
            search: None,
            appends: Default::default(),
            evaluates: self.evaluates,
        })
    }

    /// The same rows without the pages of a view, whose rows are checked against
    /// a session.
    pub(crate) fn without_session(mut self) -> Self {
        self.relations.extend(self.windows.keys());
        self.relations
            .extend(self.search.map(|(_, relation)| relation));
        Self {
            posting_query: None,
            windows: Default::default(),
            search: None,
            ..self
        }
    }

    pub(crate) fn searching(&self) -> bool {
        self.search.is_some()
    }

    pub(crate) fn indexed(&self) -> bool {
        !self.windows.is_empty() || self.search.is_some() || self.posting_query.is_some()
    }
}

/// The live space and the session of an event that reads the current rows. A
/// branch and a queued request read rows that a handler's effects do not name.
pub(crate) fn direct<L, P>(
    live: Option<L>,
    peer: Option<P>,
    branch: bool,
    queued: bool,
) -> Option<(L, P)> {
    live.zip(peer).filter(|_| !branch && !queued)
}

/// A grant can supply a second clearance at the row check.
pub(crate) fn bounded(granted: bool, admits: impl FnOnce() -> bool) -> bool {
    !granted && admits()
}

pub(crate) fn local_fields(plan: &ExecutablePlan, relation: RelationId) -> bool {
    plan.interface
        .field_scopes
        .keys()
        .all(|field| field.relation != relation)
}

/// A typed Members binding reads its own interface index. Indirect fields
/// and other bindings can reach arbitrary rows. Follow view references so
/// an unrelated list does not disable a local index.
fn sources<'a>(
    plan: &'a ExecutablePlan,
    inputs: impl IntoIterator<Item = &'a ViewInput>,
) -> Option<BTreeSet<RelationId>> {
    let mut pending = inputs.into_iter().collect::<Vec<_>>();
    let mut seen = BTreeSet::new();
    while let Some(input) = pending.pop() {
        if !seen.insert(input) {
            continue;
        }
        match input {
            ViewInput::Members {
                collection: CollectionSource::Binding { input },
                ..
            } if matches!(
                plan.types[plan.inputs.get(input)?.ty.0 as usize],
                TypeDef::Reference {
                    kind: RefKind::Members { .. }
                }
            ) => {}
            ViewInput::Members {
                collection: CollectionSource::Binding { .. } | CollectionSource::Field { .. },
                ..
            } => return None,
            ViewInput::Members {
                collection: CollectionSource::Query { query },
                ..
            } => pending.extend(&plan.queries.get(query)?.inputs),
            ViewInput::View { view } => {
                let def = plan.views.get(view)?;
                pending.extend(&def.inputs);
                pending.extend(&plan.queries.get(&def.query)?.inputs);
            }
            _ => {}
        }
    }
    Some(collections(plan, seen.into_iter().cloned()))
}

/// Direct reads bind both principal and session key to the viewer. The
/// connection ID, controls, room snapshot and external authorities are
/// private to each connection and must not contribute to a shared image.
pub(crate) fn session_independent(plan: &ExecutablePlan) -> bool {
    plan.interface.requires.is_empty()
        && plan.sub_plans.is_empty()
        && !plan.inputs.values().any(|i| i.wish.is_some())
        && !plan
            .relations
            .values()
            .any(|r| r.scope == Scope::PerSession)
        && !plan
            .interface
            .field_scopes
            .values()
            .any(|s| *s == Scope::PerSession)
        && !plan.queries.values().any(|q| q.reads_presence())
}

/// Collects every possible list and conditional arm before evaluating the
/// selectors. A static child receives only the captured host collections
/// and references. Its own view numbers belong to a separate namespace.
pub(crate) fn mounted(
    plan: &ExecutablePlan,
    root: ViewId,
    resolve_relations: bool,
) -> Option<(BTreeSet<ViewId>, BTreeSet<RelationId>)> {
    inspect(plan, root, resolve_relations, &mut BrowserInputs::default())
}

/// Whether a page of `view` reads the call of `rule`: in its own query, or in
/// that of a list that its template holds.
pub fn reads_call(plan: &ExecutablePlan, view: ViewId, rule: RuleId) -> bool {
    let lists = mounted(plan, view, false);
    lists
        .into_iter()
        .flat_map(|(views, _)| views)
        .chain([view])
        .filter_map(|id| plan.views.get(&id))
        .any(|view| plan.queries[&view.query].issues(plan, rule))
}

/// Browser state that a collection window alone cannot supply.
#[derive(Default)]
pub(super) struct BrowserInputs {
    pub provider: bool,
    pub predicts: bool,
}

fn inspect(
    plan: &ExecutablePlan,
    root: ViewId,
    resolve_relations: bool,
    inputs: &mut BrowserInputs,
) -> Option<(BTreeSet<ViewId>, BTreeSet<RelationId>)> {
    let mut views = BTreeSet::new();
    let mut relations = BTreeSet::new();
    let mut pending = plan
        .views
        .get(&root)?
        .template
        .into_iter()
        .collect::<Vec<_>>();
    let mut seen = BTreeSet::new();
    while let Some(id) = pending.pop() {
        if !seen.insert(id) {
            continue;
        }
        let template = plan.templates.get(&id)?;
        // The root template itself uses the subscription window. Only an
        // independent list or capture can require another read of that view.
        if template.view != root {
            views.insert(template.view);
        }
        let mut nodes = vec![&template.root];
        while let Some(node) = nodes.pop() {
            if let TemplateNode::Element { events, .. }
            | TemplateNode::Component { events, .. }
            | TemplateNode::Guest { events, .. } = node
            {
                inputs.predicts |= events
                    .values()
                    .any(|event| matches!(event.prediction, Prediction::Predict { .. }));
            }
            match node {
                TemplateNode::Fragment { children }
                | TemplateNode::Element { children, .. }
                | TemplateNode::Component { children, .. } => nodes.extend(children),
                TemplateNode::List { view, item, .. } => {
                    views.insert(*view);
                    pending.push(*item);
                }
                TemplateNode::Region { arms, default, .. } => {
                    pending.extend(arms.values());
                    pending.extend(default);
                }
                TemplateNode::Application { sub_plan, bindings } => {
                    let site = plan.sub_plans.get(sub_plan)?;
                    if resolve_relations
                        && (plan.interface.ref_sites.contains_key(sub_plan)
                            || !matches!(site.target, SubPlanTarget::Plan { .. }))
                    {
                        return None;
                    }
                    let mut captures = site
                        .bindings
                        .values()
                        .chain(bindings.values())
                        .collect::<Vec<_>>();
                    while let Some(binding) = captures.pop() {
                        match binding {
                            Binding::Collection { relation } => {
                                relations.insert(*relation);
                            }
                            Binding::Output { view, .. } => {
                                views.insert(*view);
                            }
                            // A computed capture can consult state outside
                            // the containing view's input summary.
                            Binding::Compute { .. } if resolve_relations => return None,
                            Binding::Compute { .. } => {}
                            Binding::Query { query, captured } => {
                                if resolve_relations {
                                    relations
                                        .extend(sources(plan, &plan.queries.get(query)?.inputs)?);
                                }
                                captures.extend(captured.values());
                            }
                            Binding::Verb { state, .. } => captures.extend(state.values()),
                            Binding::Input { .. } if !resolve_relations => {}
                            Binding::Input { input } => include_type_targets(
                                plan,
                                vec![plan.inputs.get(input)?.ty],
                                &mut relations,
                            )?,
                            Binding::Column { .. }
                            | Binding::FieldRef { .. }
                            | Binding::Constant { .. } => {}
                        }
                    }
                    if resolve_relations {
                        include_type_targets(
                            plan,
                            vec![plan.views.get(&template.view)?.row_type],
                            &mut relations,
                        )?;
                    }
                }
                TemplateNode::MemberView { .. } if resolve_relations => return None,
                TemplateNode::MemberView { .. }
                | TemplateNode::Guest { .. }
                | TemplateNode::Text { .. }
                | TemplateNode::Hole { .. } => {}
            }
        }
    }
    Some((views, relations))
}

/// A final JSX projection with no additional sources, inputs or
/// filtering has the same row dependencies as a unary map. Ask the core
/// to prove the lookup on that shape once at installation. The evaluator
/// always receives the original verified plan. The function that supplies
/// shared values may read nothing stored: it would find only the loaded rows.
pub(crate) fn projected_windows(plan: &ExecutablePlan) -> BTreeMap<QueryId, SortedWindow> {
    let mut shape = None;
    let mut windows = BTreeMap::new();
    for (&id, query) in &plan.queries {
        let Some(last) = query.nodes.last() else {
            continue;
        };
        let Operator::Project {
            from,
            sources,
            arguments,
            function,
            filter: false,
            first: false,
        } = &last.operator
        else {
            continue;
        };
        let (fixed, _) = QueryArgument::split_shared(arguments);
        if !sources.is_empty()
            || !fixed.is_empty()
            || !matches!(
                query.nodes.get(from.node.0 as usize).map(|n| &n.operator),
                Some(Operator::Window { .. })
            )
        {
            continue;
        }
        let lookup = shape.get_or_insert_with(|| plan.clone());
        lookup
            .queries
            .get_mut(&id)
            .unwrap()
            .nodes
            .last_mut()
            .unwrap()
            .operator = Operator::Map {
            from: from.clone(),
            function: *function,
            sub_key: None,
        };
        if let Some(window) = sorted_window_for(lookup, id, &[])
            && QueryArgument::shared_function(arguments)
                .is_none_or(|shared| plan.reads_nothing(shared))
        {
            windows.insert(id, window);
        }
    }
    windows
}

/// A viewer's flags can be joined after selection when the index orders
/// and filters entirely on shared fields. Grouped lookups use two indexes.
fn shared_order(plan: &ExecutablePlan, window: &SortedWindow) -> bool {
    if local_fields(plan, window.relation) {
        return true;
    }
    let commonfabric_core_store::schema::Index::Declared(id) = window.index else {
        return false;
    };
    let Some(IndexDef::Ordered { keys }) = plan.relations[&window.relation]
        .indexes
        .get(&SearchIndexId(id))
    else {
        return false;
    };
    window.first.is_none() && keys.iter().all(|key| {
        !matches!(key.column, OrderColumn::Field { field } if plan.interface.field_scopes.contains_key(&FieldUse { relation: window.relation, field }))
    })
}

/// Only a sole use can replace a whole collection with a page. The
/// subscriber's count applies to the root, never to a nested list.
pub(crate) fn view(
    plan: &ExecutablePlan,
    root: ViewId,
    caller: &[Literal],
    count: Option<u32>,
    projected: &BTreeMap<QueryId, SortedWindow>,
) -> Option<Named> {
    Some(browser_view(plan, root, caller, count, projected)?.0)
}

/// Resolves the browser's input requirements during the same walk that
/// identifies shared collections and their usable windows.
pub(super) fn browser_view(
    plan: &ExecutablePlan,
    root: ViewId,
    caller: &[Literal],
    count: Option<u32>,
    projected: &BTreeMap<QueryId, SortedWindow>,
) -> Option<(Named, BrowserInputs)> {
    let mut browser = BrowserInputs::default();
    let (views, mut relations) = inspect(plan, root, true, &mut browser)?;
    let mut shared = BTreeSet::new();
    let mut windows = BTreeMap::new();
    let mut search = None;
    let mut posting_query = None;
    // Visit the subscription separately. If a list mounts the same view,
    // the shared relation must cover both windows.
    for id in std::iter::once(root).chain(views) {
        let view = plan.views.get(&id)?;
        let query = plan.queries.get(&view.query)?;
        // An array field and a scalar both name a binding. Only an
        // input operator needs a provider to turn that field into rows.
        browser.provider |= query
            .nodes
            .iter()
            .any(|n| matches!(n.operator, Operator::Input { .. }));
        // An item template can bind the response without naming its stored
        // relation. Keep that row available to the same join as a full load.
        relations.extend(super::window::response_relations(plan, id));
        let inputs = view.inputs.iter().chain(&query.inputs);
        for relation in sources(plan, inputs)? {
            if !relations.insert(relation) {
                shared.insert(relation);
            }
        }
        let arguments = if id == root { caller } else { &[] };
        if let Some(mut window) = sorted_window_for(plan, view.query, arguments)
            .or_else(|| projected.get(&view.query).cloned())
            // A matching index owned by another query does not turn a scan
            // into a paged read. Keep its full evaluator work and limits.
            && (window.rows.is_some()
                || window.first.is_some()
                || plan.interface.index_reads.contains_key(&view.query))
            && shared_order(plan, &window)
            && !plan.relations[&window.relation].allow_skip
        {
            if id == root && window.sorted && window.rows.is_none() {
                window.rows = count;
            }
            windows.insert(window.relation, window);
        }
        if id == root
            && view.template.is_none()
            && commonfabric_core_exec::eval::postings::Site::new(plan, query, 0).is_some()
        {
            posting_query = Some(view.query);
        }
        if (id == root || search.is_none() && query.parameters.is_empty())
            && let Some(site) = commonfabric_core_exec::eval::postings::Site::windowed(plan, query)
            && local_fields(plan, site.relation)
            && !plan.relations[&site.relation].allow_skip
        {
            search = Some((view.query, site.relation));
        }
    }
    windows.retain(|r, _| !shared.contains(r));
    let named = Named {
        seeks: Default::default(),
        keyed: None,
        relations,
        windows,
        posting_query,
        search: search.filter(|(_, r)| !shared.contains(r)),
        appends: BTreeSet::new(),
        evaluates: true,
    };
    Some((named, browser))
}

/// Only a bounded, locally stored window can supply keys for prediction.
pub(crate) fn prediction_windows(plan: &ExecutablePlan, root: ViewId) -> BTreeSet<RelationId> {
    view(plan, root, &[], None, &projected_windows(plan))
        .map(|named| {
            named
                .window_relations()
                .filter(|&r| local_fields(plan, r))
                .collect()
        })
        .unwrap_or_default()
}

/// The relations an event of `handler` names: those of its effect summary,
/// and those of the rows its argument and state inputs can reference. A
/// handler that sends an event or creates an instance is not bounded.
pub(crate) fn handler(
    plan: &ExecutablePlan,
    handler: HandlerId,
    arguments: PlanSet<RelationId>,
) -> Option<Named> {
    let reviewed = plan.interface.reviewed_writers.contains(&handler);
    let displayed = reviewed
        || plan.interface.trusted_actions.contains_key(&handler)
        || plan.field_actions(handler).next().is_some();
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
    relations.extend(arguments);
    include_type_targets(plan, parameters, &mut relations)?;
    let mut mandatory = BTreeSet::new();
    let mut functions = vec![handler.function];
    for query in &effects.reads.queries {
        let query = plan.queries.get(query)?;
        mandatory.extend(sources(plan, &query.inputs)?);
        functions.extend(query.dependencies(plan).functions);
    }
    mandatory.extend(markers(plan, functions)?);
    // A relation used solely by the review can use the mounted view's
    // index. Keep the complete relation for every independent writer use.
    let mut windows = BTreeMap::new();
    if reviewed {
        // A handler can be reached through several different template roots.
        // Only a single root proves which index window covers the review.
        if !plan.interface.presentations.is_empty() {
            return None;
        }
        let root = crate::http::root_view(plan)?;
        let display = view(plan, root, &[], None, &projected_windows(plan))?;
        windows = display.windows;
        windows.retain(|r, w| {
            w.first.is_none()
                && w.rows.is_some()
                && !mandatory.contains(r)
                && !relations.contains(r)
                && !effects.creates.contains(r)
        });
        mandatory.extend(display.relations);
    }
    let HandlerReads { mut seeks, scanned } = handler_reads(plan, handler)?;
    let mut keyed = BTreeSet::new();
    relations.retain(|&r| {
        let whole = mandatory.contains(&r) || scanned.contains(&r) || !reads_by_key(plan, r);
        // The check of what the page displayed can read every row that the event
        // refers to.
        let whole = whole
            || displayed
                && !(seeks.iter().any(|&(id, _)| id == r)
                    && plain_columns(plan, &plan.relations[&r]));
        if !whole {
            keyed.insert(r);
        }
        whole
    });
    seeks.retain(|(r, _)| keyed.contains(r));
    relations.extend(mandatory);
    let mut appends = effects.creates.clone();
    appends.retain(|r| !relations.contains(r));
    Some(Named {
        posting_query: None,
        seeks,
        keyed: Some(keyed),
        appends: appends.into_iter().collect(),
        relations,
        windows,
        search: None,
        evaluates: reviewed,
    })
}

/// Whether an event can read a row of `relation` by itself. Other rows need
/// what the projection of the whole relation adds to them.
fn reads_by_key(plan: &ExecutablePlan, relation: RelationId) -> bool {
    let Some(def) = plan.relations.get(&relation) else {
        return false;
    };
    def.scope == Scope::PerSpace
        && matches!(def.source, RelationSource::Stored)
        && !def.allow_skip
        && !plan.rules.contains_key(&RuleId(relation.0))
        && local_fields(plan, relation)
        && super::demand::carries_instances(plan, def) == Some(false)
        && def.fields.values().all(|field| {
            field.ty.requires_integrity.is_none()
                && field.nested_path.is_none()
                && field.storage != StorageClass::CollaborativeText
                && !matches!(
                    plan.types[field.ty.ty.0 as usize],
                    TypeDef::Reference {
                        kind: RefKind::PatternRef { .. }
                    }
                )
        })
}

/// The relations that a query reads, with the markers of the calls that it
/// reaches.
fn query(plan: &ExecutablePlan, id: QueryId) -> Option<BTreeSet<RelationId>> {
    let query = plan.queries.get(&id)?;
    let mut relations = sources(plan, &query.inputs)?;
    relations.extend(markers(plan, query.dependencies(plan).functions)?);
    Some(relations)
}

/// The relations that the trigger query of `rule` reads, with the markers of
/// the calls that it reaches. One of them is the marker relation of `rule`.
pub(crate) fn rule(plan: &ExecutablePlan, rule: RuleId) -> Option<Named> {
    Some(scans(query(plan, plan.rules.get(&rule)?.query)?))
}

/// The relations that the exported `views` and their queries read, with the
/// markers of the calls that the queries reach. Nothing renders these views,
/// so no template can reach another call.
pub(crate) fn exports(plan: &ExecutablePlan, views: &[ViewId]) -> Option<Named> {
    let mut relations = BTreeSet::new();
    for view in views {
        let view = plan.views.get(view)?;
        relations.extend(sources(plan, &view.inputs)?);
        relations.extend(query(plan, view.query)?);
    }
    Some(scans(relations))
}

/// A request that reads all rows of `relations`.
fn scans(relations: BTreeSet<RelationId>) -> Named {
    Named {
        posting_query: None,
        seeks: BTreeSet::new(),
        keyed: None,
        relations,
        windows: BTreeMap::new(),
        search: None,
        appends: BTreeSet::new(),
        evaluates: false,
    }
}

/// The relations whose one row for each scope holds the plan's inputs, as the
/// lock names them: the root each is named under, and its number in the lock.
pub(crate) fn singletons<'a>(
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

/// A value and its writable input must belong to the same singleton.
/// A forwarded field refers to its parent's column instead.
pub(crate) fn singleton_inputs(
    plan: &ExecutablePlan,
    lock: &PlanLock,
    root: &str,
    name: &str,
    def: &RelationDef,
    field: FieldId,
) -> Option<(InputId, Option<InputId>)> {
    let slot = |prefix| {
        lock.exports
            .active
            .get(&format!("{prefix}:{root}.{name}"))
            .copied()
            .map(InputId)
    };
    let input = slot("input")?;
    plan.inputs.get(&input)?;
    let writable = slot("state");
    if let Some(id) = writable {
        let state = plan.inputs.get(&id)?;
        if !matches!(plan.types[state.ty.0 as usize], TypeDef::Reference {
            kind: RefKind::Writable { row_type, field: f }
        } if row_type == def.row_type && f == field)
        {
            return None;
        }
    }
    Some((input, writable))
}

pub(super) fn session_inputs(
    plan: &ExecutablePlan,
    lock: &PlanLock,
    inputs: &mut BTreeMap<InputId, FieldUse>,
) -> super::HostResult<()> {
    for (root, number, relation, def) in singletons(plan, lock) {
        if def.scope != Scope::PerSession {
            continue;
        }
        let fields = lock
            .fields
            .get(&number)
            .ok_or("Missing child session fields")?;
        for (name, &id) in &fields.active {
            let field = FieldId(id);
            let Some((input, writable)) = singleton_inputs(plan, lock, root, name, def, field)
            else {
                continue;
            };
            let binding = FieldUse { relation, field };
            for id in std::iter::once(input).chain(writable) {
                // Keep explicit bindings, but let an unbound wish resolve
                // against its root instead of an empty session column.
                if id == input && plan.inputs[&input].wish.is_some() {
                    continue;
                }
                if inputs
                    .insert(id, binding.clone())
                    .is_some_and(|old| old != binding)
                {
                    return Err("Ambiguous child session binding".into());
                }
            }
        }
    }
    Ok(())
}

/// What a projection loads for a request: the relations it scans, those whose
/// rows an event asks for one at a time, and the relation it reads the start of
/// an index of.
pub(crate) struct Loaded {
    pub seeks: BTreeSet<(RelationId, SearchIndexId)>,
    pub keyed: BTreeSet<RelationId>,
    pub scanned: BTreeSet<RelationId>,
    pub windows: BTreeMap<RelationId, SortedWindow>,
    pub search: Option<(QueryId, RelationId)>,
    pub appends: BTreeSet<RelationId>,
}

impl Loaded {
    /// Scans the relations whose rows an event would ask for one at a time.
    pub(crate) fn scan_keyed(&mut self) {
        self.appends.retain(|r| !self.keyed.contains(r));
        self.scanned.append(&mut self.keyed);
        self.seeks.clear();
    }

    pub(crate) fn scan(&self, relation: RelationId, borrowed: bool) -> bool {
        borrowed || self.scanned.contains(&relation)
    }
}

/// The relations to scan for a request that names `named`: those, the input
/// singletons, the inputs of every demand rule's query, the sources of a relation
/// that is not stored, and the relations their rows can reference. A
/// relation the request reads as a window of an index is scanned only where
/// one of those needs it too. Returns `None` where the plan does not bound
/// them.
pub(crate) fn loaded(
    plan: &ExecutablePlan,
    lock: Option<&[u8]>,
    named: Named,
    inputs: Option<&[[u32; 3]]>,
) -> Option<Loaded> {
    let Named {
        posting_query: _,
        mut seeks,
        keyed,
        mut relations,
        mut windows,
        search,
        appends,
        evaluates,
    } = named;
    if let Some((_, r)) = search {
        relations.remove(&r);
    }
    for window in windows.values() {
        relations.remove(&window.relation);
    }
    // Configured roots use an explicit binding table and own every author
    // partition. Owner-scoped event and posting indexes cannot cover them.
    if let Some(inputs) = inputs {
        // An installation also carries its providers' singleton bindings.
        // Their relation numbers belong to those providers' plans.
        relations.extend(
            inputs
                .iter()
                .filter(|[input, _, _]| plan.inputs.contains_key(&InputId(*input)))
                .map(|[_, r, _]| RelationId(*r)),
        );
        relations.extend(keyed.iter().flatten());
        relations.extend(&appends);
        relations.extend(search.map(|(_, r)| r));
    }
    let is_event = keyed.is_some();
    let mut keyed = keyed.unwrap_or_default();
    let referenced = is_event.then_some(&mut keyed);
    let scanned = scanned(
        plan,
        lock,
        relations,
        inputs.is_some(),
        evaluates,
        referenced,
    )?;
    keyed.retain(|r| !scanned.contains(r));
    seeks.retain(|(r, _)| !scanned.contains(r));
    windows.retain(|r, _| !scanned.contains(r));
    Some(Loaded {
        seeks,
        keyed,
        search: search.filter(|(_, r)| !scanned.contains(r)),
        windows,
        appends: appends.difference(&scanned).copied().collect(),
        scanned,
    })
}

/// The same two alternatives as the projection's row check. A grant
/// supplies its own clearance and ceiling, never one half of either test.
pub(crate) struct Viewer<'a> {
    pub store: &'a LabelStore,
    pub clearance: &'a Clearance,
    pub has_read_grant: bool,
    pub grant: Option<Clearance>,
    pub admits: &'a dyn Fn(&Label) -> bool,
    pub delegated: &'a dyn Fn(&Label) -> bool,
}

impl Viewer<'_> {
    /// A read bound applies to every stored label before evaluation.
    /// Admission includes labels on rows outside the requested range.
    pub(crate) fn admits_projection_class(&self, id: u32) -> bool {
        if self.has_read_grant {
            self.allows(id)
        } else {
            admits_class(id, resolved_class(self.store, id), self.admits)
        }
    }

    pub(crate) fn projection_admitted(
        &self,
        snapshot: &Snapshot<'_>,
        key: RelationKey,
        owner: &[u8; 32],
    ) -> commonfabric_core_store::binding::Result<bool> {
        snapshot.projection_admitted(key, owner, |id| self.admits_projection_class(id))
    }

    pub(crate) fn withheld_membership(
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
pub(crate) fn window_rows(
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

/// Only physical candidates are shared. Each projection still applies its
/// own dictionary, clearance, session columns and release checks. Keeping
/// one bounded page also bounds retention across abandoned subscriptions.
pub(crate) struct SharedPage {
    key: RelationKey,
    index: commonfabric_core_store::schema::Index,
    count: u32,
    generation: u64,
    batch: u64,
    rows: Vec<Row>,
}

impl SharedPage {
    pub(crate) fn current(&self, generation: u64, batch: u64) -> Option<(RelationKey, &[Row])> {
        ((self.generation, self.batch) == (generation, batch)).then_some((self.key, &self.rows))
    }

    pub(crate) fn advance(
        slot: &mut Option<Self>,
        report: &commonfabric_core_store::sequencer::BatchReport,
    ) {
        let Some(page) = slot else { return };
        if page.generation != report.durable.generation
            || page.batch.checked_add(1) != Some(report.durable.batch)
            || report.changed.iter().any(|(key, _)| *key == page.key)
        {
            *slot = None;
        } else {
            page.batch = report.durable.batch;
        }
    }
}

/// Retain one bounded public page per space. The generation and batch
/// check also applies after an installation or role change.
#[derive(Default)]
pub(crate) struct Pages {
    pub page: std::sync::Mutex<Option<SharedPage>>,
    pub last_view: std::sync::Mutex<std::sync::Weak<commonfabric_core_exec::client::views::Image>>,
}

impl Pages {
    pub(crate) fn advance(&self, report: &commonfabric_core_store::sequencer::BatchReport) {
        SharedPage::advance(&mut self.page.lock().expect("index page"), report);
    }

    pub(crate) fn public_page(
        &self,
        snapshot: &Snapshot<'_>,
        key: RelationKey,
        window: &SortedWindow,
        time: i64,
        prefix: &[Option<Value>],
    ) -> commonfabric_core_store::binding::Result<Option<Vec<Row>>> {
        if !prefix.is_empty()
            || window.first.is_some()
            || !window.sorted
            || window.rows.is_none_or(|n| n > 4096)
        {
            return configured_window(snapshot, key, window, time, prefix);
        }
        let count = window.rows.unwrap();
        let head = snapshot.image_positions()?;
        let mut page = self.page.lock().expect("index page");
        if !check_loads()
            && let Some(old) = page.as_ref()
            && (old.key, old.index, old.count, old.generation, old.batch)
                == (key, window.index, count, head.generation, head.batch)
            && snapshot
                .next_expiry(key, i64::MIN)?
                .is_none_or(|t| t >= time)
        {
            return Ok(Some(old.rows.clone()));
        }
        let rows = configured_window(snapshot, key, window, time, prefix)?;
        *page = rows.as_ref().map(|rows| SharedPage {
            key,
            index: window.index,
            count,
            generation: head.generation,
            batch: head.batch,
            rows: rows.clone(),
        });
        Ok(rows)
    }
}

/// Configured collections span authors. Only the public class can use a
/// single unscoped index page without merging label observations.
pub(crate) fn configured_window(
    snapshot: &Snapshot<'_>,
    key: RelationKey,
    window: &SortedWindow,
    time: i64,
    prefix: &[Option<Value>],
) -> commonfabric_core_store::binding::Result<Option<Vec<Row>>> {
    use commonfabric_core_store::binding::Window;
    let Some(limit) = window.rows else {
        return Ok(None);
    };
    if window.first.is_some()
        || !window.sorted
        || snapshot.live_classes(key, window.index, time)? != [0]
        || snapshot
            .next_expiry(key, i64::MIN)?
            .is_some_and(|end| end < time)
    {
        return Ok(None);
    }
    let page = |prefix: &[Option<Value>], limit| {
        snapshot.window(
            key,
            Window {
                index: window.index,
                class: 0,
                prefix,
                reverse: false,
                limit,
            },
        )
    };
    // NaN ties with every rank under the evaluator's subtraction comparator.
    let mut unordered = prefix.to_vec();
    unordered.push(Some(Value::Number(Number::new(f64::NAN).bits())));
    if !page(&unordered, 1)?.is_empty() {
        return Ok(None);
    }
    let mut rows = page(prefix, limit.max(2))?;
    if rows.is_empty() && !prefix.is_empty() {
        // A nonmatching row makes the evaluator observe the predicate's
        // input label even when the result has no members.
        rows = page(&[], 1)?;
    }
    Ok(rows
        .iter()
        .all(|row| row.partition == 0 && row.visibility.get(&window.index) == Some(&0))
        .then_some(rows))
}

/// Resolves the same singleton and default as the evaluator. A missing
/// value, an expired binding or withheld provenance requires ordinary evaluation.
pub(crate) fn prefix(
    plan: &ExecutablePlan,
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
            // Browser controls replace session defaults after candidate selection.
            if plan.relations.get(&addr.relation)?.scope == Scope::PerSession
                || plan.interface.field_scopes.get(addr) == Some(&Scope::PerSession)
            {
                return None;
            }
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

/// The relations a projection scans for a request that names `named`. A
/// projection joins the responses of demand rules, so it needs what their
/// queries read. The rule of a `once` or `agent` call has its own projection.
/// An event that evaluates no query reads only the responses that it names. The
/// rows that `keyed` and the plan's inputs refer to are read one at a time where
/// that is possible, and `keyed` gets their relations.
fn scanned(
    plan: &ExecutablePlan,
    lock: Option<&[u8]>,
    mut named: BTreeSet<RelationId>,
    configured: bool,
    evaluates: bool,
    mut keyed: Option<&mut BTreeSet<RelationId>>,
) -> Option<BTreeSet<RelationId>> {
    let mut inputs = BTreeSet::new();
    if !configured || lock.is_some() {
        let lock = PlanLock::parse(std::str::from_utf8(lock?).ok()?).ok()?;
        inputs.extend(singletons(plan, &lock).map(|(_, _, relation, _)| relation));
    }
    if keyed.is_none() || evaluates || configured {
        named.append(&mut inputs);
    }
    // Without a configured binding table, composition discovers providers
    // from stored handles. Their dependencies include the target space even
    // when the selected view reads a different relation.
    if !configured && !plan.interface.requires.is_empty() {
        for (&id, relation) in &plan.relations {
            if super::demand::carries_instances(plan, relation)? {
                named.insert(id);
            }
        }
    }
    for captures in plan.interface.verb_captures.values() {
        include_type_targets(
            plan,
            captures
                .values()
                .map(|c| plan.inputs[&c.input].ty)
                .collect(),
            &mut named,
        )?;
    }
    for (id, rule) in &plan.rules {
        if matches!(rule.principal, RulePrincipal::Writer { .. }) {
            if evaluates {
                named.insert(RelationId(id.0));
            }
            continue;
        }
        if keyed.is_none() || evaluates || named.contains(&RelationId(id.0)) {
            named.extend(query(plan, rule.query)?);
        }
    }
    loop {
        let before = named.len();
        for relation in named.clone() {
            match &plan.relations.get(&relation)?.source {
                RelationSource::Stored | RelationSource::Occurrences { .. } => {}
                RelationSource::Derived { query: id, .. }
                | RelationSource::Interface {
                    collection: CollectionSource::Query { query: id },
                    ..
                } => {
                    named.extend(query(plan, *id)?);
                }
                RelationSource::Interface {
                    collection: CollectionSource::Relation { relation },
                    ..
                } => {
                    named.insert(*relation);
                }
                RelationSource::Interface {
                    collection: CollectionSource::Binding { input },
                    ..
                } if configured
                    && matches!(
                        plan.types[plan.inputs.get(input)?.ty.0 as usize],
                        TypeDef::Reference {
                            kind: RefKind::Members { .. }
                        }
                    ) => {}
                RelationSource::Interface { .. } => return None,
            }
        }
        if let Some(keyed) = &mut keyed {
            let mut reached: BTreeSet<_> = keyed.union(&inputs).copied().collect();
            include_targets(plan, &mut reached);
            for &relation in reached.difference(&inputs) {
                if reads_by_key(plan, relation) {
                    keyed.insert(relation);
                } else {
                    named.insert(relation);
                }
            }
        }
        include_targets(plan, &mut named);
        if named.len() == before {
            named.append(&mut inputs);
            return Some(named);
        }
    }
}

/// Whether a row of every label class in the space passes the checks a
/// projection makes on the labels of each row it loads. Where one class
/// fails, a row the request does not read can refuse the whole projection,
/// so the projection has to load that row to decide. An event that runs
/// without its person's session has none of a session's restrictions.
pub(crate) fn admits_every_class(store: &LabelStore, peer: Option<&Peer>) -> bool {
    (0..)
        .map_while(|id| store.class_shape(id).map(|_| id))
        .all(|id| {
            admits_class(id, resolved_class(store, id), |label| {
                peer.is_none_or(|p| p.verified.admits_label(label))
            })
        })
}

/// A class with unbound expiry slots has no label for projection admission.
pub(crate) fn resolved_class(store: &LabelStore, id: u32) -> Option<&FactoredLabel> {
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

/// Whether `CF_CHECK_LOADS` asks each read to be computed a second time
/// from every relation and compared.
pub(crate) fn check_loads() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("CF_CHECK_LOADS").is_some())
}
