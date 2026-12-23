//! Decides from a compiled plan what the page's part of an event can hold.
//!
//! A page sends the event's argument and the session's fields without the
//! labels of the data that they are made from. A call takes data to another
//! space with its label, so the host has to know whether the page can have
//! put data of its own space there. The analysis follows the templates and the
//! function of each view. It counts every form that it does not model as such
//! data, so a label can be added without need but is never missing.

use std::collections::{BTreeMap, BTreeSet};

use commonfabric_core_ir::plan::*;

use super::receiver::{Source, references, used_inputs, written_relation};

/// What an event's argument can hold besides constants, values that the acting
/// person supplied, their identity and the event's time.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Supply {
    /// Data that the page's own space stores.
    pub stored: bool,
    /// The inputs that name the instances whose exports it can hold, or whose
    /// presence it can depend on.
    pub exports: BTreeSet<InputId>,
}

/// The parts of an event that a page sends to a handler.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Page {
    pub argument: Supply,
    /// Whether the session's fields can hold anything but supplied values.
    pub session_stored: bool,
}

/// Returns what a page can send to `handler`. `bound` names the inputs whose
/// values the instance was created with.
pub fn page(
    plan: &ExecutablePlan,
    handler: HandlerId,
    bound: impl IntoIterator<Item = InputId>,
) -> Page {
    let conditions = conditions(plan);
    let analysis = |session| Analysis {
        plan,
        conditions: &conditions,
        session,
    };
    let Some(def) = plan.handlers.get(&handler) else {
        return Page {
            argument: Supply::stored(),
            session_stored: true,
        };
    };
    // A session field holds only supplied values if the instance was created
    // without one, and every handler that writes one stores only supplied
    // values, assuming the same of what it reads. Which stored references are
    // set is data of the space, except for the one that the call itself names.
    let given = bound.into_iter().any(|input| {
        let input = plan.inputs.get(&input);
        input.is_none_or(|input| input.scope == Some(Scope::PerSession))
    });
    let called = references(plan, def);
    let one = called.len() <= 1;
    let session = !given && one && analysis(true).supplies_session(&called);
    let mut argument = analysis(session).argument(handler, def);
    argument.stored |= !one && called.iter().any(Source::is_event);
    Page {
        argument,
        session_stored: !session,
    }
}

impl Supply {
    fn stored() -> Self {
        Self {
            stored: true,
            ..Self::default()
        }
    }

    fn is_empty(&self) -> bool {
        !self.stored && self.exports.is_empty()
    }
}

/// The arms of the regions around a template, by the column that selects each.
type Conditions = BTreeMap<TemplateId, Vec<(FieldId, u32)>>;

/// The position of an instruction in a function's nested blocks.
type Site = Vec<u32>;

struct Analysis<'a> {
    plan: &'a ExecutablePlan,
    conditions: &'a Conditions,
    /// Whether every session field holds only supplied values.
    session: bool,
}

/// Where a value in a view's function can come from.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
struct Origin {
    saved: bool,
    /// The inputs whose instances supplied an export or decided the value.
    exports: BTreeSet<InputId>,
    /// The inputs this value can be an instance reference from.
    handles: BTreeSet<InputId>,
    /// The instruction that produced the value, if it has only one.
    site: Option<Site>,
    parts: Parts,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
enum Parts {
    #[default]
    Whole,
    Record(BTreeMap<u32, Origin>),
    /// An array with one element, which is how a view returns its only row.
    Single(Box<Origin>),
}

impl Origin {
    fn saved() -> Self {
        Self {
            saved: true,
            ..Self::default()
        }
    }

    /// Adds what a value computed from `other` depends on.
    fn depend(&mut self, other: &Self) {
        self.saved |= other.saved || !other.handles.is_empty();
        self.exports.extend(&other.exports);
        match &other.parts {
            Parts::Whole => {}
            Parts::Record(fields) => fields.values().for_each(|f| self.depend(f)),
            Parts::Single(element) => self.depend(element),
        }
    }

