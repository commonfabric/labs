//! Decides from a compiled plan what the page's part of an event can hold.
//!
//! A page sends the event's argument and the session's fields without the
//! labels of the data that they are made from. A call takes data to another
//! space with its label, so the host has to know whether the page can have
//! put data of its own space there. The analysis follows the templates and the
//! queries and functions of each view. It counts every form that it does not
//! model as such data, so a label can be added without need but is never
//! missing.

use std::{
    cell::{Cell, RefCell},
    collections::{BTreeMap, BTreeSet},
    rc::Rc,
};

use commonfabric_core_ir::plan::*;

use super::receiver::{Source, references, used_inputs, written_field};

/// The most values that the analysis follows inside one record or array. A
/// larger one counts as a whole.
const MAX_PARTS: u32 = 256;
/// The most values that the analysis visits. What it did not visit counts as
/// stored data.
const MAX_STEPS: u32 = 1_000_000;

/// What the plan alone does not say about the inputs of an instance.
#[derive(Clone, Debug, Default)]
pub struct Inputs {
    /// The field that holds the value of each input.
    pub places: BTreeMap<InputId, FieldUse>,
    /// The input that names the instance, for each input that holds one of its
    /// exports.
    pub owners: BTreeMap<InputId, InputId>,
    /// The inputs whose values the instance was created with.
    pub bound: BTreeSet<InputId>,
}

impl Inputs {
    /// Finds the owners in the names that the compiler gave a plan's inputs.
    pub fn owners<'a>(
        exports: impl Iterator<Item = (&'a str, u32)> + Clone,
    ) -> BTreeMap<InputId, InputId> {
        let inputs: BTreeMap<_, _> = exports
            .clone()
            .filter_map(|(path, id)| Some((path.strip_prefix("input:")?, InputId(id))))
            .collect();
        // A name with a dot can leave open which input an export belongs to.
        let owner = |path: &str| {
            let ends = path.match_indices('.').map(|(end, _)| &path[..end]);
            let mut owners = ends.filter_map(|path| inputs.get(path).copied());
            owners.next().filter(|_| owners.next().is_none())
        };
        exports
            .filter_map(|(path, id)| Some((InputId(id), owner(path.strip_prefix("member:")?)?)))
            .collect()
    }
}

/// What a page can send to a handler besides constants, values that the acting
/// person supplied, their identity, the event's time, and exports of the
/// instance that the handler calls.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Page {
    /// Whether the event's argument can hold such data.
    pub argument: bool,
    /// The session's fields that can hold such data.
    pub session: BTreeSet<FieldUse>,
}

/// Returns what a page can send to `handler`.
pub fn page(plan: &ExecutablePlan, inputs: &Inputs, handler: HandlerId) -> Page {
    let analysis = Analysis {
        plan,
        inputs,
        conditions: conditions(plan),
        rows: Default::default(),
        steps: Cell::new(MAX_STEPS),
    };
    let Some(def) = plan.handlers.get(&handler) else {
        return Page {
            argument: true,
            session: analysis.session_fields(|_, _| true),
        };
    };
    analysis.page(handler, def)
}

/// What a value can be made from.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
struct Contents {
    /// Whether it can hold data that the page's own space stores.
    stored: bool,
    /// The fields of the session that it can come from.
    session: BTreeSet<FieldUse>,
    /// The inputs that name the instances whose exports it can hold. A
    /// reference to an instance counts as one too.
    exports: BTreeSet<InputId>,
}

impl Contents {
    fn stored() -> Self {
        Self {
            stored: true,
            ..Self::default()
        }
    }

    fn session(field: FieldUse) -> Self {
        Self {
            session: [field].into(),
            ..Self::default()
        }
    }

    fn exports(input: InputId) -> Self {
        Self {
            exports: [input].into(),
            ..Self::default()
        }
    }

    fn add(&mut self, other: &Self) {
        self.stored |= other.stored;
        self.session.extend(other.session.iter().cloned());
        self.exports.extend(&other.exports);
    }

    /// Whether this holds data of the page's space if `session` names the
    /// session's fields that can. Which instance an input names is such data
    /// too, except for those in `called`: the call itself names them.
    fn holds_stored(&self, session: &BTreeSet<FieldUse>, called: &BTreeSet<InputId>) -> bool {
        self.stored || !self.exports.is_subset(called) || !self.session.is_disjoint(session)
    }
}

/// The arms of the regions around a template, by the column that selects each.
type Conditions = BTreeMap<TemplateId, Vec<(FieldId, u32)>>;

