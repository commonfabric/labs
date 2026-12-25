//! Reports how the server delivers the page of a compiled pattern, and what
//! the controls of the pattern need before their results can show without an
//! answer. Everything here follows from the plan and its lock. How many rows a
//! list has does not, so the facts name a bound only where the author wrote it.
//! Nor does it follow whether a person may read every row, so what the facts say
//! about rows is the most that is possible.
//!
//! A pattern that the page embeds has a plan of its own. Its views and controls
//! are not among the facts about the page.

use super::{
    demand::{Demand, dependencies, finished},
    *,
};
use crate::directory::application::input_columns;
use commonfabric_core_compiler::PlanLock;
use commonfabric_core_verify::BootstrapLibraryOp;

pub use super::demand::Finished;

/// What keeps a view from being computed in the browser, once the browser has
/// the stored rows that the view reads.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum Need {
    /// The view, or one that it reads, looks something up in another space.
    Wish,
    /// It shows or reads other instances.
    Instances,
    /// It embeds a pattern, and the page has [`Finished::Parts`].
    Parts,
    /// It searches a text or by similarity.
    Search,
    /// It reads the answer to a request.
    Response,
    /// It reads a relation for which the page has [`Finished::Private`]. Other
    /// rows can have labels of their own.
    Private,
    /// It has a link, a title or an image.
    Destination,
    /// It has a control that releases what it shows.
    Review,
    /// It has an editor for text that several people edit.
    TextEditor,
    /// It gives a stored text to a text field.
    TextField,
}

/// A view that the page can show.
#[derive(Debug)]
pub struct View {
    pub needs: BTreeSet<Need>,
    /// Whether the view reads rows other than the page's own fields.
    pub reads_rows: bool,
}

impl View {
    /// Whether the rows of its lists are enough to compute the view. A stored
    /// text in a text field is no obstacle then, because its row is there.
    pub fn follows_from_rows(&self) -> bool {
        self.needs.iter().all(|need| *need == Need::TextField)
    }
}

/// A list that the page can show.
#[derive(Debug)]
pub struct List {
    pub view: ViewId,
    /// The largest number of rows that `slice` calls with literals let through.
    pub bound: Option<u64>,
}

/// What a control needs before its result can show without an answer.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum Step {
    /// The browser runs the handler already.
    Predicted,
    /// The handler reads and writes only fields of the page.
    Fields,
    /// The handler reads or writes rows that it is given, or adds rows.
    Rows,
    /// One of these two, and the handler reads the time.
    Time,
    /// The handler looks for rows of a list by the value of a field. That there
    /// is none follows only from the whole list or from an index. The handler can
    /// also read the time.
    Lookup,
    /// The handler reads a whole list. It can also look for rows or read the
    /// time.
    WholeList,
    /// The control calls a handler that the parent pattern passes in.
    Passed,
    /// Only the server can run the handler.
    Server,
}

/// How much of what a control changes the browser can compute from rows. A
/// view counts as changed if it reads a list to which the handler writes, also
/// if the handler writes another field than the view shows.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum Shown {
    All,
    Part,
    None,
    /// No view of the page depends on what the handler writes.
    Unread,
    /// The parent pattern has the handler.
    Unknown,
}

/// One event of an element in a template.
#[derive(Debug)]
pub struct Control {
    pub step: Step,
    pub shown: Shown,
    /// Why the browser cannot compute the rest of what the control changes.
    pub held_by: BTreeSet<Need>,
    /// Whether the handler changes only this tab.
    pub tab: bool,
}

/// What the plan says about its page.
#[derive(Debug)]
pub struct Page {
    /// Why the page gets finished views as the root of its space.
    pub finished: BTreeSet<Finished>,
    /// Whether all views are finished because the server adds answers to
    /// requests, or because the page has an editor for shared text.
    pub joined: bool,
    pub views: BTreeMap<ViewId, View>,
    pub lists: Vec<List>,
    pub controls: Vec<Control>,
}