    /// Marks every part of a value that a condition selected.
    fn select(&mut self, condition: &Self) {
        self.saved |= condition.saved || !condition.handles.is_empty();
        self.exports.extend(&condition.exports);
        match &mut self.parts {
            Parts::Whole => {}
            Parts::Record(fields) => fields.values_mut().for_each(|f| f.select(condition)),
            Parts::Single(element) => element.select(condition),
        }
    }

    /// Combines the values that two paths produce.
    fn merge(self, other: Self) -> Self {
        let parts = match (self.parts, other.parts) {
            (Parts::Whole, Parts::Whole) => Parts::Whole,
            (Parts::Record(mut left), Parts::Record(right)) if left.keys().eq(right.keys()) => {
                for (key, value) in right {
                    let field = left.remove(&key).expect("equal keys");
                    left.insert(key, field.merge(value));
                }
                Parts::Record(left)
            }
            (Parts::Single(left), Parts::Single(right)) => {
                Parts::Single(Box::new(left.merge(*right)))
            }
            _ => return Self::saved(),
        };
        let mut exports = self.exports;
        exports.extend(other.exports);
        let mut handles = self.handles;
        handles.extend(other.handles);
        Self {
            saved: self.saved || other.saved,
            exports,
            handles,
            site: None,
            parts,
        }
    }

    fn field(&self, field: u32) -> Self {
        match &self.parts {
            Parts::Record(fields) => fields.get(&field).cloned().unwrap_or_else(Self::saved),
            Parts::Whole if !self.saved && self.exports.is_empty() && self.handles.is_empty() => {
                Self::default()
            }
            _ => Self::saved(),
        }
    }
}

/// Finds the arms that lead to each template. A template that several paths
/// reach, or that no view of this plan reaches, has none.
fn conditions(plan: &ExecutablePlan) -> Conditions {
    fn walk<'a>(
        plan: &'a ExecutablePlan,
        node: &'a TemplateNode,
        template: &TemplateDef,
        path: &[(FieldId, u32)],
        pending: &mut Vec<(TemplateId, Vec<(FieldId, u32)>)>,
    ) {
        match node {
            TemplateNode::Region {
                selector,
                arms,
                default,
            } => {
                for (&arm, &id) in arms.iter() {
                    let mut path = path.to_vec();
                    match (
                        template.holes.get(selector),
                        plan.templates
                            .get(&id)
                            .is_some_and(|t| t.view == template.view),
                    ) {
                        (Some(hole), true) => path.push((hole.field, arm)),
                        _ => path.clear(),
                    }
                    pending.push((id, path));
                }
                pending.extend(default.map(|id| (id, vec![])));
            }
            TemplateNode::List { item, .. } => pending.push((*item, vec![])),
            TemplateNode::Element { children, .. }
            | TemplateNode::Component { children, .. }
            | TemplateNode::Fragment { children } => children
                .iter()
                .for_each(|child| walk(plan, child, template, path, pending)),
            _ => {}
        }
    }
    let mut found = Conditions::new();
    let mut pending: Vec<_> = plan
        .views
        .values()
        .filter_map(|view| view.template.map(|id| (id, vec![])))
        .collect();
    while let Some((id, path)) = pending.pop() {
        let path = match found.get(&id) {
            None => path,
            Some(known) if known.is_empty() => continue,
            Some(_) => vec![],
        };
        found.insert(id, path.clone());
        if let Some(template) = plan.templates.get(&id) {
            walk(plan, &template.root, template, &path, &mut pending);
        }
    }
    found
}

