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
    client::ConfirmedRow,
    eval::indexed::{Bound, SortedWindow, plain_type, sorted_window_for},
    issues::markers,
};
use commonfabric_core_ir::plan::*;
use commonfabric_core_kernel::{Clearance, FactoredLabel, Label};
use commonfabric_core_store::{
    binding::{Row, Snapshot},
    labels::LabelStore,
    schema::{RelationKey, Value},
};

use crate::exec_core::demand::{collections, dependencies, include_targets, include_type_targets};

/// The relations a request names and the indexes that can supply them.
#[derive(Clone)]
pub(crate) struct Named {
    pub(crate) posting_query: Option<QueryId>,
    seeks: BTreeSet<(RelationId, SearchIndexId)>,
    relations: BTreeSet<RelationId>,
    windows: BTreeMap<RelationId, SortedWindow>,
    search: Option<(QueryId, RelationId)>,
    /// The relations an event appends to. It creates rows in them and has no
    /// other effect on them, where a move counts as a removal.
    appends: BTreeSet<RelationId>,
    /// The relations of which the request reads only rows that it has a
    /// reference to: from a value of the plan's inputs, or from `arguments`.
    references: BTreeSet<RelationId>,
    /// The rows that the argument of an event refers to.
    arguments: BTreeSet<[u8; 32]>,
    /// Whether the request evaluates a view. Any call in it reads its marker.
    evaluates: bool,
    /// Whether the request also needs the rows that refer to an instance and
    /// that it does not name.
    composes: bool,
    /// Whether the shared texts come with all their kept edits. A handler reads
    /// from the store the edits that it needs.
    pub(crate) text_edits: bool,
}

impl Named {
    /// A request for the rows of `relations`. The rows that hold the plan's
    /// inputs are loaded for every request.
    pub(crate) fn rows(relations: BTreeSet<RelationId>) -> Self {
        Self {
            posting_query: None,
            seeks: Default::default(),
            relations,
            windows: Default::default(),
            search: None,
            appends: Default::default(),
            references: Default::default(),
            arguments: Default::default(),
            evaluates: false,
            composes: true,
            text_edits: false,
        }
    }