/// The position of an instruction in a function's nested blocks.
type Site = Vec<u32>;

/// The arms that a template's regions chose, by the site of each condition.
type Known = BTreeMap<Site, u32>;

struct Analysis<'a> {
    plan: &'a ExecutablePlan,
    inputs: &'a Inputs,
    conditions: Conditions,
    rows: RefCell<BTreeMap<(ViewId, Known), Rc<Origin>>>,
    steps: Cell<u32>,
}

/// What a value in a view's function can come from.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
struct Origin {
    contents: Contents,
    /// The instruction that produced the value, if it has only one.
    site: Option<Site>,
    parts: Parts,
    /// The number of values inside this one.
    size: u32,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
enum Parts {
    #[default]
    Whole,
    Record(BTreeMap<u32, Origin>),
    /// An array with one element, which is how a view returns its only row.
    Single(Box<Origin>),
}

impl From<Contents> for Origin {
    fn from(contents: Contents) -> Self {
        Self {
            contents,
            ..Self::default()
        }
    }
}

impl From<Parts> for Origin {
    fn from(parts: Parts) -> Self {
        let mut origin = Self {
            parts,
            ..Self::default()
        };
        origin.size = match &origin.parts {
            Parts::Whole => 0,
            Parts::Record(fields) => fields
                .values()
                .fold(0, |size, field| size.saturating_add(field.size + 1)),
            Parts::Single(element) => element.size + 1,
        };
        if origin.size > MAX_PARTS {
            return origin.all().into();
        }
        origin
    }
}

impl Origin {
    fn stored() -> Self {
        Contents::stored().into()
    }

    fn parts(&self) -> impl Iterator<Item = &Self> {
        let (fields, element) = match &self.parts {
            Parts::Whole => (None, None),
            Parts::Record(fields) => (Some(fields.values()), None),
            Parts::Single(element) => (None, Some(&**element)),
        };
        fields.into_iter().flatten().chain(element)
    }

    /// What a value computed from every part of this one depends on.
    fn all(&self) -> Contents {
        let mut all = self.contents.clone();
        self.parts().for_each(|part| all.add(&part.all()));
        all
    }

    /// Marks every part of a value that a condition selected.
    fn select(&mut self, condition: &Contents) {
        self.contents.add(condition);
        match &mut self.parts {
            Parts::Whole => {}
            Parts::Record(fields) => fields.values_mut().for_each(|f| f.select(condition)),
            Parts::Single(element) => element.select(condition),
        }
    }

    /// Combines the values that two paths produce.
    fn merge(mut self, other: Self) -> Self {
        self.site = None;
        match (&mut self.parts, other.parts) {
            // A whole stands for each of its parts.
            (_, Parts::Whole) => self.select(&other.contents),
            (Parts::Whole, parts) => {
                let contents = std::mem::take(&mut self.contents);
                self = Self {
                    parts,
                    site: None,
                    ..other
                };
                self.select(&contents);
            }
            (Parts::Record(left), Parts::Record(right)) if left.keys().eq(right.keys()) => {
                for (field, other) in left.values_mut().zip(right.into_values()) {
                    *field = std::mem::take(field).merge(other);
                }
                self.contents.add(&other.contents);
            }
            (Parts::Single(element), Parts::Single(other_element)) => {
                **element = std::mem::take(&mut **element).merge(*other_element);
                self.contents.add(&other.contents);
            }
            (_, parts) => {
                let mut all = self.all();
                all.add(&other.contents);
                all.add(&Self::from(parts).all());
                return all.into();
            }
        }
        self
    }