/// Whether the value that an event of a control sends can only come from what
/// the control shows and what the person enters. Others can also take it from
/// the page's address or from a guest's code.
fn enters(node: &TemplateNode, event: &Text) -> bool {
    let (TemplateNode::Element { tag, .. } | TemplateNode::Component { component: tag, .. }) = node
    else {
        return false;
    };
    matches!(
        (tag.index_key(), event.index_key()),
        (_, b"click")
            | (b"input" | b"textarea" | b"select", b"input" | b"change")
            | (b"form" | b"cf-submit-input", b"submit")
            | (
                b"cf-input" | b"cf-textarea",
                b"cf-input" | b"cf-change" | b"cf-keydown" | b"cf-submit"
            )
            | (b"cf-checkbox", b"cf-change")
            | (b"cf-select", b"cf-change" | b"change")
            | (b"cf-message-input", b"cf-send")
            | (b"cf-tabs", b"cf-change")
            | (b"cf-collapsible", b"cf-toggle")
    )
}

impl Analysis<'_> {
    /// Whether a handler stores only supplied values, whatever it writes.
    fn supplies(&self, id: HandlerId, def: &HandlerDef) -> bool {
        !self.internal(id) && self.reads_supplied(def) && self.argument(id, def).is_empty()
    }

    /// Whether everything the handler reads, apart from its event, is supplied.
    fn reads_supplied(&self, def: &HandlerDef) -> bool {
        let effects = &def.effects;
        let reads = &effects.reads;
        let state = |parameter, field| {
            def.state
                .get(parameter)
                .is_some_and(|input| self.supplied_input(*input, field))
        };
        // The body can use an input's value without a declared read.
        let Some(inputs) = used_inputs(self.plan, def) else {
            return false;
        };
        if !reads.relations.is_empty()
            || !reads.queries.is_empty()
            || !reads.fields.iter().all(|f| self.session_field(f.relation))
            || !reads
                .inputs
                .iter()
                .copied()
                .chain(inputs)
                .all(|input| self.supplied_state(input))
            || !reads
                .through_parameters
                .iter()
                .all(|(parameter, fields)| fields.iter().all(|&f| state(parameter, Some(f))))
            || effects
                .context
                .iter()
                .any(|c| matches!(c, ContextValue::Owner | ContextValue::SessionKey))
        {
            return false;
        }
        let mut functions = vec![def.function];
        let mut seen = BTreeSet::new();
        while let Some(id) = functions.pop() {
            if !seen.insert(id) {
                continue;
            }
            let Some(function) = self.plan.functions.get(id.0 as usize) else {
                return false;
            };
            functions.extend(function.calls.iter().copied());
            if function.body.contains_op(|op| match op {
                Operation::MyRole { .. } | Operation::ReasonOf { .. } => true,
                Operation::Library { op, .. } => !is_pure(*op),
                _ => false,
            }) {
                return false;
            }
        }
        true
    }

    /// Whether the value a handler receives for an input is not saved data.
    /// [`references`] covers an instance, and the declared reads cover the
    /// fields behind a writable reference.
    fn supplied_state(&self, input: InputId) -> bool {
        self.plan
            .inputs
            .get(&input)
            .is_some_and(|def| self.is_instance(def.ty))
            || written_relation(self.plan, input).is_some()
            || self.supplied_input(input, None)
    }

    /// Whether the plan itself sends the handler events, besides a page.
    fn internal(&self, id: HandlerId) -> bool {
        self.plan.rules.values().any(|rule| rule.handler == id)
            || self.plan.effects.values().any(|e| e.receiver == id)
            || self.plan.handlers.values().any(|other| {
                let sends = &other.effects.sends;
                sends.contains(&EventTarget::Handler { handler: id })
                    || sends
                        .iter()
                        .any(|s| matches!(s, EventTarget::VerbParameter { .. }))
            })
    }

    /// What the plan's templates can put in the argument of a page's event
    /// for `id`. A session that sends the event otherwise supplies it.
    fn argument(&self, id: HandlerId, def: &HandlerDef) -> Supply {
        let Some(TypeDef::Row { fields }) = self.plan.types.get(def.argument_row_type.0 as usize)
        else {
            return Supply::stored();
        };
        // [`page`] covers the instances that an argument names.
        let values: Vec<_> = fields
            .iter()
            .filter(|(_, field)| !self.is_instance(field.ty))
            .map(|(&field, _)| field)
            .collect();
        if values.is_empty() {
            return Supply::default();
        }
        if self.lends(id) {
            return Supply::stored();
        }
        let mut supply = Supply::default();
        self.bindings(&mut |template, node, event, binding| {
            let found = match &binding.target {
                EventBindingTarget::Handler { handler }
                | EventBindingTarget::Reviewed { handler, .. }
                    if *handler == id =>
                {
                    self.binding(template, node, event, binding, &values)
                }
                // The template's context can resolve this to any handler.
                EventBindingTarget::VerbRef { .. } => {
                    let values: Vec<_> = binding.arguments.keys().copied().collect();
                    self.binding(template, node, event, binding, &values)
                }
                _ => return,
            };
            supply.stored |= found.stored;
            supply.exports.extend(found.exports);
        });
        supply
    }

    /// Whether the plan passes a verb for `id` to a nested component or to an
    /// instance that a handler creates. Their plans decide what sends it.
    fn lends(&self, id: HandlerId) -> bool {
        fn names(binding: &Binding, id: HandlerId) -> bool {
            match binding {
                Binding::Verb { handler, state } => {
                    *handler == id || state.values().any(|binding| names(binding, id))
                }
                Binding::Query { captured, .. } => {
                    captured.values().any(|binding| names(binding, id))
                }
                _ => false,
            }
        }
        let mut captures = self.plan.interface.verb_captures.values();
        captures.any(|captures| captures.values().any(|c| c.handler == id))
            || self.passes(&|binding| names(binding, id))
    }

    /// Whether the plan passes a session field to a nested component that can
    /// write it.
    fn lends_session(&self) -> bool {
        let plan = self.plan;
        let session = |relation: Option<&RelationDef>| {
            relation.is_none_or(|relation| relation.scope == Scope::PerSession)
        };
        let writable = |ty: TypeId| {
            let ty = match plan.types.get(ty.0 as usize) {
                Some(TypeDef::Optional { value }) => plan.types.get(value.0 as usize),
                ty => ty,
            };
            let Some(TypeDef::Reference { kind }) = ty else {
                return ty.is_none();
            };
            matches!(
                kind,
                RefKind::Writable { .. } | RefKind::FieldRef { .. } | RefKind::Collection { .. }
            )
        };
        // A column's type is that of a field in some view's row.
        let column = std::cell::LazyCell::new(|| {
            plan.views
                .values()
                .any(|view| match plan.types.get(view.row_type.0 as usize) {
                    Some(TypeDef::Row { fields }) => fields.values().any(|f| writable(f.ty)),
                    _ => true,
                })
        });
        self.passes(&|binding| match binding {
            Binding::Input { input } => match written_relation(plan, *input) {
                Some(relation) => session(Some(relation)),
                None => plan.inputs.get(input).is_none_or(|def| writable(def.ty)),
            },
            Binding::Collection { relation } => session(plan.relations.get(relation)),
            Binding::FieldRef { .. } => true,
            Binding::Column { .. } => *column,
            Binding::Compute { function } => {
                let function = plan.functions.get(function.0 as usize);
                let signature = function.and_then(|f| plan.types.get(f.signature.0 as usize));
                match signature {
                    Some(TypeDef::Signature { result, .. }) => writable(*result),
                    _ => true,
                }
            }
            // A lent verb writes its own plan's fields.
            Binding::Verb { .. }
            | Binding::Constant { .. }
            | Binding::Query { .. }
            | Binding::Output { .. } => false,
        })
    }

    /// Whether the plan passes a binding that meets `test` to a nested
    /// component.
    fn passes(&self, test: &dyn Fn(&Binding) -> bool) -> bool {
        let mut pending: Vec<_> = self.plan.templates.values().map(|t| &t.root).collect();
        while let Some(node) = pending.pop() {
            match node {
                TemplateNode::Application { bindings, .. } if bindings.values().any(test) => {
                    return true;
                }
                TemplateNode::Element { children, .. }
                | TemplateNode::Component { children, .. }
                | TemplateNode::Fragment { children } => pending.extend(children),
                _ => {}
            }
        }
        let mut sites = self.plan.sub_plans.values();
        sites.any(|site| site.bindings.values().any(test))
    }

    /// Visits every event that a template of this plan can send.
    fn bindings(&self, visit: &mut dyn FnMut(TemplateId, &TemplateNode, &Text, &EventBinding)) {
        for (&id, template) in self.plan.templates.iter() {
            let mut pending = vec![&template.root];
            while let Some(node) = pending.pop() {
                let (events, children) = match node {
                    TemplateNode::Element {
                        events, children, ..
                    }
                    | TemplateNode::Component {
                        events, children, ..
                    } => (Some(events), children.as_slice()),
                    TemplateNode::Guest { events, .. } => (Some(events), &[][..]),
                    TemplateNode::Fragment { children } => (None, children.as_slice()),
                    _ => (None, &[][..]),
                };
                pending.extend(children);
                for (event, binding) in events.into_iter().flatten() {
                    visit(id, node, event, binding);
                }
            }
        }
    }

    fn binding(
        &self,
        id: TemplateId,
        node: &TemplateNode,
        event: &Text,
        binding: &EventBinding,
        values: &[FieldId],
    ) -> Supply {
        let row = std::cell::OnceCell::new();
        let row = || row.get_or_init(|| self.row(id));
        let mut value = Origin::default();
        for field in values {
            let origin = match binding.arguments.get(field) {
                None | Some(EventArgument::Constant { .. }) => continue,
                Some(EventArgument::Column { field }) => row().field(field.0),
                Some(EventArgument::Payload { .. }) if enters(node, event) => {
                    self.payload(id, node, row())
                }
                Some(
                    EventArgument::Payload { .. }
                    | EventArgument::Compute { .. }
                    | EventArgument::Handle { .. }
                    | EventArgument::GuestRow { .. },
                ) => Origin::saved(),
            };
            value.depend(&origin);
        }
        Supply {
            stored: value.saved,
            exports: value.exports,
        }
    }

    /// An event can return whatever its control displays, so a control that
    /// shows saved data does not supply a value.
    fn payload(&self, id: TemplateId, node: &TemplateNode, row: &Origin) -> Origin {
        let mut shown = Origin::default();
        let mut pending = vec![node];
        let template = &self.plan.templates[&id];
        let mut show = |hole: HoleId| match template.holes.get(&hole) {
            Some(hole) => shown.depend(&row.field(hole.field.0)),
            None => shown.saved = true,
        };
        while let Some(node) = pending.pop() {
            match node {
                TemplateNode::Text { .. } => {}
                TemplateNode::Hole { hole } => show(*hole),
                TemplateNode::Element {
                    attributes,
                    children,
                    ..
                }
                | TemplateNode::Component {
                    properties: attributes,
                    children,
                    ..
                } => {
                    attributes
                        .values()
                        .filter_map(Attribute::hole)
                        .for_each(&mut show);
                    pending.extend(children);
                }
                TemplateNode::Fragment { children } => pending.extend(children),
                _ => return Origin::saved(),
            }
        }
        shown
    }

    /// Whether every write of a session field stores only supplied values, and
    /// depends on no stored reference except those in `called`.
    fn supplies_session(&self, called: &BTreeSet<Source>) -> bool {
        let plan = self.plan;
        if self.lends_session() || plan.relations.values().any(RelationDef::presence) {
            return false;
        }
        // A reference is never a supplied value, so a field that holds one
        // needs no check of what writes it.
        let value = |relation: Option<&RelationDef>, field: &FieldId| {
            relation.is_none_or(|relation| {
                relation.scope == Scope::PerSession && !self.holds_instance(relation, *field)
            })
        };
        let writes = |def: &HandlerDef| {
            let effects = &def.effects;
            effects
                .writes
                .iter()
                .any(|f| value(plan.relations.get(&f.relation), &f.field))
                || effects.creates.iter().any(|relation| {
                    plan.relations
                        .get(relation)
                        .is_none_or(|r| r.scope == Scope::PerSession)
                })
                || effects
                    .writes_through_parameters
                    .iter()
                    .any(|(parameter, fields)| {
                        let input = def.state.get(parameter);
                        let relation = input.and_then(|&input| written_relation(plan, input));
                        fields.iter().any(|field| value(relation, field))
                    })
        };
        let known = |def| {
            let mut found = references(plan, def).into_iter();
            found.all(|source| !source.is_event() && called.contains(&source))
        };
        let mut supplied = plan
            .handlers
            .iter()
            .filter(|(_, def)| writes(def))
            .all(|(&id, def)| known(def) && self.supplies(id, def));
        self.bindings(&mut |template, node, event, binding| {
            if matches!(binding.target, EventBindingTarget::FieldRef { .. }) {
                let values: Vec<_> = binding.arguments.keys().copied().collect();
                supplied &= self
                    .binding(template, node, event, binding, &values)
                    .is_empty();
            }
        });
        supplied
    }

    fn session_field(&self, relation: RelationId) -> bool {
        self.session
            && self
                .plan
                .relations
                .get(&relation)
                .is_some_and(|r| r.scope == Scope::PerSession)
    }

    /// Whether an input holds a supplied session value. A `field` read through
    /// a reference can also hold an instance, which a call never carries.
    fn supplied_input(&self, input: InputId, field: Option<FieldId>) -> bool {
        let Some(def) = self.plan.inputs.get(&input) else {
            return false;
        };
        if def.wish.is_some() {
            return false;
        }
        if let Some(relation) = written_relation(self.plan, input) {
            return field.is_some_and(|field| self.holds_instance(relation, field))
                || self.session && relation.scope == Scope::PerSession;
        }
        self.session && def.kind == InputKind::Value && def.scope == Some(Scope::PerSession)
    }

    fn holds_instance(&self, relation: &RelationDef, field: FieldId) -> bool {
        let field = relation.fields.get(&field);
        field.is_some_and(|field| self.is_instance(field.ty.ty))
    }

    fn is_instance(&self, ty: TypeId) -> bool {
        match self.plan.types.get(ty.0 as usize) {
            Some(TypeDef::Reference {
                kind: RefKind::Instance { .. },
            }) => true,
            Some(TypeDef::Optional { value }) => self.is_instance(*value),
            _ => false,
        }
    }

    /// Traces the row of the view that `template` displays.
    fn row(&self, template: TemplateId) -> Origin {
        let Some(view) = self
            .plan
            .templates
            .get(&template)
            .and_then(|t| self.plan.views.get(&t.view))
        else {
            return Origin::saved();
        };
        let mut known = BTreeMap::new();
        let trace = |known: &BTreeMap<Site, u32>| {
            self.view(view, known)
                .map_or_else(Origin::saved, |origin| match origin.parts {
                    Parts::Single(row) if !origin.saved => *row,
                    _ => origin,
                })
        };
        // The outer regions come first. Each one can expose the site of the
        // next selector.
        for (selector, arm) in self.conditions.get(&template).into_iter().flatten() {
            if let Some(site) = trace(&known).field(selector.0).site {
                known.insert(site, *arm);
            }
        }
        trace(&known)
    }

    fn view(&self, view: &ViewDef, known: &BTreeMap<Site, u32>) -> Option<Origin> {
        let query = self.plan.queries.get(&view.query)?;
        let argument = |argument: &QueryArgument| match argument {
            QueryArgument::Constant { .. } => Origin::default(),
            QueryArgument::Parameter { id } => query
                .parameters
                .iter()
                .find(|p| p.id == *id)
                .map_or_else(Origin::saved, |p| self.parameter(p)),
            _ => Origin::saved(),
        };
        let mut node = query.output.node;
        loop {
            let (function, parameters) = match &query.nodes.get(node.0 as usize)?.operator {
                Operator::Window { from, .. }
                | Operator::Sort { from, .. }
                | Operator::Filter { from, .. } => {
                    node = from.node;
                    continue;
                }
                Operator::ApplyWithArguments {
                    sources,
                    arguments,
                    function,
                    ..
                } => (
                    *function,
                    sources
                        .iter()
                        .map(|_| Origin::saved())
                        .chain(arguments.iter().map(argument))
                        .collect(),
                ),
                Operator::Map {
                    function,
                    sub_key: None,
                    ..
                } => (*function, vec![Origin::saved()]),
                _ => return None,
            };
            return self.call(function, parameters, known);
        }
    }

    fn parameter(&self, parameter: &Parameter) -> Origin {
        match parameter.source {
            ParameterSource::Viewer
            | ParameterSource::CurrentDate
            | ParameterSource::TimeBucket { .. } => Origin::default(),
            ParameterSource::Input { input }
                if self.is_instance(parameter.ty)
                    && self
                        .plan
                        .inputs
                        .get(&input)
                        .is_some_and(|def| def.wish.is_none()) =>
            {
                Origin {
                    handles: [input].into(),
                    ..Default::default()
                }
            }
            ParameterSource::Input { input } if self.supplied_input(input, None) => {
                Origin::default()
            }
            _ => Origin::saved(),
        }
    }

    /// Traces the result of a function that returns only at its end.
    fn call(
        &self,
        function: FunctionId,
        parameters: Vec<Origin>,
        known: &BTreeMap<Site, u32>,
    ) -> Option<Origin> {
        let body = &self.plan.functions.get(function.0 as usize)?.body;
        if body.parameters.len() != parameters.len() {
            return None;
        }
        let parameters = parameters
            .into_iter()
            .enumerate()
            .map(|(index, origin)| Origin {
                site: Some(vec![u32::MAX, index as u32]),
                ..origin
            })
            .collect();
        self.block(body, parameters, &mut vec![], known, true)?.1
    }

    /// Traces a block. The result is `None` for a form that is not modeled,
    /// and its value is `None` if the block ends in a fault.
    fn block(
        &self,
        block: &Block,
        mut values: Vec<Origin>,
        site: &mut Site,
        known: &BTreeMap<Site, u32>,
        outer: bool,
    ) -> Option<(bool, Option<Origin>)> {
        for (index, instruction) in block.instructions.iter().enumerate() {
            site.push(index as u32);
            let result = self.operation(&instruction.operation, &values, site, known);
            site.pop();
            let result = result?;
            if instruction.result.is_some() {
                values.push(result);
            }
        }
        let value = |id: &ValueId| values.get(id.0 as usize).cloned();
        match &block.exit {
            Exit::Yield { value: Some(id) } if !outer => Some((true, Some(value(id)?))),
            Exit::Return { value: Some(id) } if outer => Some((true, Some(value(id)?))),
            Exit::Fault { .. } | Exit::InvalidValue => Some((false, None)),
            _ => None,
        }
    }

    fn arm(
        &self,
        arm: &Arm,
        index: u32,
        values: &[Origin],
        site: &mut Site,
        known: &BTreeMap<Site, u32>,
    ) -> Option<Option<Origin>> {
        let arguments = arm
            .arguments
            .iter()
            .map(|id| values.get(id.0 as usize).cloned())
            .collect::<Option<Vec<_>>>()?;
        site.push(index);
        let result = self.block(&arm.body, arguments, site, known, false);
        site.pop();
        Some(result?.1)
    }

    fn operation(
        &self,
        operation: &Operation,
        values: &[Origin],
        site: &mut Site,
        known: &BTreeMap<Site, u32>,
    ) -> Option<Origin> {
        use Operation::*;
        let value = |id: &ValueId| values.get(id.0 as usize);
        let combine = |ids: &[ValueId]| {
            let mut result = Origin::default();
            for id in ids {
                result.depend(value(id)?);
            }
            Some(result)
        };
        let mut result = match operation {
            Constant { .. } | OptionalNone | Null => Origin::default(),
            Copy { value: id } | OptionalSome { value: id } | OptionalGet { value: id } => {
                return value(id).cloned();
            }
            // The host knows which instance is present.
            OptionalIsSome { value: id } => {
                let source = value(id)?;
                Origin {
                    saved: source.saved,
                    exports: source.exports.union(&source.handles).copied().collect(),
                    ..Default::default()
                }
            }
            Library {
                op,
                arguments,
                regex,
            } => {
                if op.member_parts().is_some() {
                    let [handle] = arguments.as_slice() else {
                        return Some(Origin::saved());
                    };
                    let handle = value(handle)?;
                    Origin {
                        saved: handle.saved || handle.handles.is_empty(),
                        exports: handle.exports.union(&handle.handles).copied().collect(),
                        ..Default::default()
                    }
                } else if is_pure(*op) || regex.is_some() {
                    combine(arguments)?
                } else {
                    Origin::saved()
                }
            }
            Not { value }
            | NumberNegate { value }
            | IntNegate { value }
            | DecimalNegate { value }
            | Convert { value, .. }
            | UnionNew { value, .. }
            | UnionTag { value }
            | ArrayLen { array: value } => combine(&[*value])?,
            BoolEq { left, right }
            | NumberArithmetic { left, right, .. }
            | IntArithmetic { left, right, .. }
            | DecimalArithmetic { left, right, .. }
            | NumberCompare { left, right, .. }
            | IntCompare { left, right, .. }
            | DecimalCompare { left, right, .. }
            | EnumEq { left, right } => combine(&[*left, *right])?,
            ArrayNew { elements } => match elements.as_slice() {
                [element] => Origin {
                    parts: Parts::Single(Box::new(value(element)?.clone())),
                    ..Default::default()
                },
                elements => combine(elements)?,
            },
            RecordNew { fields } => Origin {
                parts: Parts::Record(
                    fields
                        .iter()
                        .map(|entry| Some((entry.field, value(&entry.value)?.clone())))
                        .collect::<Option<_>>()?,
                ),
                ..Default::default()
            },
            RecordGet { record, field } => return Some(value(record)?.field(*field)),
            RowGet { row, field } => return Some(value(row)?.field(field.0)),
            Block { arm } => return self.arm(arm, 0, values, site, known)?,
            If { condition, yes, no } => {
                let condition = value(condition)?;
                let chosen = condition.site.as_ref().and_then(|site| known.get(site));
                if let Some(&chosen) = chosen {
                    let arm = if chosen == 0 { no } else { yes };
                    return self.arm(arm, chosen, values, site, known)?;
                }
                let yes = self.arm(yes, 1, values, site, known)?;
                let no = self.arm(no, 0, values, site, known)?;
                match (yes, no) {
                    (Some(yes), Some(no)) => {
                        let mut merged = yes.merge(no);
                        merged.select(condition);
                        merged
                    }
                    // A fault shows no control, so nothing can be sent.
                    (value, None) | (None, value) => return value,
                }
            }
            _ => Origin::saved(),
        };
        result.site = Some(site.clone());
        Some(result)
    }
}

/// Whether a library operation depends on its arguments alone.
fn is_pure(op: LibraryOpId) -> bool {
    op.member_parts().is_none()
        && !op.is_text_field()
        && !matches!(
            op,
            LibraryOpId::SPACE_MEMBERS | LibraryOpId::VIEWER_MEMBERS | LibraryOpId::UNAVAILABLE
        )
}
