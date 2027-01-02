//! Reports how the server delivers the page of a compiled pattern, and what
//! the controls of the pattern need before their results can show without an
//! answer. Everything here follows from the plan and its lock. How many rows a
//! list has does not, so the facts name a bound only where the author wrote it.
//! Nor does it follow whether a person may read every row, so what the facts say
//! about rows is the most that is possible.
//!
//! A pattern that the page embeds has a plan of its own. Its views and controls
//! are not among the facts about the page.

use super::holds::{Written, embeds};
use super::{
    demand::{Abilities, Demand, dependencies, finished},
    *,
};
use crate::directory::application::input_columns;
use commonfabric_core_compiler::{PlanLock, needs::needs as functions_need};

pub use super::demand::Finished;

/// What keeps a view from being computed in the browser, once the browser has
/// the stored rows that the view reads.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum Need {
    /// The view, or one that it reads, looks something up in another space.
    Wish,
    /// It reads other instances.
    Instances,
    /// It shows another pattern, which the browser draws with the values that
    /// this view gives it.
    Parts,
    /// It shows a view of another instance, or a pattern that the server draws.
    Mounts,
    /// It reads a list that each person has for themselves.
    Own,
    /// It searches a text or by similarity.
    Search,
    /// It reads the answer to a request.
    Response,
    /// It reads a relation for which the page has [`Finished::Private`]. Other
    /// rows can have labels of their own.
    Private,
    /// It shows a file, such as an image.
    File,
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
    /// Whether the browser computes the view, as long as its rows are few and
    /// the person may read all of them.
    pub local: bool,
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

impl Shown {
    /// Sums up whether the browser can compute each view that changes.
    fn of(views: impl Iterator<Item = bool>) -> Self {
        let all: BTreeSet<_> = views.collect();
        match (all.contains(&true), all.contains(&false)) {
            (false, false) => Shown::Unread,
            (true, false) => Shown::All,
            (false, true) => Shown::None,
            (true, true) => Shown::Part,
        }
    }
}

/// One event of an element in a template.
#[derive(Debug)]
pub struct Control {
    pub step: Step,
    pub shown: Shown,
    /// How much of it the browser computes with the views that it has now.
    pub local: Shown,
    /// Why the browser cannot compute the rest of what the control changes.
    pub held_by: BTreeSet<Need>,
    /// Whether the handler changes only this tab.
    pub tab: bool,
    /// Whether the page can show a text of the author until the answer. The
    /// control names a group and the text, and some output of the page names a
    /// group. The names are values of rows, so the plan does not say whether
    /// they are the same.
    pub preview: bool,
}