/// Describes the page `view` of the plan `hash`, whose lock is `lock`.
pub fn page(
    assets: &PlanAssets,
    hash: PlanHash,
    lock: &PlanLock,
    view: ViewId,
) -> HostResult<Page> {
    let asset = assets.root(hash).ok_or("Unknown plan")?;
    let verified = asset.installed.verified();
    let plan = verified.executable();
    let policy = BrowserPolicy {
        inputs: input_columns(plan, lock, &BTreeMap::new())
            .ok_or("The lock belongs to another plan")?
            .into_iter()
            .collect(),
        ..Default::default()
    };
    let subscription = BrowserSubscription {
        id: 1,
        space: vec![1; 32],
        instance: vec![2; 32],
        plan: hash,
        view,
        params: vec![],
        window: Default::default(),
    };
    let demand = Demand::new(assets, plan, subscription, &policy, false)?;
    let facts = Facts {
        plan,
        policy: &policy,
        demand: &demand,
    };
    let views: BTreeMap<_, _> = demand
        .mounted
        .iter()
        .map(|&id| (id, facts.view(id)))
        .collect();
    let mut lists = Vec::new();
    let mut controls = Vec::new();
    let mounted = |template: &&TemplateDef| demand.mounted.contains(&template.view);
    for template in plan.templates.values().filter(mounted) {
        let mut nodes = vec![&template.root];
        while let Some(node) = nodes.pop() {
            match node {
                TemplateNode::Fragment { children } => nodes.extend(children),
                TemplateNode::Element {
                    children, events, ..
                }
                | TemplateNode::Component {
                    children, events, ..
                } => {
                    nodes.extend(children);
                    controls.extend(events.iter().map(|event| facts.control(event, &views)));
                }
                TemplateNode::Guest { events, .. } => {
                    controls.extend(events.iter().map(|event| facts.control(event, &views)));
                }
                TemplateNode::List { view, .. } => lists.push(List {
                    view: *view,
                    bound: facts.bound(*view),
                }),
                TemplateNode::Text { .. }
                | TemplateNode::Hole { .. }
                | TemplateNode::Region { .. }
                | TemplateNode::Application { .. }
                | TemplateNode::MemberView { .. } => {}
            }
        }
    }
    Ok(Page {
        finished: finished(plan, demand.project_children, false).collect(),
        joined: demand.join_responses
            || demand
                .mounted
                .iter()
                .any(|view| plan.interface.text_editors.contains_key(view)),
        views,
        lists,
        controls,
    })
}

struct Facts<'a> {
    plan: &'a ExecutablePlan,
    policy: &'a BrowserPolicy,
    demand: &'a Demand,
}

/// The stored values that a handler can change.
#[derive(Default)]
struct Written {
    fields: BTreeSet<FieldUse>,
    /// The relations to which it adds rows, or from which it removes some.
    rows: BTreeSet<RelationId>,
}

impl Written {
    fn touches(&self, relation: RelationId) -> bool {
        self.rows.contains(&relation) || self.fields.iter().any(|f| f.relation == relation)
    }

    fn changes(&self, field: &FieldUse) -> bool {
        self.rows.contains(&field.relation) || self.fields.contains(field)
    }

    fn relations(&self) -> impl Iterator<Item = RelationId> {
        let fields = self.fields.iter().map(|field| field.relation);
        self.rows.iter().copied().chain(fields)
    }
}