    fn field(&self, field: u32) -> Self {
        match &self.parts {
            Parts::Whole => self.contents.clone().into(),
            Parts::Record(fields) => fields.get(&field).cloned().unwrap_or_else(Self::stored),
            Parts::Single(_) => self.all().into(),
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
/// the page's address, from a guest's code or from a list elsewhere in the page.
fn enters(node: &TemplateNode, event: &Text) -> bool {
    let (TemplateNode::Element {
        tag, attributes, ..
    }
    | TemplateNode::Component {
        component: tag,
        properties: attributes,
        ..
    }) = node
    else {
        return false;
    };
    !attributes.contains_key(&Text::from("list"))
        && matches!(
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

/// An event that a page can send, with what each field of its argument holds.
type Sent = BTreeMap<FieldId, Origin>;

/// A handler or a control that writes fields of the session.
struct Writer {
    fields: BTreeSet<FieldUse>,
    contents: Contents,
}

impl Analysis<'_> {
    fn page(&self, id: HandlerId, def: &HandlerDef) -> Page {
        let mut called = references(self.plan, def).into_iter();
        let called = match (called.next(), called.next()) {
            (Some(source), None) => Some(source),
            _ => None,
        };
        // An event that names the called instance does so for that event alone.
        let receiver = match &called {
            Some(Source::Event(field)) => Some(*field),
            _ => None,
        };
        let named = match &called {
            Some(Source::Input(input)) => [self.name(*input)].into(),
            Some(Source::Field(field)) => self.named(field).into_iter().collect(),
            _ => BTreeSet::new(),
        };
        let (sent, unknown) = self.sent(id, def);
        let sent: Vec<_> = sent
            .iter()
            .map(|fields| {
                let mut named = match receiver.and_then(|field| fields.get(&field)) {
                    Some(origin) => origin.all().exports,
                    None => named.clone(),
                };
                // An event that can call one of several does not say which.
                if named.len() > 1 {
                    named.clear();
                }
                let mut contents = Contents::default();
                let fields = fields.iter().filter(|(field, _)| Some(**field) != receiver);
                fields.for_each(|(_, origin)| contents.add(&origin.all()));
                (contents, named)
            })
            .collect();
        // One handler can run for buttons that call different instances.
        let common = sent
            .iter()
            .map(|(_, named)| named.clone())
            .reduce(|left, right| &left & &right)
            .unwrap_or(named);
        let session = self.stored_session(&common);
        Page {
            argument: unknown
                || sent
                    .iter()
                    .any(|(contents, named)| contents.holds_stored(&session, named)),
            session,
        }
    }

    /// Returns the session's fields that can hold data of the page's space, for
    /// a call to the instance that the inputs in `called` name.
    fn stored_session(&self, called: &BTreeSet<InputId>) -> BTreeSet<FieldUse> {
        // Other tabs write the fields of a room.
        let mut stored = self.session_fields(|_, relation| relation.presence());
        for input in &self.inputs.bound {
            let session = |def: &InputDef| def.scope == Some(Scope::PerSession);
            match self.inputs.places.get(input) {
                Some(place) if self.in_session(place.relation) => {
                    stored.insert(place.clone());
                }
                None if self.plan.inputs.get(input).is_none_or(session) => {
                    return self.session_fields(|_, _| true);
                }
                _ => {}
            }
        }
        stored.extend(self.lent_session());
        let writers = self.writers();
        while let Some(writer) = writers.iter().find(|writer| {
            writer.contents.holds_stored(&stored, called) && !writer.fields.is_subset(&stored)
        }) {
            stored.extend(writer.fields.iter().cloned());
        }
        stored
    }

    /// The session's fields in the relations that meet `test`.
    fn session_fields(
        &self,
        test: impl Fn(RelationId, &RelationDef) -> bool,
    ) -> BTreeSet<FieldUse> {
        let relations = self.plan.relations.iter();
        relations
            .filter(|(id, def)| def.scope == Scope::PerSession && test(**id, def))
            .flat_map(|(&relation, def)| {
                let fields = def.fields.keys();
                fields.map(move |&field| FieldUse { relation, field })
            })
            .collect()
    }

    fn in_session(&self, relation: RelationId) -> bool {
        let relation = self.plan.relations.get(&relation);
        relation.is_some_and(|relation| relation.scope == Scope::PerSession)
    }

    /// Everything in the plan that writes a value into the session. A
    /// reference is never such a value, so a field that holds one does not
    /// count.
    fn writers(&self) -> Vec<Writer> {
        let plan = self.plan;
        let mut writers = vec![];
        for (&id, def) in &plan.handlers {
            let effects = &def.effects;
            let mut fields: BTreeSet<_> = effects.writes.iter().cloned().collect();
            for (parameter, written) in effects.writes_through_parameters.iter() {
                let input = def.state.get(parameter);
                if let Some(place) = input.and_then(|&input| written_field(plan, input)) {
                    fields.extend(written.iter().map(|&field| FieldUse {
                        relation: place.relation,
                        field,
                    }));
                }
            }
            fields.retain(|field| self.in_session(field.relation) && !self.holds_instance(field));
            fields.extend(self.session_fields(|id, _| effects.creates.contains(&id)));
            if fields.is_empty() {
                continue;
            }
            let mut contents = self.reads(def);
            let (sent, unknown) = self.sent(id, def);
            contents.stored |= unknown || self.internal(id);
            let values = sent.iter().flat_map(BTreeMap::values);
            values.for_each(|origin| contents.add(&origin.all()));
            writers.push(Writer { fields, contents });
        }
        self.bindings(&mut |template, node, event, binding| {
            let EventBindingTarget::FieldRef { reference } = &binding.target else {
                return;
            };
            let place = match reference {
                Binding::Input { input } => written_field(plan, *input),
                _ => None,
            };
            let fields = match place {
                Some(place) if self.in_session(place.relation) => [place].into(),
                Some(_) => return,
                None => self.session_fields(|_, _| true),
            };
            let mut contents = Contents::default();
            for origin in self.arguments(template, node, event, binding).values() {
                contents.add(&origin.all());
            }
            writers.push(Writer { fields, contents });
        });
        writers
    }

    /// Everything that a handler reads, apart from its event.
    fn reads(&self, def: &HandlerDef) -> Contents {
        let effects = &def.effects;
        let reads = &effects.reads;
        let context =
            |c: &ContextValue| matches!(c, ContextValue::Owner | ContextValue::SessionKey);
        // The body can use an input's value without a declared read.
        let Some(used) = used_inputs(self.plan, def) else {
            return Contents::stored();
        };
        if !reads.relations.is_empty()
            || !reads.queries.is_empty()
            || effects.context.iter().any(context)
            || !self.runs_on_reads(def.function)
        {
            return Contents::stored();
        }
        let mut contents = Contents::default();
        for &input in reads.inputs.iter().chain(&used) {
            // The declared reads cover the fields behind a writable reference.
            if written_field(self.plan, input).is_none() {
                contents.add(&self.input(input));
            }
        }
        for (parameter, fields) in reads.through_parameters.iter() {
            let input = def.state.get(parameter);
            let place = input.and_then(|&input| written_field(self.plan, input));
            match place {
                Some(FieldUse { relation, .. }) => fields.iter().for_each(|&field| {
                    contents.add(&self.place(&FieldUse { relation, field }));
                }),
                None => contents.stored = true,
            }
        }
        for field in &reads.fields {
            contents.add(&self.place(field));
        }
        contents
    }

    /// Whether a handler's functions use only their arguments and the reads
    /// that the handler declares.
    fn runs_on_reads(&self, function: FunctionId) -> bool {
        let mut functions = vec![function];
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
                Operation::Library { op, .. } => !is_pure(*op) && op.member_parts().is_none(),
                _ => false,
            }) {
                return false;
            }
        }
        true
    }

    /// The first of the inputs whose value is in this field.
    fn named(&self, field: &FieldUse) -> Option<InputId> {
        let mut places = self.inputs.places.iter();
        places.find(|(_, place)| *place == field).map(|(&id, _)| id)
    }

    /// One input for all that take their value from the same field.
    fn name(&self, input: InputId) -> InputId {
        let place = self.inputs.places.get(&input).cloned();
        let place = place.or_else(|| written_field(self.plan, input));
        place.and_then(|place| self.named(&place)).unwrap_or(input)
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

    /// What the value of an input is made from.
    fn input(&self, input: InputId) -> Contents {
        if let Some(&owner) = self.inputs.owners.get(&input) {
            return Contents::exports(self.name(owner));
        }
        let Some(def) = self.plan.inputs.get(&input) else {
            return Contents::stored();
        };
        if self.is_instance(def.ty) {
            return Contents::exports(self.name(input));
        }
        let place = written_field(self.plan, input).or_else(|| {
            let value = def.kind == InputKind::Value && def.wish.is_none();
            let place = self.inputs.places.get(&input).filter(|_| value);
            place.cloned()
        });
        place.map_or_else(Contents::stored, |place| self.place(&place))
    }

    /// What the value of a field is made from.
    fn place(&self, field: &FieldUse) -> Contents {
        if self.holds_instance(field) {
            let named = self.named(field);
            return named.map_or_else(Contents::stored, Contents::exports);
        }
        if self.in_session(field.relation) {
            Contents::session(field.clone())
        } else {
            Contents::stored()
        }
    }

    fn holds_instance(&self, field: &FieldUse) -> bool {
        let relation = self.plan.relations.get(&field.relation);
        let field = relation.and_then(|relation| relation.fields.get(&field.field));
        field.is_some_and(|field| self.is_instance(field.ty.ty))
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

    /// The events that the plan's templates can send to `id`, and whether
    /// something else decides what a page sends to it. A session that sends the
    /// event otherwise supplies the argument.
    fn sent(&self, id: HandlerId, def: &HandlerDef) -> (Vec<Sent>, bool) {
        let fields = match self.plan.types.get(def.argument_row_type.0 as usize) {
            Some(TypeDef::Row { fields }) if fields.is_empty() => return (vec![], false),
            Some(TypeDef::Row { fields }) => fields,
            _ => return (vec![], true),
        };
        let mut sent = vec![];
        // An event that only names the called instance holds no other data.
        let mut types = fields.values().map(|field| field.ty);
        let named = types.len() == 1 && types.all(|ty| self.is_instance(ty));
        let mut unknown = !named && self.lends(id);
        self.bindings(
            &mut |template, node, event, binding| match &binding.target {
                EventBindingTarget::Handler { handler }
                | EventBindingTarget::Reviewed { handler, .. }
                    if *handler == id =>
                {
                    sent.push(self.arguments(template, node, event, binding));
                }
                // The template's context can resolve this to any handler.
                EventBindingTarget::VerbRef { .. } => {
                    let arguments = self.arguments(template, node, event, binding);
                    let mut values = arguments.values();
                    unknown |= values.any(|origin| origin.all() != Contents::default());
                }
                _ => {}
            },
        );
        (sent, unknown)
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
        let mut lent = captures.any(|captures| captures.values().any(|c| c.handler == id));
        self.passed(&mut |binding| lent |= names(binding, id));
        lent
    }

    /// The session's fields that a nested component can write.
    fn lent_session(&self) -> BTreeSet<FieldUse> {
        let plan = self.plan;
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
        let mut lent = BTreeSet::new();
        let mut unknown = false;
        self.passed(&mut |binding| match binding {
            Binding::Input { input } => match written_field(plan, *input) {
                Some(place) if self.in_session(place.relation) => {
                    lent.insert(place);
                }
                Some(_) => {}
                None => {
                    let def = plan.inputs.get(input);
                    unknown |= def.is_none_or(|def| writable(def.ty));
                }
            },
            Binding::Collection { relation } => unknown |= self.in_session(*relation),
            Binding::FieldRef { .. } => unknown = true,
            Binding::Column { .. } => unknown |= *column,
            Binding::Compute { function } => {
                let function = plan.functions.get(function.0 as usize);
                let signature = function.and_then(|f| plan.types.get(f.signature.0 as usize));
                unknown |= match signature {
                    Some(TypeDef::Signature { result, .. }) => writable(*result),
                    _ => true,
                };
            }
            // A lent verb writes its own plan's fields.
            Binding::Verb { .. }
            | Binding::Constant { .. }
            | Binding::Query { .. }
            | Binding::Output { .. } => {}
        });
        if unknown {
            return self.session_fields(|_, _| true);
        }
        lent
    }

    /// Visits every binding that the plan passes to a nested component.
    fn passed(&self, visit: &mut dyn FnMut(&Binding)) {
        let mut pending: Vec<_> = self.plan.templates.values().map(|t| &t.root).collect();
        while let Some(node) = pending.pop() {
            match node {
                TemplateNode::Application { bindings, .. } => {
                    bindings.values().for_each(&mut *visit);
                }
                TemplateNode::Element { children, .. }
                | TemplateNode::Component { children, .. }
                | TemplateNode::Fragment { children } => pending.extend(children),
                _ => {}
            }
        }
        for site in self.plan.sub_plans.values() {
            site.bindings.values().for_each(&mut *visit);
        }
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

    /// What each field of an event's argument holds, apart from constants.
    fn arguments(
        &self,
        id: TemplateId,
        node: &TemplateNode,
        event: &Text,
        binding: &EventBinding,
    ) -> Sent {
        let origin = |argument: &EventArgument| match argument {
            EventArgument::Constant { .. } => None,
            EventArgument::Column { field } => Some(self.row(id).field(field.0)),
            EventArgument::Payload { .. } if enters(node, event) => {
                Some(self.shown(id, node).into())
            }
            EventArgument::Payload { .. }
            | EventArgument::Compute { .. }
            | EventArgument::Handle { .. }
            | EventArgument::GuestRow { .. } => Some(Origin::stored()),
        };
        let arguments = binding.arguments.iter();
        arguments
            .filter_map(|(&field, argument)| Some((field, origin(argument)?)))
            .collect()
    }

    /// What a control displays. Its event can return any of that.
    fn shown(&self, id: TemplateId, node: &TemplateNode) -> Contents {
        let mut shown = Contents::default();
        let mut pending = vec![node];
        let Some(template) = self.plan.templates.get(&id) else {
            return Contents::stored();
        };
        let mut show = |hole: HoleId| match template.holes.get(&hole) {
            Some(hole) => shown.add(&self.row(id).field(hole.field.0).all()),
            None => shown.stored = true,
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
                _ => return Contents::stored(),
            }
        }
        shown
    }

    /// Traces the row of the view that `template` displays.
    fn row(&self, template: TemplateId) -> Rc<Origin> {
        let Some(view) = self.plan.templates.get(&template).map(|t| t.view) else {
            return Rc::new(Origin::stored());
        };
        let mut known = Known::new();
        // The outer regions come first. Each one can expose the site of the
        // next selector.
        for (selector, arm) in self.conditions.get(&template).into_iter().flatten() {
            if let Some(site) = self.view(view, &known).field(selector.0).site {
                known.insert(site, *arm);
            }
        }
        self.view(view, &known)
    }

    /// Traces the rows of a view. All of them have the same origin.
    fn view(&self, id: ViewId, known: &Known) -> Rc<Origin> {
        let key = (id, known.clone());
        if let Some(row) = self.rows.borrow().get(&key) {
            return row.clone();
        }
        let query = self.plan.views.get(&id).map(|view| view.query);
        let query = query.and_then(|query| self.plan.queries.get(&query));
        let row = query.map_or_else(Origin::stored, |query| {
            // Which rows a page shows, and in what order, is not a part of what
            // a control in one of them sends.
            let mut node = query.output.node;
            while let Some(
                Operator::Window { from, .. }
                | Operator::Sort { from, .. }
                | Operator::Filter { from, .. },
            ) = query.nodes.get(node.0 as usize).map(|node| &node.operator)
                && self.charge(1)
            {
                node = from.node;
            }
            let origin = self.node(query, node, known);
            match origin.parts {
                Parts::Single(row) => {
                    let mut row = *row;
                    row.select(&origin.contents);
                    row
                }
                _ => origin,
            }
        });
        let row = Rc::new(row);
        self.rows.borrow_mut().insert(key, row.clone());
        row
    }

    /// Traces the rows that a node of a query returns.
    fn node(&self, query: &QueryDef, id: NodeId, known: &Known) -> Origin {
        let Some(node) = query.nodes.get(id.0 as usize).filter(|_| self.charge(1)) else {
            return Origin::stored();
        };
        let argument = |argument: &QueryArgument| self.query_argument(query, argument);
        let from = |edge: &QueryEdge| self.node(query, edge.node, known);
        // An operator that chooses or orders rows adds what it decides by.
        let chosen = |edge: &QueryEdge, functions: &[FunctionId]| {
            let mut origin = from(edge);
            if !functions.iter().all(|&f| self.plan.reads_nothing(f)) {
                return Origin::stored();
            }
            let all = origin.all();
            origin.select(&all);
            origin
        };
        match &node.operator {
            Operator::Input { input, arguments } => {
                let mut origin = Origin::from(self.input(*input));
                for value in arguments.values() {
                    origin.select(&argument(value).all());
                }
                origin
            }
            Operator::Members { from: edge, .. } => from(edge).all().into(),
            Operator::Filter {
                from: edge,
                predicate,
            } => chosen(edge, &[*predicate]),
            Operator::Sort {
                from: edge,
                compare,
            } => chosen(edge, &[*compare]),
            Operator::Window { from: edge, spec } => {
                let mut origin = chosen(edge, &[]);
                let anchor = match &spec.anchor {
                    WindowAnchor::Cursor { value } => Some(value),
                    WindowAnchor::Start | WindowAnchor::End | WindowAnchor::Slice => None,
                };
                for value in anchor.into_iter().chain(&spec.offset).chain([&spec.count]) {
                    origin.select(&argument(value).all());
                }
                origin
            }
            Operator::Map {
                from: edge,
                function,
                sub_key: None,
            } => self.call(*function, vec![from(edge)], known),
            Operator::Apply { sources, function } => {
                self.call(*function, sources.iter().map(from).collect(), known)
            }
            Operator::ApplyWithArguments {
                sources,
                arguments,
                function,
                ..
            } => {
                let sources = sources.iter().map(from);
                let parameters = sources.chain(arguments.iter().map(argument));
                self.call(*function, parameters.collect(), known)
            }
            Operator::Project {
                from: edge,
                sources,
                arguments,
                function,
                ..
            } => {
                let sources = [edge].into_iter().chain(sources).map(from);
                let parameters = sources.chain(arguments.iter().map(argument));
                self.call(*function, parameters.collect(), known)
            }
            _ => Origin::stored(),
        }
    }

    fn query_argument(&self, query: &QueryDef, argument: &QueryArgument) -> Origin {
        let parameter = |id: &ParameterId| {
            let parameter = query.parameters.iter().find(|p| p.id == *id);
            parameter.map_or_else(Origin::stored, |p| self.parameter(p).into())
        };
        match argument {
            QueryArgument::Constant { .. } => Origin::default(),
            QueryArgument::Parameter { id } | QueryArgument::GuardedParameter { id, .. } => {
                parameter(id)
            }
            _ => Origin::stored(),
        }
    }

    fn parameter(&self, parameter: &Parameter) -> Contents {
        match parameter.source {
            ParameterSource::Viewer
            | ParameterSource::CurrentDate
            | ParameterSource::TimeBucket { .. } => Contents::default(),
            ParameterSource::Input { input } => self.input(input),
            _ => Contents::stored(),
        }
    }

    /// Counts `values` more steps. Returns false once none are left.
    fn charge(&self, values: u32) -> bool {
        let left = self.steps.get().saturating_sub(values);
        self.steps.set(left);
        left > 0
    }

    /// Traces the result of a function. A form that is not modeled makes the
    /// result depend on every parameter.
    fn call(&self, function: FunctionId, parameters: Vec<Origin>, known: &Known) -> Origin {
        let Some(def) = self.plan.functions.get(function.0 as usize) else {
            return Origin::stored();
        };
        let mut all = Contents::default();
        parameters.iter().for_each(|p| all.add(&p.all()));
        if def.body.parameters.len() == parameters.len() {
            let parameters = (0..).zip(parameters).map(|(index, origin)| Origin {
                site: Some(vec![u32::MAX, index]),
                ..origin
            });
            let result = self.block(&def.body, parameters.collect(), &mut vec![], known, true);
            if let Some(Some(origin)) = result {
                return origin;
            }
        }
        if self.plan.reads_nothing(function) {
            all.into()
        } else {
            Origin::stored()
        }
    }

    fn value(&self, values: &[Origin], id: &ValueId) -> Origin {
        match values.get(id.0 as usize) {
            Some(value) if self.charge(value.size) => value.clone(),
            _ => Origin::stored(),
        }
    }

    /// Traces a block. The result is `None` for a form that is not modeled,
    /// and `Some(None)` if the block ends in a fault.
    fn block(
        &self,
        block: &Block,
        mut values: Vec<Origin>,
        site: &mut Site,
        known: &Known,
        outer: bool,
    ) -> Option<Option<Origin>> {
        for (index, instruction) in block.instructions.iter().enumerate() {
            site.push(index as u32);
            let result = self.operation(&instruction.operation, &values, site, known);
            site.pop();
            match result {
                Some(result) if instruction.result.is_some() => values.push(result),
                Some(_) => {}
                None => return Some(None),
            }
        }
        match &block.exit {
            Exit::Yield { value: Some(id) } if !outer => Some(Some(self.value(&values, id))),
            Exit::Return { value: Some(id) } if outer => Some(Some(self.value(&values, id))),
            Exit::Fault { .. } | Exit::InvalidValue => Some(None),
            _ => None,
        }
    }

    fn arm(
        &self,
        arm: &Arm,
        index: u32,
        values: &[Origin],
        site: &mut Site,
        known: &Known,
    ) -> Option<Option<Origin>> {
        let arguments = arm.arguments.iter().map(|id| self.value(values, id));
        site.push(index);
        let result = self.block(&arm.body, arguments.collect(), site, known, false);
        site.pop();
        result
    }

    /// Traces an operation. The result is `None` if it always ends in a fault.
    fn operation(
        &self,
        operation: &Operation,
        values: &[Origin],
        site: &mut Site,
        known: &Known,
    ) -> Option<Origin> {
        use Operation::*;
        if !self.charge(1) {
            return Some(Origin::stored());
        }
        let value = |id: &ValueId| self.value(values, id);
        let mut result = match operation {
            Copy { value: id } | OptionalSome { value: id } | OptionalGet { value: id } => {
                return Some(value(id));
            }
            ArrayNew { elements } if elements.len() == 1 => {
                Parts::Single(Box::new(value(&elements[0]))).into()
            }
            RecordNew { fields } => {
                let fields = fields.iter();
                let fields = fields.map(|entry| (entry.field, value(&entry.value)));
                Parts::Record(fields.collect()).into()
            }
            RecordGet { record, field } => return Some(value(record).field(*field)),
            RowGet { row, field } => return Some(value(row).field(field.0)),
            Block { arm } => match self.arm(arm, 0, values, site, known) {
                Some(result) => return result,
                None => self.computed(operation, values),
            },
            If { condition, yes, no } => {
                let condition = value(condition);
                let chosen = condition.site.as_ref().and_then(|site| known.get(site));
                let arms = [(1, yes), (0, no)].map(|(index, arm)| {
                    if chosen.is_some_and(|&chosen| (chosen != 0) != (index != 0)) {
                        return Some(None);
                    }
                    self.arm(arm, index, values, site, known)
                });
                match arms {
                    [Some(Some(yes)), Some(Some(no))] => {
                        let mut merged = yes.merge(no);
                        merged.select(&condition.all());
                        merged
                    }
                    // A fault shows no control, so nothing can be sent.
                    [Some(None), Some(value)] | [Some(value), Some(None)] => return value,
                    _ => self.computed(operation, values),
                }
            }
            operation => self.computed(operation, values),
        };
        result.site = Some(site.clone());
        Some(result)
    }

    /// The result of an operation that depends on all of its operands.
    fn computed(&self, operation: &Operation, values: &[Origin]) -> Origin {
        if !self.follows_operands(operation) {
            return Origin::stored();
        }
        let mut contents = Contents::default();
        operation
            .clone()
            .visit_operands(|id| contents.add(&self.value(values, id).all()));
        contents.into()
    }

    /// Whether the result of an operation follows from its operands alone. An
    /// export counts as part of the reference that it is read through.
    fn follows_operands(&self, operation: &Operation) -> bool {
        use Operation::*;
        let mut pending = vec![];
        let mut next = Some(operation);
        while let Some(operation) = next {
            let follows = match operation {
                Library { op, .. } => is_pure(*op) || op.member_parts().is_some(),
                Call { function, .. }
                | ArraySort {
                    compare: function, ..
                } => self.plan.reads_nothing(*function),
                operation => is_computation(operation),
            };
            if !follows || !self.charge(1) {
                return false;
            }
            let mut blocks = vec![];
            operation.push_blocks(&mut blocks);
            let inner = blocks.iter().flat_map(|block| &block.instructions);
            pending.extend(inner.map(|instruction| &instruction.operation));
            next = pending.pop();
        }
        true
    }
}

/// Whether an operation without a function of its own reads nothing besides
/// its operands and has no effect.
fn is_computation(operation: &Operation) -> bool {
    use Operation::*;
    matches!(
        operation,
        Constant { .. }
            | Not { .. }
            | BoolEq { .. }
            | NumberArithmetic { .. }
            | IntArithmetic { .. }
            | DecimalArithmetic { .. }
            | NumberCompare { .. }
            | IntCompare { .. }
            | DecimalCompare { .. }
            | NumberNegate { .. }
            | IntNegate { .. }
            | DecimalNegate { .. }
            | Convert { .. }
            | RecordNew { .. }
            | RecordGet { .. }
            | RecordWith { .. }
            | OptionalNone
            | OptionalSome { .. }
            | OptionalIsSome { .. }
            | OptionalGet { .. }
            | UnionNew { .. }
            | UnionTag { .. }
            | UnionGet { .. }
            | EnumEq { .. }
            | ArrayNew { .. }
            | ArrayLen { .. }
            | ArrayGet { .. }
            | ArrayPush { .. }
            | ArraySet { .. }
            | ArraySlice { .. }
            | ArrayConcat { .. }
            | ArrayPop { .. }
            | ArrayShift { .. }
            | ArraySplice { .. }
            | ArrayReverse { .. }
            | ArrayFill { .. }
            | MapNew { .. }
            | MapGet { .. }
            | MapSet { .. }
            | MapHas { .. }
            | MapDelete { .. }
            | MapSize { .. }
            | MapEntries { .. }
            | MapClear { .. }
            | SetNew { .. }
            | SetAdd { .. }
            | SetHas { .. }
            | SetDelete { .. }
            | SetSize { .. }
            | SetValues { .. }
            | SetClear { .. }
            | RefEq { .. }
            | RowGet { .. }
            | Block { .. }
            | If { .. }
            | Switch { .. }
            | Loop { .. }
            | Copy { .. }
            | Null
    )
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