impl Control {
    /// Whether the browser could show the whole result if it could also compute
    /// the views that have one of `computed` as their only needs.
    pub fn follows_with(&self, computed: &[Need]) -> bool {
        self.held_by.iter().all(|need| computed.contains(need))
    }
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
    let abilities = Abilities {
        computed_views: true,
        computed_links: true,
        looked_up_values: true,
        removed_rows: true,
        ..Default::default()
    };
    let demand = Demand::new(assets, plan, subscription, &policy, false, abilities)?;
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
    let has = |attributes: &PlanTable<Text, Attribute>, name: &str| {
        attributes.contains_key(&Text::from(name))
    };
    let mut templates = plan.templates.values().filter(mounted);
    let has_output = templates.any(|template| {
        let mut nodes = vec![&template.root];
        while let Some(node) = nodes.pop() {
            match node {
                TemplateNode::Element {
                    attributes,
                    children,
                    ..
                } => {
                    if has(attributes, "data-pending-output") {
                        return true;
                    }
                    nodes.extend(children);
                }
                TemplateNode::Fragment { children } | TemplateNode::Component { children, .. } => {
                    nodes.extend(children);
                }
                _ => {}
            }
        }
        false
    });
    for template in plan.templates.values().filter(mounted) {
        let mut nodes = vec![&template.root];
        while let Some(node) = nodes.pop() {
            match node {
                TemplateNode::Fragment { children } => nodes.extend(children),
                TemplateNode::Element {
                    tag,
                    children,
                    events,
                    attributes,
                }
                | TemplateNode::Component {
                    component: tag,
                    children,
                    events,
                    properties: attributes,
                } => {
                    nodes.extend(children);
                    let preview = has_output
                        && matches!(tag.index_key(), b"button" | b"cf-textarea")
                        && has(attributes, "data-pending-group")
                        && has(attributes, "data-pending-text");
                    controls.extend(events.iter().map(|event| Control {
                        preview,
                        ..facts.control(event, &views)
                    }));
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
        finished: finished(
            plan,
            &policy,
            demand.project_children,
            demand.reads_members,
            false,
        )
        .collect(),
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
            || self.is_own(relation)
                && columns::requires_evidence(self.plan, &self.plan.relations[&relation])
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
                    let list = !self.is_own(relation);
                    reads_rows |= list;
                    if list && plan.relations[&relation].scope == Scope::PerUser {
                        needs.insert(Need::Own);
                    }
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
        if embeds(plan, id) {
            needs.insert(if self.demand.project_children {
                Need::Mounts
            } else {
                Need::Parts
            });
        }
        for template in plan.templates.values().filter(|t| t.view == id) {
            let mut holes = template.holes.values();
            if holes.any(|hole| hole.sink == SinkClass::BlobSource) || template.root.gives_files() {
                needs.insert(Need::File);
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
        View {
            needs,
            reads_rows,
            local: self.demand.holds.contains(id) || !self.demand.remote.contains(&id),
        }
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
        let functions = functions_need(self.plan, functions);
        if functions.elsewhere || functions.members {
            needs.insert(Need::Instances);
        }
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
            Some(offset) => self.number(offset).map(f64::trunc),
            None => Some(0.),
        };
        let length = match (start, self.number(&spec.count).map(f64::trunc)) {
            // Both ends count from the same end of the list.
            (Some(start), Some(end)) if (start < 0.) == (end < 0.) => end - start,
            (Some(start), Some(end)) if start < 0. => (-start).min(end),
            (Some(start), _) if start < 0. => -start,
            (_, Some(end)) if end >= 0. => end,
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
                local: Shown::Unknown,
                held_by: BTreeSet::new(),
                tab: false,
                preview: false,
            };
        };
        let handler = &self.plan.handlers[id];
        let written = Written::of(self.plan, self.policy, handler);
        let affected = views
            .iter()
            .filter(|(id, _)| written.affects(self.plan, self.policy, **id));
        let affected: Vec<&View> = affected.map(|(_, view)| view).collect();
        let shown = Shown::of(affected.iter().map(|view| view.follows_from_rows()));
        let local = Shown::of(affected.iter().map(|view| view.local));
        let held = affected.iter().filter(|view| !view.follows_from_rows());
        let mut held_by: BTreeSet<_> = held.flat_map(|view| &view.needs).copied().collect();
        held_by.remove(&Need::TextField);
        let mut relations = written.relations().peekable();
        Control {
            step: if files {
                Step::Server
            } else {
                self.step(*id, handler, event, &written)
            },
            shown,
            local,
            held_by,
            tab: relations.peek().is_some()
                && relations.all(|id| self.plan.relations[&id].scope == Scope::PerSession),
            preview: false,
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
        let server = matches!(event.target, EventBindingTarget::Reviewed { .. })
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
        let needs = functions_need(plan, [handler.function]);
        let read = reads.fields.iter().map(|field| field.relation);
        let row = needs.row
            || !effects.creates.is_empty()
            || !effects.removes.is_empty()
            || read
                .chain(written.relations())
                .any(|relation| !self.is_own(relation));
        if server || needs.server || needs.elsewhere || needs.members {
            Step::Server
        } else if needs.whole_list {
            Step::WholeList
        } else if needs.lookup {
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