impl Facts<'_> {
    /// Whether `relation` holds fields of the page, and not rows of a list.
    fn is_own(&self, relation: RelationId) -> bool {
        let mut fields = self.policy.inputs.values();
        fields.any(|field| field.relation == relation)
    }

    /// Whether `relation` is a reason for [`Finished::Private`].
    fn is_private(&self, relation: RelationId) -> bool {
        let mut scoped = self.plan.interface.field_scopes.keys();
        scoped.any(|field| field.relation == relation)
            || columns::limits_a_person(self.plan, &self.plan.relations[&relation])
    }

    fn inputs(&self, view: ViewId) -> BTreeSet<ViewInput> {
        dependencies(self.plan, [ViewInput::View { view }])
    }

    fn view(&self, id: ViewId) -> View {
        let plan = self.plan;
        let mut needs = BTreeSet::new();
        let mut reads_rows = false;
        for input in self.inputs(id) {
            match input {
                ViewInput::View { view } => needs.extend(self.operators(view)),
                ViewInput::Relation { relation }
                | ViewInput::BindingRelation { relation, .. }
                | ViewInput::NextExpiry { relation }
                | ViewInput::ThroughField {
                    target: relation, ..
                } => {
                    reads_rows |= !self.is_own(relation);
                    if self.is_private(relation) {
                        needs.insert(Need::Private);
                    }
                }
                ViewInput::Binding { input } => match self.policy.inputs.get(&input) {
                    Some(field) if self.is_private(field.relation) => {
                        needs.insert(Need::Private);
                    }
                    None if plan.inputs[&input].wish.is_some() => {
                        needs.insert(Need::Wish);
                    }
                    _ => {}
                },
                ViewInput::MirrorPosition { .. } => {
                    needs.insert(Need::Wish);
                }
                ViewInput::Members { .. } => {
                    needs.insert(Need::Instances);
                }
                ViewInput::Override { .. }
                | ViewInput::PolicyPosition
                | ViewInput::GrantPosition
                | ViewInput::Viewer
                | ViewInput::CurrentDate
                | ViewInput::TimeBucket { .. } => {}
            }
        }
        for template in plan.templates.values().filter(|t| t.view == id) {
            for site in client::projected::sites(&template.root) {
                if matches!(site, TemplateNode::MemberView { .. }) {
                    needs.insert(Need::Instances);
                } else if self.demand.project_children {
                    needs.insert(Need::Parts);
                }
            }
            let checked = |hole: &Hole| {
                matches!(
                    hole.sink,
                    SinkClass::InsideLink
                        | SinkClass::OutsideLink
                        | SinkClass::Title
                        | SinkClass::BlobSource
                )
            };
            if template.holes.values().any(checked) {
                needs.insert(Need::Destination);
            }
            if template.has_reviewed_event() {
                needs.insert(Need::Review);
            }
        }
        if window::needs_responses(plan, id) {
            needs.insert(Need::Response);
        }
        if plan.interface.text_editors.contains_key(&id) {
            needs.insert(Need::TextEditor);
        }
        if self.demand.text_properties.contains_key(&id) {
            needs.insert(Need::TextField);
        }
        View { needs, reads_rows }
    }

    /// The needs of the query of `view` itself.
    fn operators(&self, view: ViewId) -> BTreeSet<Need> {
        let query = &self.plan.queries[&self.plan.views[&view].query];
        let needs = query.nodes.iter().filter_map(|node| match node.operator {
            Operator::PerRow { .. }
            | Operator::PerRowRef { .. }
            | Operator::Members { .. }
            | Operator::Input { .. } => Some(Need::Instances),
            Operator::TextSearch { .. }
            | Operator::Nearest { .. }
            | Operator::IndexedSearch { .. }
            | Operator::RecomputedSearch { .. } => Some(Need::Search),
            _ => None,
        });
        let mut needs: BTreeSet<_> = needs.collect();
        let functions = query.dependencies(self.plan).functions;
        self.operations(functions, &mut |operation| {
            // The value or the role comes from an instance or a space that a
            // reference names.
            let elsewhere = match operation {
                Operation::MyRole { reference, .. } => reference.is_some(),
                // The first argument of `VIEWER_MEMBERS` is the viewer.
                Operation::Library { op, arguments, .. } => match *op {
                    LibraryOpId::SPACE_MEMBERS => !arguments.is_empty(),
                    LibraryOpId::VIEWER_MEMBERS => arguments.len() > 1,
                    op => op.member_parts().is_some(),
                },
                _ => false,
            };
            if elsewhere {
                needs.insert(Need::Instances);
            }
        });
        needs
    }

    fn bound(&self, view: ViewId) -> Option<u64> {
        let query = &self.plan.queries[&self.plan.views[&view].query];
        self.bound_at(query, query.output.node)
    }

    /// The largest number of rows that the node `id` of `query` can have.
    fn bound_at(&self, query: &QueryDef, id: NodeId) -> Option<u64> {
        match &query.nodes[id.0 as usize].operator {
            Operator::Window { from, spec } => {
                let source = self.bound_at(query, from.node);
                let own = self.length(spec);
                source.into_iter().chain(own).min()
            }
            Operator::Union { sources } => {
                let mut bounds = sources.iter().map(|edge| self.bound_at(query, edge.node));
                bounds.try_fold(0u64, |sum, bound| sum.checked_add(bound?))
            }
            Operator::Filter { from, .. }
            | Operator::Project { from, .. }
            | Operator::Sort { from, .. }
            | Operator::Distinct { from, .. }
            | Operator::FirstRows { from, .. }
            | Operator::Map {
                from,
                sub_key: None,
                ..
            } => self.bound_at(query, from.node),
            _ => None,
        }
    }

    /// The length that a `slice` with the literals in `spec` cannot exceed.
    fn length(&self, spec: &Window) -> Option<u64> {
        if spec.anchor != WindowAnchor::Slice {
            return None;
        }
        let start = match &spec.offset {
            Some(offset) => self.number(offset)?,
            None => 0.,
        };
        let length = match self.number(&spec.count) {
            // Both ends count from the same end of the list.
            Some(end) if (start < 0.) == (end < 0.) => end.trunc() - start.trunc(),
            // A negative start leaves at most so many rows up to the end.
            _ if start < 0. => -start.trunc(),
            _ => return None,
        };
        Some(length.max(0.) as u64)
    }

    fn number(&self, argument: &QueryArgument) -> Option<f64> {
        let QueryArgument::Constant { id } = argument else {
            return None;
        };
        let Constant::Value { value, .. } = self.plan.constants.get(id.0 as usize)? else {
            return None;
        };
        match value {
            Literal::Int { value } => Some(*value as f64),
            Literal::Number { value } => Some(f64::from_bits(value.bits())),
            _ => None,
        }
    }

    /// The operations of `functions` and of the functions that they call.
    fn operations(
        &self,
        functions: impl IntoIterator<Item = FunctionId>,
        visit: &mut impl FnMut(&Operation),
    ) {
        let mut pending: Vec<_> = functions.into_iter().collect();
        let mut seen = BTreeSet::new();
        while let Some(id) = pending.pop() {
            if seen.insert(id) {
                let function = &self.plan.functions[id.0 as usize];
                pending.extend(&function.calls);
                function.body.operations(visit);
            }
        }
    }

    fn written(&self, handler: &HandlerDef) -> Written {
        let effects = &handler.effects;
        let mut written = Written {
            fields: effects.writes.iter().cloned().collect(),
            rows: effects
                .creates
                .iter()
                .chain(&effects.removes)
                .copied()
                .collect(),
        };
        for (parameter, fields) in &effects.writes_through_parameters {
            let Some(input) = handler.state.get(parameter) else {
                continue;
            };
            if let Some(field) = self.policy.inputs.get(input) {
                written.fields.insert(field.clone());
                continue;
            }
            // The input refers to rows that the page does not name.
            if let TypeDef::Reference {
                kind:
                    RefKind::RowRef { row_type }
                    | RefKind::FieldRef { row_type, .. }
                    | RefKind::Writable { row_type, .. },
            } = &self.plan.types[self.plan.inputs[input].ty.0 as usize]
            {
                let relations = self.plan.relations.iter();
                let named = relations.filter(|(_, def)| def.row_type == *row_type);
                written.fields.extend(named.flat_map(|(&relation, _)| {
                    fields
                        .iter()
                        .map(move |&field| FieldUse { relation, field })
                }));
            }
        }
        written
    }

    fn reads(&self, view: ViewId, written: &Written) -> bool {
        self.inputs(view).iter().any(|input| match input {
            ViewInput::Relation { relation }
            | ViewInput::BindingRelation { relation, .. }
            | ViewInput::NextExpiry { relation }
            | ViewInput::Members {
                collection: CollectionSource::Relation { relation },
                ..
            } => written.touches(*relation),
            ViewInput::ThroughField { field, target } => {
                written.changes(field) || written.touches(*target)
            }
            ViewInput::Binding { input } => self
                .policy
                .inputs
                .get(input)
                .is_some_and(|field| written.changes(field)),
            ViewInput::Override { field } => written.changes(field),
            _ => false,
        })
    }

    fn control(
        &self,
        (name, event): (&Text, &EventBinding),
        views: &BTreeMap<ViewId, View>,
    ) -> Control {
        // Only the server can check that a file was uploaded.
        let files = name.index_key() == b"cf-files";
        let (EventBindingTarget::Handler { handler: id }
        | EventBindingTarget::Reviewed { handler: id, .. }) = &event.target
        else {
            let step = match event.prediction {
                Prediction::ConfirmedOnly => Step::Passed,
                _ => Step::Predicted,
            };
            return Control {
                step,
                shown: Shown::Unknown,
                held_by: BTreeSet::new(),
                tab: false,
            };
        };
        let handler = &self.plan.handlers[id];
        let written = self.written(handler);
        let affected = views.iter().filter(|(id, _)| self.reads(**id, &written));
        let (rows, held): (Vec<&View>, Vec<_>) = affected
            .map(|(_, view)| view)
            .partition(|view| view.follows_from_rows());
        let shown = match (rows.is_empty(), held.is_empty()) {
            (true, true) => Shown::Unread,
            (false, true) => Shown::All,
            (true, false) => Shown::None,
            (false, false) => Shown::Part,
        };
        let mut held_by: BTreeSet<_> = held.iter().flat_map(|view| &view.needs).copied().collect();
        held_by.remove(&Need::TextField);
        let mut relations = written.relations().peekable();
        Control {
            step: if files {
                Step::Server
            } else {
                self.step(*id, handler, event, &written)
            },
            shown,
            held_by,
            tab: relations.peek().is_some()
                && relations.all(|id| self.plan.relations[&id].scope == Scope::PerSession),
        }
    }

    fn step(
        &self,
        id: HandlerId,
        handler: &HandlerDef,
        event: &EventBinding,
        written: &Written,
    ) -> Step {
        if event.prediction != Prediction::ConfirmedOnly {
            return Step::Predicted;
        }
        let plan = self.plan;
        let effects = &handler.effects;
        let reads = &effects.reads;
        let mut server = matches!(event.target, EventBindingTarget::Reviewed { .. })
            || plan.interface.reviewed_writers.contains(&id)
            || plan.field_actions(id).next().is_some()
            || plan.interface.owner_handlers.contains(&id)
            || plan.interface.trusted_actions.contains_key(&id)
            || plan.interface.event_floors.contains_key(&id)
            || plan.interface.member_requirements.contains_key(&id)
            || handler.state.values().any(|input| {
                let input = &plan.inputs[input];
                input.wish.is_some() || input.requires_integrity.is_some()
            })
            || !effects.sends.is_empty()
            || !effects.effects.is_empty()
            || !effects.creates_instances.is_empty()
            || effects.context.contains(&ContextValue::Random)
            || effects.context.contains(&ContextValue::SessionKey);
        let mut whole = false;
        let mut row = !effects.creates.is_empty() || !effects.removes.is_empty();
        let mut lookup = false;
        self.operations([handler.function], &mut |operation| match operation {
            Operation::Library { op, .. } => {
                server |= BootstrapLibraryOp::server_only(op.0);
            }
            Operation::OutputRead { .. } => server = true,
            Operation::RowSeek { .. } => lookup = true,
            Operation::RowScan { .. }
            | Operation::CollectionRead { .. }
            | Operation::QueryRef { .. }
            | Operation::TextSearch { .. }
            | Operation::Nearest { .. }
            | Operation::SearchRanks { .. } => whole = true,
            Operation::Query { query, .. } => {
                whole |= !plan.queries[query].reads_presence();
            }
            Operation::CollectionPointRead { .. }
            | Operation::RowResolve { .. }
            | Operation::RowRemove { .. }
            | Operation::CollectionAppend { .. }
            | Operation::CollectionInsert { .. }
            | Operation::CollectionMove { .. }
            | Operation::CollectionRemove { .. } => row = true,
            _ => {}
        });
        let read = reads.fields.iter().map(|field| field.relation);
        row |= read
            .chain(written.relations())
            .any(|relation| !self.is_own(relation));
        if server {
            Step::Server
        } else if whole {
            Step::WholeList
        } else if lookup {
            Step::Lookup
        } else if effects.context.contains(&ContextValue::Time) {
            Step::Time
        } else if row {
            Step::Rows
        } else {
            Step::Fields
        }
    }
}

#[cfg(test)]
mod tests;