    pub(crate) fn window_relations(&self) -> impl Iterator<Item = RelationId> + '_ {
        self.windows.keys().copied()
    }

    /// The relations of which the request reads only the rows that it needs.
    pub(crate) fn partial_relations(&self) -> impl Iterator<Item = RelationId> + '_ {
        let seeks = self.seeks.iter().map(|&(relation, _)| relation);
        let search = self.search.map(|(_, relation)| relation);
        let chosen = seeks.chain(search).chain(self.window_relations());
        let references = self.references.difference(&self.relations);
        chosen.chain(references.copied())
    }

    /// The inputs whose values choose the rows in a window.
    pub(crate) fn window_inputs(&self) -> impl Iterator<Item = InputId> + '_ {
        self.windows.values().flat_map(|window| {
            window.tests.iter().filter_map(|(_, bound)| match bound {
                Bound::Input(input) => Some(*input),
                _ => None,
            })
        })
    }

    /// Each collection needs its own bounded order or a complete equality
    /// range. A second use removes its window in `view`. The reader binds
    /// scalars before resolving the viewer's equality keys.
    pub(crate) fn independent_windows(&self) -> bool {
        self.relations.iter().all(|r| {
            self.windows.get(r).is_some_and(|window| {
                window.first.is_none()
                    && (window.sorted && window.rows.is_some() || filter_range(window))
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
            search: None,
            appends: Default::default(),
            references: Default::default(),
            arguments: Default::default(),
            evaluates: self.evaluates,
            composes: self.composes,
            text_edits: true,
        })
    }

    /// The same rows without an index, whose rows are checked against a session.
    pub(crate) fn scanning(mut self) -> Self {
        let seeks = self.seeks.iter().map(|&(relation, _)| relation);
        self.relations.extend(seeks);
        self.relations.extend(self.windows.keys());
        self.relations
            .extend(self.search.map(|(_, relation)| relation));
        Self {
            posting_query: None,
            seeks: Default::default(),
            windows: Default::default(),
            search: None,
            ..self
        }
    }

    /// A position can connect a text to a row with further references.
    /// Include its targets in the ordinary reference traversal. A lazy seek
    /// would return an original offset, and an extra row from outside a
    /// grouped window could change the visible groups.
    pub(crate) fn include_positions(&mut self, positions: &BTreeSet<RelationId>) {
        self.references.extend(positions);
        if let Some((_, relation)) = self.search
            && positions.contains(&relation)
        {
            self.relations.insert(relation);
            self.search = None;
        }
        for &relation in positions {
            if self.windows.remove(&relation).is_some()
                || self.seeks.iter().any(|(r, _)| *r == relation)
            {
                self.relations.insert(relation);
                self.seeks.retain(|(r, _)| *r != relation);
            }
        }
    }

    /// The same rows, with a scan of each relation whose indexes the table
    /// does not have (`Snapshot::has_indexes`).
    pub(crate) fn over_stored_indexes(mut self, stored: impl Fn(RelationId) -> bool) -> Self {
        let indexed: BTreeSet<_> = self
            .seeks
            .iter()
            .map(|&(relation, _)| relation)
            .chain(self.windows.keys().copied())
            .collect();
        for relation in indexed {
            if !stored(relation) {
                self.seeks.retain(|&(r, _)| r != relation);
                self.windows.remove(&relation);
                self.relations.insert(relation);
            }
        }
        self
    }

    pub(crate) fn searching(&self) -> bool {
        self.search.is_some()
    }
}

/// The live space and the session of an event that reads the current rows. A
/// branch reads rows that a handler's effects do not name.
pub(crate) fn direct<L, P>(live: Option<L>, peer: Option<P>, branch: bool) -> Option<(L, P)> {
    live.zip(peer).filter(|_| !branch)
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

/// Of the relations that `sources` finds for `inputs`, those of which only rows
/// are read that an input of the plan refers to, or that such a row refers to.
fn followed(plan: &ExecutablePlan, inputs: &[&ViewInput]) -> BTreeSet<RelationId> {
    let row = |ty: TypeId| {
        let mut ty = ty;
        while let Some(TypeDef::Optional { value } | TypeDef::Available { value }) =
            plan.types.get(ty.0 as usize)
        {
            ty = *value;
        }
        matches!(
            plan.types.get(ty.0 as usize),
            Some(TypeDef::Reference {
                kind: RefKind::RowRef { .. },
            })
        )
    };
    let inputs = dependencies(plan, inputs.iter().copied().cloned());
    let mut followed = BTreeSet::new();
    let mut listed = BTreeSet::new();
    let mut fields = vec![];
    for input in &inputs {
        match input {
            ViewInput::BindingRelation { input, relation }
                if plan.inputs.get(input).is_some_and(|i| row(i.ty)) =>
            {
                followed.insert(*relation);
            }
            ViewInput::ThroughField { field, target } => fields.push((field, *target)),
            input => listed.extend(collections(plan, [input.clone()])),
        }
    }
    fields.retain(|(field, target)| {
        let relation = plan.relations.get(&field.relation);
        let field_type = relation.and_then(|r| r.fields.get(&field.field));
        let of_row = field_type.is_some_and(|f| row(f.ty.ty));
        if !of_row {
            listed.extend([field.relation, *target]);
        }
        of_row
    });
    // A row can be reached by several steps, in any order of the fields.
    for _ in 0..fields.len() {
        for (field, target) in &fields {
            if followed.contains(&field.relation) {
                followed.insert(*target);
            }
        }
    }
    for _ in 0..fields.len() {
        for (field, target) in &fields {
            if listed.contains(&field.relation) || !followed.contains(&field.relation) {
                listed.extend([field.relation, *target]);
            }
        }
    }
    followed.retain(|r| !listed.contains(r));
    followed
}

/// The relations of which a view reads only rows that an input of the plan
/// refers to, although it names each of them as a whole (`s.selected?.title`).
fn point_reads(plan: &ExecutablePlan, view: ViewId) -> BTreeSet<RelationId> {
    let mut points = BTreeSet::new();
    let mut listed = BTreeSet::new();
    let mut views = vec![view];
    let mut seen = BTreeSet::new();
    while let Some(id) = views.pop() {
        if !seen.insert(id) {
            continue;
        }
        let def = &plan.views[&id];
        let query = &plan.queries[&def.query];
        let mut named = BTreeSet::new();
        for input in def.inputs.iter().chain(&query.inputs) {
            match input {
                ViewInput::Relation { relation } => {
                    named.insert(*relation);
                }
                ViewInput::View { view } => views.push(*view),
                ViewInput::Binding { .. } => {}
                input => listed.extend(collections(plan, [input.clone()])),
            }
        }
        // The compiler lowers a field of a selected row to a function
        // applied to the scalar bindings. Its read summary names the whole
        // relation. Caller parameters and nested queries can supply other rows.
        let mut types = Vec::new();
        let mut known = query.parameters.iter().all(|p| {
            if let ParameterSource::Input { input } = p.source
                && plan.inputs.get(&input).is_some_and(|i| i.wish.is_none())
            {
                types.push(p.ty);
                return true;
            }
            false
        });
        let mut read = BTreeSet::new();
        known &= include_type_targets(plan, types, &mut read).is_some();
        for node in &query.nodes {
            match &node.operator {
                Operator::PointRead { relation, .. } => {
                    read.insert(*relation);
                }
                Operator::Apply { sources, .. } | Operator::ApplyWithArguments { sources, .. }
                    if sources.is_empty() => {}
                _ => known = false,
            }
        }
        let known = known
            && !named.is_empty()
            && commonfabric_core_exec::eval::indexed::reads_by_reference(plan, query);
        for relation in named {
            if known && read.contains(&relation) {
                points.insert(relation);
            } else {
                listed.insert(relation);
            }
        }
    }
    include_targets(plan, &mut listed);
    points.retain(|point| !listed.contains(point));
    points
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
    pub predicted: BTreeSet<ViewId>,
    pub handlers: BTreeSet<HandlerId>,
}

pub(super) fn inspect(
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
                for event in events.values() {
                    if matches!(event.prediction, Prediction::Predict { .. }) {
                        inputs.predicted.insert(template.view);
                        if let EventBindingTarget::Handler { handler } = event.target {
                            inputs.handlers.insert(handler);
                        }
                    }
                }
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
                            Binding::Verb { handler, state } => {
                                if commonfabric_core_verify::predictable(plan, *handler, |_| true) {
                                    inputs.predicted.insert(template.view);
                                    inputs.handlers.insert(*handler);
                                }
                                captures.extend(state.values());
                            }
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

/// A final JSX projection with no additional sources or filtering has the same
/// row dependencies as a unary map, if it captures only scalars. Ask the core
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
        // The view can map the rows of the window before it draws them.
        let before = |edge: &QueryEdge| Some(&query.nodes.get(edge.node.0 as usize)?.operator);
        let mut source = before(from);
        while let Some(Operator::Map { from, .. }) = source {
            source = before(from);
        }
        // A captured list needs all of its rows.
        let scalar = |argument: &QueryArgument| match argument {
            QueryArgument::Constant { .. } => true,
            QueryArgument::Parameter { id } => query
                .parameters
                .iter()
                .any(|p| p.id == *id && plain_type(plan, p.ty)),
            _ => false,
        };
        let selects = match source {
            Some(Operator::Window { .. }) => fixed.is_empty(),
            Some(Operator::Project { filter: true, .. }) => fixed.iter().all(scalar),
            _ => false,
        };
        if !sources.is_empty() || !selects {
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
    let mut references = BTreeSet::new();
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
        let inputs: Vec<_> = view.inputs.iter().chain(&query.inputs).collect();
        let mut followed = followed(plan, &inputs);
        followed.extend(point_reads(plan, id));
        for relation in sources(plan, inputs)? {
            if followed.contains(&relation) {
                references.insert(relation);
            } else if !relations.insert(relation) {
                shared.insert(relation);
            }
        }
        let arguments = if id == root { caller } else { &[] };
        if let Some(mut window) = sorted_window_for(plan, view.query, arguments)
            .or_else(|| projected.get(&view.query).cloned())
            // Only forms omitted for verifier compatibility may infer an
            // unbounded read. A different query can own the same index.
            && (window.rows.is_some()
                || window.first.is_some()
                || plan.interface.index_reads.contains_key(&view.query)
                || commonfabric_core_verify::row_lookup(plan, view.query)
                    .and_then(|read| read.declares_read(plan, view.query)) == Some(false))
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
        relations,
        windows,
        posting_query,
        search: search.filter(|(_, r)| !shared.contains(r)),
        appends: BTreeSet::new(),
        references,
        arguments: BTreeSet::new(),
        evaluates: true,
        composes: true,
        text_edits: false,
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

/// What an event of `handler` names: the relations that it scans or removes
/// rows of, and those of which it reads rows by reference. `arguments` holds the
/// rows that its argument refers to. An instance the handler creates or calls
/// gets arguments from what the handler read. Other sends are unbounded.
/// Unresolved instance handles in the argument require the stored rows that
/// refer to those instances.
pub(crate) fn handler(
    plan: &ExecutablePlan,
    handler: HandlerId,
    arguments: BTreeSet<[u8; 32]>,
    unresolved: bool,
) -> Option<Named> {
    let reviewed = plan.interface.reviewed_writers.contains(&handler);
    let handler = plan.handlers.get(&handler)?;
    let effects = &handler.effects;
    let calls = |target: &_| matches!(target, EventTarget::Member { .. });
    if !effects.sends.iter().all(calls) {
        return None;
    }
    let reads = commonfabric_core_exec::eval::indexed::handler_reads(plan, handler)?;
    let mut relations: BTreeSet<_> = effects.removes.iter().copied().collect();
    relations.extend(reads.scans);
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
    let mut references = BTreeSet::new();
    include_type_targets(plan, parameters, &mut references)?;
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
    let used = used(effects);
    if reviewed {
        // The review adds references to the argument that the event does not
        // hold, and it evaluates a view with the values of the session.
        mandatory.append(&mut references);
        // A handler can be reached through several different template roots.
        // Only a single root proves which index window covers the review.
        if !plan.interface.presentations.is_empty() {
            return None;
        }
        let root = crate::http::root_view(plan)?;
        let display = view(plan, root, &[], None, &projected_windows(plan))?;
        mandatory.extend(display.references);
        windows = display.windows;
        windows.retain(|r, w| {
            w.first.is_none()
                && w.rows.is_some()
                && !mandatory.contains(r)
                && !relations.contains(r)
                && !used.contains(r)
                && !effects.creates.contains(r)
        });
        mandatory.extend(display.relations);
    }
    let mut seeks = reads.seeks;
    let sought: BTreeSet<_> = seeks.iter().map(|(r, _)| *r).collect();
    seeks.retain(|(r, _)| {
        !mandatory.contains(r)
            && local_fields(plan, *r)
            && matches!(plan.relations[r].scope, Scope::PerSpace | Scope::PerUser)
            && commonfabric_core_exec::eval::indexed::plain_columns(plan, &plan.relations[r])
    });
    for relation in sought.union(&used).copied() {
        if seeks.iter().any(|(r, _)| *r == relation) {
            continue;
        }
        // Only the declared input and argument types establish that a row
        // can be reached by following references.
        if sought.contains(&relation) || !references.contains(&relation) {
            mandatory.insert(relation);
        }
    }
    relations.extend(mandatory);
    Some(Named {
        posting_query: None,
        seeks,
        appends: effects.creates.difference(&relations).copied().collect(),
        relations,
        windows,
        search: None,
        references,
        arguments,
        evaluates: reviewed,
        composes: reviewed || unresolved,
        text_edits: reviewed,
    })
}

/// A field update can use just its argument row when no scan, index, stored
/// reference, session value or call can reach another row of that relation.
/// The owner alone is never evidence of which row the handler uses.
pub(super) fn event_row(
    plan: &ExecutablePlan,
    id: HandlerId,
    message: &super::EventMessage,
    lock: Option<&[u8]>,
) -> Option<(RelationId, [u8; 32])> {
    let owner = message.owning_row.as_deref()?;
    let definition = plan.handlers.get(&id)?;
    let effects = &definition.effects;
    if !message.dependencies.is_empty()
        || !message.session_values.is_empty()
        || !effects.creates.is_empty()
        || !effects.removes.is_empty()
        || !effects.reads.queries.is_empty()
        || !plan.interface.field_scopes.is_empty()
        || !plan.interface.requires.is_empty()
        || !plan.rules.is_empty()
        || !plan
            .relations
            .values()
            .all(|def| commonfabric_core_exec::eval::indexed::plain_columns(plan, def))
    {
        return None;
    }
    let public = commonfabric_core_kernel::LabelDictionary::new().public();
    let argument = commonfabric_core_abi::event_arguments(&message.arguments, &public)?;
    let mut rows = BTreeSet::new();
    commonfabric_core_exec::client::visit_event_rows(
        plan,
        definition.argument_row_type,
        &argument,
        |key| {
            rows.insert((key.relation, *key.id.as_bytes()));
        },
    )?;
    let (relation, row) = rows.pop_first()?;
    if !rows.is_empty()
        || owner != row
        || plan.relations[&relation].scope != Scope::PerSpace
        || !effects.writes.iter().any(|f| f.relation == relation)
    {
        return None;
    }
    let named = handler(plan, id, BTreeSet::from([row]), false)?;
    let load = loaded(plan, lock, named, None)?;
    if !load.referenced.contains(&relation)
        || load.seeks.iter().any(|(r, _)| *r == relation)
        || load.windows.contains_key(&relation)
    {
        return None;
    }
    Some((relation, row))
}

/// The relations of which a handler with these effects reads or writes fields.
fn used(effects: &EffectSummary) -> BTreeSet<RelationId> {
    let fields = effects.reads.fields.iter().chain(&effects.writes);
    let fields = fields.map(|field| field.relation);
    fields
        .chain(effects.reads.relations.iter().copied())
        .collect()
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
/// the calls that it reaches, and the relation of the markers or the requests
/// of `rule`.
pub(crate) fn rule(plan: &ExecutablePlan, rule: RuleId) -> Option<Named> {
    let mut relations = query(plan, plan.rules.get(&rule)?.query)?;
    relations.insert(RelationId(rule.0));
    Some(scans(relations))
}

/// The relations that the exported `views` and their queries read, with the
/// markers of the calls that the queries reach. Nothing renders these views,
/// so no template can reach another call. The request names whole relations. With
/// windows, `project_with` would have to withhold their rows one by one, as it does
/// for the rows of a relation.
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
        relations,
        windows: BTreeMap::new(),
        search: None,
        appends: BTreeSet::new(),
        references: BTreeSet::new(),
        arguments: BTreeSet::new(),
        evaluates: false,
        composes: true,
        text_edits: true,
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

pub(crate) fn session_inputs(
    plan: &ExecutablePlan,
    lock: &PlanLock,
    inputs: &mut BTreeMap<InputId, FieldUse>,
) -> super::HostResult<()> {
    part_inputs(plan, lock, inputs, true)
}

pub(super) fn part_inputs(
    plan: &ExecutablePlan,
    lock: &PlanLock,
    inputs: &mut BTreeMap<InputId, FieldUse>,
    session_only: bool,
) -> super::HostResult<()> {
    for (root, number, relation, def) in singletons(plan, lock) {
        if session_only && def.scope != Scope::PerSession {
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

/// What a projection loads for a request: the relations it scans, and the
/// relation it reads the start of an index of.
pub(crate) struct Loaded {
    pub seeks: BTreeSet<(RelationId, SearchIndexId)>,
    pub scanned: BTreeSet<RelationId>,
    pub windows: BTreeMap<RelationId, SortedWindow>,
    pub search: Option<(QueryId, RelationId)>,
    pub appends: BTreeSet<RelationId>,
    /// The relations of which the request needs the rows that `singletons` and
    /// `arguments` refer to.
    pub referenced: BTreeSet<RelationId>,
    /// The relations that hold the plan's inputs.
    pub singletons: BTreeSet<RelationId>,
    /// The rows that the argument of an event refers to.
    pub arguments: BTreeSet<[u8; 32]>,
}

impl Loaded {
    pub(crate) fn scan(&self, relation: RelationId, borrowed: bool) -> bool {
        borrowed || self.scanned.contains(&relation)
    }

    /// Follows the stored inputs and event argument in the same snapshot as
    /// the window. A row already in the window is present only once. A removed
    /// row is absent, as in a scan. False asks the caller to discard this
    /// projection and load the whole one.
    pub(crate) fn include_references(
        &self,
        rows: &mut Vec<ConfirmedRow>,
        mut positions: impl FnMut(
            &ConfirmedRow,
        ) -> commonfabric_core_store::binding::Result<
            Vec<(RelationId, [u8; 32])>,
        >,
        mut get: impl FnMut(
            RelationId,
            &[u8; 32],
        ) -> commonfabric_core_store::binding::Result<
            Option<commonfabric_core_store::image::Row>,
        >,
    ) -> commonfabric_core_store::binding::Result<bool> {
        use super::demand::{SUPPORT_LOOKUPS, collect_up_to};

        if self.arguments.len() > SUPPORT_LOOKUPS {
            return Ok(false);
        }
        let mut known = BTreeSet::new();
        let mut pending = self.arguments.clone();
        let enqueue = |row: &commonfabric_core_store::image::Row, ids: &mut BTreeSet<_>| {
            row.fields
                .values()
                .all(|v| collect_up_to(v, ids, SUPPORT_LOOKUPS))
        };
        for row in rows.iter() {
            // A row already in the window can itself refer to another row.
            let referenced = self.referenced.contains(&row.relation);
            if referenced {
                known.insert((row.relation, row.row.id));
            }
            if (referenced || self.singletons.contains(&row.relation))
                && !enqueue(&row.row, &mut pending)
            {
                return Ok(false);
            }
        }
        let mut remaining = SUPPORT_LOOKUPS;
        let mut follow = |relation,
                          id,
                          pending: &mut BTreeSet<_>,
                          rows: &mut Vec<ConfirmedRow>|
         -> commonfabric_core_store::binding::Result<bool> {
            if !known.insert((relation, id)) {
                return Ok(true);
            }
            if remaining == 0 {
                return Ok(false);
            }
            remaining -= 1;
            if let Some(row) = get(relation, &id)? {
                if !enqueue(&row, pending) {
                    return Ok(false);
                }
                rows.push(ConfirmedRow { relation, row });
            }
            Ok(true)
        };
        let mut next = 0;
        loop {
            // A holder can itself supply a text, and either endpoint can
            // refer to other rows. Both kinds of lookup share the same budget.
            while next < rows.len() {
                for (relation, id) in positions(&rows[next])? {
                    if self.referenced.contains(&relation)
                        && !follow(relation, id, &mut pending, rows)?
                    {
                        return Ok(false);
                    }
                }
                next += 1;
            }
            let Some(id) = pending.pop_first() else { break };
            // Stored references carry only an ID. The same ID can occur in
            // different relations, so a hit in one cannot rule out another.
            for &relation in &self.referenced {
                if !follow(relation, id, &mut pending, rows)? {
                    return Ok(false);
                }
            }
        }
        Ok(true)
    }
}

/// The relations to scan for a request that names `named`: those, the input
/// singletons, the inputs of every demand rule's query, the sources of a relation
/// that is not stored, and the relations their rows can reference. Of a
/// relation that the request reads only by reference, the rows that the inputs and
/// the argument refer to are enough. A relation the request reads as a window of an index is
/// scanned only where one of those needs it too. Returns `None` where the plan
/// does not bound them.
pub(crate) fn loaded(
    plan: &ExecutablePlan,
    lock: Option<&[u8]>,
    named: Named,
    inputs: Option<&[[u32; 3]]>,
) -> Option<Loaded> {
    let Named {
        posting_query: _,
        mut seeks,
        mut relations,
        mut windows,
        search,
        appends,
        references,
        arguments,
        evaluates,
        composes,
        text_edits: _,
    } = named;
    if let Some((_, r)) = search {
        relations.remove(&r);
    }
    for window in windows.values() {
        relations.remove(&window.relation);
    }
    for (r, _) in &seeks {
        relations.remove(r);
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
        relations.extend(seeks.iter().map(|(r, _)| *r));
        relations.extend(&appends);
        relations.extend(search.map(|(_, r)| r));
    }
    // Without a configured binding table, composition discovers providers
    // from stored handles. Their dependencies include the target space even
    // when the selected view reads a different relation.
    if composes && inputs.is_none() && !plan.interface.requires.is_empty() {
        for (&id, relation) in &plan.relations {
            if super::demand::carries_instances(plan, relation)? {
                relations.insert(id);
            }
        }
    }
    // A row outside the groups that a view shows would add a group to it.
    let whole = windows.values().filter(|w| w.first.is_some());
    let whole = whole.map(|w| w.relation).collect();
    let Scanned {
        relations: scanned,
        referenced,
        singletons,
    } = scanned(
        plan,
        lock,
        relations,
        references,
        inputs.is_some(),
        evaluates,
        &whole,
    )?;
    seeks.retain(|(r, _)| !scanned.contains(r));
    windows.retain(|r, _| !scanned.contains(r));
    Some(Loaded {
        seeks,
        search: search.filter(|(_, r)| !scanned.contains(r)),
        windows,
        appends: appends.difference(&scanned).copied().collect(),
        scanned,
        referenced,
        singletons,
        arguments,
    })
}

/// The same two alternatives as the projection's row check. A grant
/// supplies its own clearance and ceiling, never one half of either test.
pub(crate) struct Viewer<'a> {
    pub store: &'a LabelStore,
    pub clearance: &'a Clearance,
    pub has_read_grant: bool,
    pub grant: Option<&'a Clearance>,
}

impl Viewer<'_> {
    /// The evaluator withholds the rows that the viewer may not read. A session
    /// with a grant is checked for every stored label before that, including labels
    /// on rows outside the requested range.
    pub(crate) fn admits_projection_class(&self, id: u32) -> bool {
        if self.has_read_grant {
            self.allows(id)
        } else {
            portable_class(id, resolved_class(self.store, id))
        }
    }

    pub(crate) fn projection_admitted(
        &self,
        snapshot: &Snapshot<'_>,
        key: RelationKey,
        scope: commonfabric_core_store::binding::RowScope,
        def: &RelationDef,
    ) -> commonfabric_core_store::binding::Result<bool> {
        let reads = |id| def.fields.contains_key(&FieldId(id));
        snapshot.projection_admitted(key, scope, reads, |id| self.admits_projection_class(id))
    }

    pub(crate) fn withheld_membership(
        &self,
        snapshot: &Snapshot<'_>,
        key: RelationKey,
        scope: commonfabric_core_store::binding::RowScope,
        time: i64,
    ) -> commonfabric_core_store::binding::Result<Option<u32>> {
        use commonfabric_core_store::schema::Index;
        Ok(snapshot
            .projection_classes(key, Index::Owner, time, scope)?
            .into_iter()
            .find(|&class| !self.allows(class)))
    }

    pub(crate) fn allows(&self, id: u32) -> bool {
        let shape = resolved_class(self.store, id);
        portable_class(id, shape)
            && shape.is_some_and(|shape| {
                self.clearance.allows(shape) || self.grant.is_some_and(|c| c.allows(shape))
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
    scope: commonfabric_core_store::binding::RowScope,
    prefix: &[Option<Value>],
) -> commonfabric_core_store::binding::Result<Option<Vec<Row>>> {
    window.seek(snapshot, key, scope, time, prefix, |class| {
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
        // A control refresh republishes the current head for one tab.
        if report.changed.is_empty()
            && page.generation == report.durable.generation
            && page.batch == report.durable.batch
        {
            return;
        }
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

/// A plain filter needs every match in input order. The evaluator restores
/// that order after the reader has fetched the entire equal range.
fn filter_range(window: &SortedWindow) -> bool {
    !window.sorted && window.rows.is_none() && !window.tests.is_empty()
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
    let limit = match window.rows {
        Some(limit) if window.sorted => limit,
        None if filter_range(window) => u32::MAX,
        _ => return Ok(None),
    };
    if window.first.is_some()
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
    if window.sorted && !page(&unordered, 1)?.is_empty() {
        return Ok(None);
    }
    let mut rows = page(prefix, limit.max(2))?;
    if rows.is_empty() && !prefix.is_empty() {
        // A nonmatching row makes the evaluator observe the predicate's
        // input label even when the result has no members.
        rows = SortedWindow::nonmatch(prefix, |key| page(key, 1))?;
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
    let bound = |(_, bound): &(FieldId, Bound)| {
        let input = match bound {
            Bound::Value(value) => return Some(Some(value.clone())),
            Bound::Absent => return Some(None),
            Bound::Input(input) => input,
        };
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
        row.fields.get(&addr.field.0).cloned().map(Some)
    };
    // The store orders both zeros together. A NaN key can find rows even
    // though equality never succeeds, so it cannot prove that the evaluator
    // reaches the next test or compares a sort key.
    let prefix = window.tests.iter().map(bound).collect::<Option<Vec<_>>>()?;
    let nan = prefix
        .iter()
        .flatten()
        .any(|value| matches!(value, Value::Number(bits) if f64::from_bits(*bits).is_nan()));
    (!nan).then_some(prefix)
}

struct Scanned {
    relations: BTreeSet<RelationId>,
    referenced: BTreeSet<RelationId>,
    singletons: BTreeSet<RelationId>,
}

/// The relations a projection scans for a request that names `named`, and those
/// of which it needs only the rows that an input or an argument refers to: the
/// ones in `references`, and the ones that an input singleton can refer to. If
/// one of `whole` is among them, it is scanned. A projection joins the responses
/// of demand rules, so it needs what their
/// queries read. The rule of a `once` or `agent` call has its own projection.
fn scanned(
    plan: &ExecutablePlan,
    lock: Option<&[u8]>,
    mut named: BTreeSet<RelationId>,
    references: BTreeSet<RelationId>,
    configured: bool,
    evaluates: bool,
    whole: &BTreeSet<RelationId>,
) -> Option<Scanned> {
    let mut inputs = BTreeSet::new();
    if !configured || lock.is_some() {
        let lock = PlanLock::parse(std::str::from_utf8(lock?).ok()?).ok()?;
        inputs.extend(singletons(plan, &lock).map(|(_, _, relation, _)| relation));
    }
    named.extend(&inputs);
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
        named.extend(query(plan, rule.query)?);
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
        // Views and handlers receive tab values after the load. A reference
        // in the tab can name any row, independently of an event argument.
        let session = |r: &RelationId| plan.relations[r].scope == Scope::PerSession;
        let mut lists = named.clone();
        lists.retain(|r| !inputs.contains(r) || session(r) || !local_fields(plan, *r));
        include_targets(plan, &mut lists);
        named.extend(lists);
        let mut referenced = references.clone();
        referenced.extend(inputs.iter().filter(|r| !session(r)));
        include_targets(plan, &mut referenced);
        referenced.retain(|r| !named.contains(r));
        // The other relations take their rows from a query or a rule, answer for
        // the rows that a reader may not see, or have fields that are added
        // after the load.
        let by_row = |r: &RelationId| {
            let relation = &plan.relations[r];
            matches!(relation.source, RelationSource::Stored)
                && relation.scope != Scope::PerSession
                && !relation.allow_skip
                && local_fields(plan, *r)
                && !plan.rules.contains_key(&RuleId(r.0))
                && !whole.contains(r)
        };
        named.extend(referenced.iter().filter(|r| !by_row(r)));
        if named.len() == before {
            return Some(Scanned {
                relations: named,
                referenced,
                singletons: inputs,
            });
        }
    }
}

/// Whether a row of every label class in the space passes the checks a
/// projection makes on the labels of each row it loads. Where one class
/// fails, a row the request does not read can refuse the whole projection,
/// so the projection has to load that row to decide.
pub(crate) fn admits_every_class(store: &LabelStore) -> bool {
    (0..)
        .map_while(|id| store.class_shape(id).map(|_| id))
        .all(|id| portable_class(id, resolved_class(store, id)))
}

/// A class with unbound expiry slots has no label for projection admission.
pub(crate) fn resolved_class(store: &LabelStore, id: u32) -> Option<&FactoredLabel> {
    store.dictionary().resolve(store.label(id)?).ok()
}

fn portable_class(id: u32, shape: Option<&FactoredLabel>) -> bool {
    let Some(shape) = shape else { return false };
    let label = Label {
        confidentiality: shape.confidentiality().to_vec(),
        integrity: shape.integrity().to_vec(),
    };
    shape.exchange_units().is_empty() && (id != 0 || label == Label::default())
}

#[cfg(test)]
thread_local! {
    /// Turns the check on for the tests of this thread.
    pub(crate) static CHECKS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Whether `CF_CHECK_LOADS` asks each read to be computed a second time
/// from every relation and compared.
pub(crate) fn check_loads() -> bool {
    #[cfg(test)]
    if CHECKS.get() {
        return true;
    }
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("CF_CHECK_LOADS").is_some())
}
