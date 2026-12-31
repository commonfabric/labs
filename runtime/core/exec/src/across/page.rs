//! Decides from a compiled plan what the page's part of an event can hold.
//!
//! A page sends the event's argument and the session's fields without the
//! labels of the data that they are made from. A call takes data to another
//! space with its label, so the host has to know whether the page can have
//! put data of its own space there. The analysis follows the templates and the
//! queries and functions of each view. It counts a form that it does not model
//! as such data, so it adds a label without need rather than leave one out.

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
/// The most steps that one analysis takes. A page that needs more counts as one
/// that can send stored data in every place.
const MAX_STEPS: u32 = 1_000_000;
/// The longest chain of query nodes that the analysis follows.
const MAX_DEPTH: usize = 64;

/// What the plan alone does not say about the inputs of an instance.
#[derive(Clone, Debug, Default)]
pub struct Inputs {
    /// The field that holds the value of each input.
    pub places: BTreeMap<InputId, FieldUse>,
    /// The input that names the instance, for each input that holds one of its
    /// exports.
    pub owners: BTreeMap<InputId, InputId>,
    /// The inputs whose values the instance was created with, or gets from
    /// another instance.
    pub bound: BTreeSet<InputId>,
    /// The session's fields that a verb wrote which another instance called, and
    /// which made a call itself.
    pub given: BTreeSet<FieldUse>,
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
    let steps = Steps(Cell::new(MAX_STEPS));
    let analysis = Analysis {
        plan,
        inputs,
        conditions: conditions(plan, &steps),
        rows: Default::default(),
        functions: Default::default(),
        steps,
    };
    let def = plan.handlers.get(&handler);
    let page = def.map(|def| analysis.page(handler, def));
    page.filter(|_| analysis.steps.charge(0))
        .unwrap_or_else(|| Page {
            argument: true,
            session: analysis.session_fields(|_, _| true),
        })
}

/// The work that is left for one analysis.
struct Steps(Cell<u32>);

impl Steps {
    /// Counts `steps` more. Returns false once none are left.
    fn charge(&self, steps: usize) -> bool {
        let steps = u32::try_from(steps).unwrap_or(u32::MAX);
        let left = self.0.get().saturating_sub(steps);
        self.0.set(left);
        left > 0
    }
}

/// What a value can be made from.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
struct Contents {
    /// Whether it can hold data that the page's own space stores.
    stored: bool,
    /// The fields of the session that it can come from.
    session: BTreeSet<FieldUse>,
    /// The inputs whose references to instances it can hold or tell something
    /// about. A reference that an export holds can name any instance, so it
    /// counts as stored data.
    references: BTreeSet<InputId>,
    /// The inputs that name the instances whose exports it can hold.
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

    fn reference(input: InputId) -> Self {
        Self {
            references: [input].into(),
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
        self.references.extend(&other.references);
        self.exports.extend(&other.exports);
    }

    /// Adds what can be read through the references.
    fn follow(&mut self) {
        self.exports.extend(&self.references);
    }

    /// The input whose reference this is, if it can be no other. The set is
    /// empty for a reference that stored data can choose.
    fn only_reference(self) -> BTreeSet<InputId> {
        let one = self.references.len() == 1 && self.exports.is_empty();
        if self.stored || !self.session.is_empty() || !one {
            return BTreeSet::new();
        }
        self.references
    }

    /// Whether this holds data of the page's space if `session` names the
    /// session's fields that can. Which instance an input names is such data
    /// too, except for those in `called`: the call itself names them. Exports
    /// of the inputs in `exporters` are data of the called instance.
    fn holds_stored(
        &self,
        session: &BTreeSet<FieldUse>,
        called: &BTreeSet<InputId>,
        exporters: &BTreeSet<InputId>,
    ) -> bool {
        self.stored
            || !self.references.is_subset(called)
            || !self.exports.is_subset(exporters)
            || !self.session.is_disjoint(session)
    }
}

/// The arms of the regions around a template, by the column that selects each.
type Conditions = BTreeMap<TemplateId, Vec<(FieldId, u32)>>;

/// The query node that calls a function, or `EVENT`, and the position of an
/// instruction in the function's nested blocks.
type Site = Vec<u32>;

/// Stands in a site for the function that computes a part of an event.
const EVENT: u32 = u32::MAX;
/// Stands in a site for the parameters of a function.
const PARAMETERS: u32 = u32::MAX;

/// The arms that a template's regions chose, by the site of each condition.
type Known = BTreeMap<Site, u32>;

struct Analysis<'a> {
    plan: &'a ExecutablePlan,
    inputs: &'a Inputs,
    conditions: Conditions,
    rows: RefCell<BTreeMap<(ViewId, Known), Rc<Origin>>>,
    functions: RefCell<BTreeMap<FunctionId, Body>>,
    steps: Steps,
}

/// What running a part of a function does.
#[derive(Clone, Copy)]
struct Body {
    /// Whether its results follow from its operands alone.
    computes: bool,
    /// Whether it can change a collection that already exists.
    changes: bool,
    /// Whether it reads exports through a reference to an instance.
    follows: bool,
    /// Whether it takes a reference to an instance from such an export.
    borrows: bool,
    /// Whether it can end with a fault that the source states.
    throws: bool,
    /// Whether it can call an instance that a reference names.
    sends: bool,
}

impl Body {
    /// What its results hold if its operands hold `operands`.
    fn result(self, mut operands: Contents) -> Contents {
        if !self.computes {
            return Contents::stored();
        }
        if self.follows {
            operands.follow();
        }
        operands
    }
}

/// The rows that a node of a query returns.
struct Rows {
    /// What each of the rows holds.
    row: Origin,
    /// What decides which rows there are, how many, and their order.
    set: Contents,
}

impl Rows {
    fn all(&self) -> Contents {
        let mut all = self.row.all();
        all.add(&self.set);
        all
    }

    fn select(&mut self, condition: &Contents) {
        self.row.select(condition);
        self.set.add(condition);
    }
}

impl From<Origin> for Rows {
    fn from(row: Origin) -> Self {
        Self {
            set: row.all(),
            row,
        }
    }
}

/// What the plan lets another instance write.
#[derive(Default)]
struct Lent {
    fields: BTreeSet<FieldUse>,
    relations: BTreeSet<RelationId>,
    /// Whether it can also be a field that the analysis does not find.
    unknown: bool,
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

    /// The number of values and names that a copy of this one holds.
    fn weight(&self) -> usize {
        let Contents {
            session,
            references,
            exports,
            ..
        } = &self.contents;
        let own = 1 + session.len() + references.len() + exports.len();
        own + self.parts().map(Self::weight).sum::<usize>()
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
fn conditions(plan: &ExecutablePlan, steps: &Steps) -> Conditions {
    let mut found = Conditions::new();
    let views = plan.views.values();
    let mut pending: Vec<_> = views
        .filter_map(|view| view.template.map(|id| (id, vec![])))
        .collect();
    while let Some((id, path)) = pending.pop() {
        let path = match found.get(&id) {
            None => path,
            Some(known) if known.is_empty() => continue,
            Some(_) => vec![],
        };
        found.insert(id, path.clone());
        let Some(template) = plan.templates.get(&id) else {
            continue;
        };
        let mut nodes = vec![&template.root];
        while let Some(node) = nodes.pop()
            && steps.charge(1)
        {
            match node {
                TemplateNode::Region {
                    selector,
                    arms,
                    default,
                } => {
                    let hole = template.holes.get(selector);
                    for (&arm, &id) in arms.iter() {
                        let inner = plan.templates.get(&id);
                        let inner = inner.is_some_and(|inner| inner.view == template.view);
                        let path = match hole.filter(|_| inner && steps.charge(path.len())) {
                            Some(hole) => [path.as_slice(), &[(hole.field, arm)]].concat(),
                            None => vec![],
                        };
                        pending.push((id, path));
                    }
                    pending.extend(default.map(|id| (id, vec![])));
                }
                TemplateNode::List { item, .. } => pending.push((*item, vec![])),
                TemplateNode::Element { children, .. }
                | TemplateNode::Component { children, .. }
                | TemplateNode::Fragment { children } => nodes.extend(children),
                _ => {}
            }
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
    /// What it writes, and what decides whether it writes it.
    contents: Contents,
}

/// A value in a handler.
#[derive(Clone, Eq, PartialEq)]
struct Traced {
    /// The parameter of the handler that this is.
    parameter: Option<ParameterId>,
    contents: Contents,
}

impl<'a> Analysis<'a> {
    fn page(&self, id: HandlerId, def: &HandlerDef) -> Page {
        let mut called = references(self.plan, def).into_iter();
        let called = match (called.next(), called.next()) {
            // The handler can also find an instance in what it reads.
            _ if self.finds_instances(def) => None,
            (Some(source), None) => Some(source),
            _ => None,
        };
        let types = match self.plan.types.get(def.argument_row_type.0 as usize) {
            Some(TypeDef::Row { fields }) => Some(fields),
            _ => None,
        };
        let names = |field| {
            let field = types.and_then(|fields| fields.get(field));
            field.is_some_and(|field| self.is_instance(field.ty))
        };
        // An event that names the called instance does so for that event alone.
        let receiver = match &called {
            Some(Source::Event(field)) if names(field) => Some(*field),
            _ => None,
        };
        let mut named = match &called {
            Some(Source::Input(input)) => [self.name(*input)].into(),
            Some(Source::Field(field)) => self.named(field).into_iter().collect(),
            _ => BTreeSet::new(),
        };
        let written = self.writes(def);
        named.retain(|input| {
            let place = self.inputs.places.get(input);
            place.is_none_or(|place| written.as_ref().is_some_and(|w| !w.contains(place)))
        });
        let (sent, unknown) = self.sent(id, def, receiver);
        let sent: Vec<_> = sent
            .iter()
            .map(|fields| {
                let named = match receiver.and_then(|field| fields.get(&field)) {
                    Some(origin) => origin.all().only_reference(),
                    None => named.clone(),
                };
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
                    .any(|(contents, named)| contents.holds_stored(&session, named, named)),
            session,
        }
    }

    /// Returns the session's fields that can hold data of the page's space, for
    /// a call to the instance that the inputs in `called` name.
    fn stored_session(&self, called: &BTreeSet<InputId>) -> BTreeSet<FieldUse> {
        // Other tabs write the fields of a room.
        let mut stored = self.session_fields(|_, relation| relation.presence());
        stored.extend(self.inputs.given.iter().cloned());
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
        let lent = self.lent();
        stored.extend(
            self.session_fields(|relation, _| lent.unknown || lent.relations.contains(&relation)),
        );
        let fields = lent.fields.iter().cloned();
        stored.extend(fields.filter(|field| self.in_session(field.relation)));
        // The session keeps what it copied from an instance after the view
        // names another one.
        let exporters = self.fixed(called, &lent);
        let writers = self.writers(called);
        let weights = writers
            .iter()
            .map(|writer| writer.contents.session.len() + writer.fields.len() + 1);
        let weight = weights.sum();
        while self.steps.charge(weight)
            && let Some(writer) = writers.iter().find(|writer| {
                let Writer { fields, contents } = writer;
                contents.holds_stored(&stored, &exporters, &exporters) && !fields.is_subset(&stored)
            })
        {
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

    /// Everything in the plan that writes a value into the session, for a call
    /// to the instance that the inputs in `called` name. A reference is never
    /// such a value, so a field that holds one does not count.
    fn writers(&self, called: &BTreeSet<InputId>) -> Vec<Writer> {
        let plan = self.plan;
        let mut writers = vec![];
        for (&id, def) in &plan.handlers {
            let effects = &def.effects;
            let mut fields = self
                .writes(def)
                .unwrap_or_else(|| self.session_fields(|_, _| true));
            fields.retain(|field| self.in_session(field.relation) && !self.holds_instance(field));
            fields.extend(self.session_fields(|id, _| effects.creates.contains(&id)));
            if fields.is_empty() {
                continue;
            }
            let mut event = Contents::default();
            let (sent, unknown) = self.sent(id, def, None);
            event.stored = unknown;
            let values = sent.iter().flat_map(BTreeMap::values);
            values.for_each(|origin| event.add(&origin.all()));
            let mut used = self.reads(def);
            used.add(&event);
            let mut stores = BTreeMap::new();
            if self.internal(id) {
                used.stored = true;
            } else {
                stores = self.stores(def, &event, &used, called);
                // Another instance in the tab can call an exported verb.
                used.stored |= def.exported_verb.is_some();
            }
            fields.retain(|field| {
                let Some(contents) = stores.remove(field) else {
                    return true;
                };
                let fields = [field.clone()].into();
                writers.push(Writer { fields, contents });
                false
            });
            writers.push(Writer {
                fields,
                contents: used,
            });
        }
        self.bindings(&mut |template, node, event, binding| {
            let EventBindingTarget::FieldRef { reference } = &binding.target else {
                return;
            };
            let place = match reference {
                Binding::Input { input } => self.written(*input),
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

    /// The fields that a handler can write, if the plan says which.
    fn writes(&self, def: &HandlerDef) -> Option<BTreeSet<FieldUse>> {
        let effects = &def.effects;
        let mut fields: BTreeSet<_> = effects.writes.iter().cloned().collect();
        for (parameter, written) in effects.writes_through_parameters.iter() {
            let input = def.state.get(parameter);
            let FieldUse { relation, .. } = input.and_then(|&input| self.written(input))?;
            fields.extend(written.iter().map(|&field| FieldUse { relation, field }));
        }
        Some(fields)
    }

    /// What a handler writes into the fields behind its parameters and what
    /// decides whether it writes it, without the fields that it can also write
    /// in another way. `event` is what its event can hold, and `used` is
    /// everything that it reads or receives. A call to an instance already
    /// shows what decided the call, so this leaves out which instance that is,
    /// and what the call's target exports if `called` names it.
    ///
    /// Another instance in the tab can call an exported verb. Its argument, and
    /// what decided that it runs, then count as stored data. Such a run can make a
    /// call only inside the space, and [`Inputs::given`] has the fields that it
    /// then wrote. So this does not concern a write that only happens together with
    /// a call.
    fn stores(
        &self,
        def: &HandlerDef,
        event: &Contents,
        used: &Contents,
        called: &BTreeSet<InputId>,
    ) -> BTreeMap<FieldUse, Contents> {
        let functions = &self.plan.functions;
        let pure = |id: &FunctionId| {
            let function = functions.get(id.0 as usize);
            function.is_some_and(|function| function.kind == FunctionKind::Pure)
        };
        let function = functions.get(def.function.0 as usize);
        let Some(function) = function.filter(|function| function.calls.iter().all(pure)) else {
            return BTreeMap::new();
        };
        let parameters = (0..function.body.parameters.len() as u32).map(|id| {
            let parameter = ParameterId(id);
            let input = def.state.get(&parameter);
            Traced {
                parameter: Some(parameter),
                contents: input.map_or_else(|| event.clone(), |&input| self.input(input)),
            }
        });
        let mut walk = Walk {
            analysis: self,
            def,
            used,
            conditions: vec![],
            repeated: BTreeSet::new(),
            frames: vec![],
            writes: vec![],
            calls: vec![],
            others: BTreeSet::new(),
            faults: BTreeSet::new(),
        };
        walk.frames.push(Frame::default());
        let parameters = parameters.collect();
        let body = walk.block(&function.body, parameters, &Causes::new(), &[]);
        if body.is_none() {
            return BTreeMap::new();
        }
        let mut in_rows = BTreeSet::new();
        function.body.contains_op(|operation| {
            if let Operation::RowSet { field, .. } = operation {
                in_rows.insert(*field);
            }
            false
        });
        let mut stores = BTreeMap::<_, Contents>::new();
        for write in &walk.writes {
            if !walk.others.contains(&write.field) && !in_rows.contains(&write.field.field) {
                let stored = stores.entry(write.field.clone()).or_default();
                stored.add(&walk.contents(write, called));
                stored.stored |= def.exported_verb.is_some() && write.calls.is_empty();
            }
        }
        stores
    }

    /// The inputs among `named` that nothing in the plan can point at another
    /// instance.
    fn fixed(&self, named: &BTreeSet<InputId>, lent: &Lent) -> BTreeSet<InputId> {
        if named.is_empty() || lent.unknown {
            return BTreeSet::new();
        }
        let mut written = lent.fields.clone();
        for def in self.plan.handlers.values() {
            let Some(fields) = self.writes(def) else {
                return BTreeSet::new();
            };
            written.extend(fields);
        }
        self.bindings(&mut |_, _, _, binding| {
            if let EventBindingTarget::FieldRef {
                reference: Binding::Input { input },
            } = &binding.target
            {
                written.extend(self.written(*input));
            }
        });
        let fixed = |input: &InputId| {
            let place = self.inputs.places.get(input);
            place.is_some_and(|place| {
                !written.contains(place) && !lent.relations.contains(&place.relation)
            })
        };
        named.iter().copied().filter(fixed).collect()
    }

    /// Whether a handler can call an instance that it finds in the export of
    /// another one, or with a query.
    fn finds_instances(&self, def: &HandlerDef) -> bool {
        self.function(def.function).borrows || !def.effects.reads.queries.is_empty()
    }

    /// Everything that a handler reads, apart from its event.
    fn reads(&self, def: &HandlerDef) -> Contents {
        let effects = &def.effects;
        let reads = &effects.reads;
        let context =
            |c: &ContextValue| matches!(c, ContextValue::Owner | ContextValue::SessionKey);
        let body = self.function(def.function);
        // The body can use an input's value without a declared read.
        let Some(used) = used_inputs(self.plan, def) else {
            return Contents::stored();
        };
        if !reads.relations.is_empty()
            || !reads.queries.is_empty()
            || effects.context.iter().any(context)
            || !self.runs_on_reads(def.function)
            || body.borrows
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
            match input.and_then(|&input| self.written(input)) {
                Some(FieldUse { relation, .. }) => fields.iter().for_each(|&field| {
                    contents.add(&self.place(&FieldUse { relation, field }));
                }),
                None => contents.stored = true,
            }
        }
        for field in &reads.fields {
            contents.add(&self.place(field));
        }
        if body.follows {
            contents.follow();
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
                _ if !self.steps.charge(1) => true,
                Operation::MyRole { .. }
                | Operation::ReasonOf { .. }
                | Operation::Issue { .. }
                | Operation::Request { .. } => true,
                Operation::Library { op, .. } => !is_pure(*op) && op.member_parts().is_none(),
                _ => false,
            }) {
                return false;
            }
        }
        true
    }

    /// The field that an input names a writable reference to, if only one of the
    /// plan's fields can be it.
    fn written(&self, input: InputId) -> Option<FieldUse> {
        let found = written_field(self.plan, input)?;
        if let Some(place) = self.inputs.places.get(&input) {
            return Some(place.clone());
        }
        let row = self.plan.relations.get(&found.relation)?.row_type;
        let relations = self.plan.relations.values();
        let same = relations.filter(|relation| relation.row_type == row);
        (same.count() == 1).then_some(found)
    }

    /// The first of the inputs whose value is in this field.
    fn named(&self, field: &FieldUse) -> Option<InputId> {
        self.steps.charge(self.inputs.places.len());
        let mut places = self.inputs.places.iter();
        places.find(|(_, place)| *place == field).map(|(&id, _)| id)
    }

    /// One input for all that take their value from the same field.
    fn name(&self, input: InputId) -> InputId {
        let place = self.inputs.places.get(&input).cloned();
        let place = place.or_else(|| self.written(input));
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

    /// Whether a value of this type can hold a reference to an instance.
    fn holds_reference(&self, ty: TypeId) -> bool {
        let mut pending = vec![ty];
        let mut seen = BTreeSet::new();
        while let Some(ty) = pending.pop() {
            if !seen.insert(ty) {
                continue;
            }
            if !self.steps.charge(1) {
                return true;
            }
            match self.plan.types.get(ty.0 as usize) {
                Some(
                    TypeDef::Optional { value }
                    | TypeDef::Available { value }
                    | TypeDef::Map { value, .. }
                    | TypeDef::Array { element: value }
                    | TypeDef::Set { element: value },
                ) => pending.push(*value),
                Some(TypeDef::Record { fields }) => {
                    pending.extend(fields.values().map(|field| field.ty));
                }
                Some(TypeDef::Row { fields }) => {
                    pending.extend(fields.values().map(|field| field.ty));
                }
                Some(TypeDef::Union { cases }) => pending.extend(cases.values()),
                Some(TypeDef::Reference { kind }) => match kind {
                    RefKind::RowRef { row_type }
                    | RefKind::FieldRef { row_type, .. }
                    | RefKind::Writable { row_type, .. }
                    | RefKind::Collection { row_type } => pending.push(*row_type),
                    RefKind::Instance { .. } | RefKind::PerRowRef { .. } => return true,
                    _ => {}
                },
                None => return true,
                _ => {}
            }
        }
        false
    }

    /// What an export of the instance that `owner` names holds, or a row of it.
    fn export(&self, owner: InputId, ty: TypeId) -> Origin {
        let exports = Contents::exports(self.name(owner));
        if !self.holds_reference(ty) {
            return exports.into();
        }
        let part = |ty| {
            if self.holds_reference(ty) {
                Origin::stored()
            } else {
                exports.clone().into()
            }
        };
        let fields = match self.plan.types.get(ty.0 as usize) {
            Some(TypeDef::Record { fields }) => {
                let fields = fields.iter();
                fields.map(|(&id, field)| (id, part(field.ty))).collect()
            }
            Some(TypeDef::Row { fields }) => {
                let fields = fields.iter();
                fields.map(|(id, field)| (id.0, part(field.ty))).collect()
            }
            _ => return Origin::stored(),
        };
        let mut origin = Origin::from(Parts::Record(fields));
        origin.contents.add(&exports);
        origin
    }

    /// What the value of an input is made from.
    fn input(&self, input: InputId) -> Contents {
        let Some(def) = self.plan.inputs.get(&input) else {
            return Contents::stored();
        };
        if let Some(&owner) = self.inputs.owners.get(&input) {
            return self.export(owner, def.ty).all();
        }
        if self.is_instance(def.ty) {
            return Contents::reference(self.name(input));
        }
        let place = self.written(input).or_else(|| {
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
            return named.map_or_else(Contents::stored, Contents::reference);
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
        let plan = self.plan;
        let steps = plan.rules.len() + plan.effects.len() + plan.handlers.len();
        self.steps.charge(steps);
        plan.rules.values().any(|rule| rule.handler == id)
            || plan.effects.values().any(|e| e.receiver == id)
            || plan.handlers.values().any(|other| {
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
    /// `receiver` is the field of the event that names the called instance.
    fn sent(
        &self,
        id: HandlerId,
        def: &HandlerDef,
        receiver: Option<FieldId>,
    ) -> (Vec<Sent>, bool) {
        let fields = match self.plan.types.get(def.argument_row_type.0 as usize) {
            Some(TypeDef::Row { fields }) if fields.is_empty() => return (vec![], false),
            Some(TypeDef::Row { fields }) => fields,
            _ => return (vec![], true),
        };
        let mut sent = vec![];
        // An event that only names the called instance holds no other data.
        let named = fields.keys().all(|&field| Some(field) == receiver);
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

    /// The fields that a nested component, or an instance that uses an export of
    /// this one, can write.
    fn lent(&self) -> Lent {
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
        let mut lent = Lent::default();
        let exports = plan.interface.text_exports.values();
        lent.fields
            .extend(exports.filter_map(|&input| self.written(input)));
        self.passed(&mut |binding| match binding {
            Binding::Input { input } => match self.written(*input) {
                Some(place) => {
                    lent.fields.insert(place);
                }
                None => {
                    let def = plan.inputs.get(input);
                    lent.unknown |= def.is_none_or(|def| writable(def.ty));
                }
            },
            Binding::Collection { relation } => {
                lent.relations.insert(*relation);
            }
            Binding::FieldRef { .. } => lent.unknown = true,
            Binding::Column { .. } => lent.unknown |= *column,
            Binding::Compute { function } => {
                let function = plan.functions.get(function.0 as usize);
                let signature = function.and_then(|f| plan.types.get(f.signature.0 as usize));
                lent.unknown |= match signature {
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
        lent
    }

    /// Visits every binding that the plan passes to a nested component.
    fn passed(&self, visit: &mut dyn FnMut(&Binding)) {
        let mut pending: Vec<_> = self.plan.templates.values().map(|t| &t.root).collect();
        while let Some(node) = pending.pop()
            && self.steps.charge(1)
        {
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
            self.steps.charge(site.bindings.len());
            site.bindings.values().for_each(&mut *visit);
        }
    }

    /// Visits every event that a template of this plan can send.
    fn bindings(&self, visit: &mut dyn FnMut(TemplateId, &TemplateNode, &Text, &EventBinding)) {
        for (&id, template) in self.plan.templates.iter() {
            let mut pending = vec![&template.root];
            while let Some(node) = pending.pop()
                && self.steps.charge(1)
            {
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
            EventArgument::Compute { function } => {
                let row = Origin::clone(&self.row(id));
                Some(self.call(*function, vec![row], EVENT, &self.known(id)))
            }
            EventArgument::Payload { .. } if enters(node, event) => {
                Some(self.shown(id, node).into())
            }
            EventArgument::Payload { .. }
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
            if !self.steps.charge(1) {
                return Contents::stored();
            }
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
        let view = self.plan.templates.get(&template).map(|t| t.view);
        view.map_or_else(
            || Rc::new(Origin::stored()),
            |view| self.view(view, &self.known(template)),
        )
    }

    /// The arms that the regions around `template` chose in its row.
    fn known(&self, template: TemplateId) -> Known {
        let mut known = Known::new();
        let Some(view) = self.plan.templates.get(&template).map(|t| t.view) else {
            return known;
        };
        // The outer regions come first. Each one can expose the site of the
        // next selector.
        for (selector, arm) in self.conditions.get(&template).into_iter().flatten() {
            if let Some(site) = self.view(view, &known).field(selector.0).site {
                known.insert(site, *arm);
            }
        }
        known
    }

    /// Traces the rows of a view. All of them have the same origin.
    fn view(&self, id: ViewId, known: &Known) -> Rc<Origin> {
        let key = (id, known.clone());
        if let Some(row) = self.rows.borrow().get(&key)
            && self.steps.charge(row.weight())
        {
            return row.clone();
        }
        let query = self.plan.views.get(&id).map(|view| view.query);
        let query = query.and_then(|query| self.plan.queries.get(&query));
        let row = query.map_or_else(Origin::stored, |query| {
            self.node(query, query.output.node, known, 0).row
        });
        let row = Rc::new(row);
        self.rows.borrow_mut().insert(key, row.clone());
        row
    }

    /// Traces the rows that a node of a query returns. The arms in `known` hold
    /// for the row that the page shows, and for the rows it is made from.
    fn node(&self, query: &QueryDef, id: NodeId, known: &Known, depth: usize) -> Rows {
        let node = query.nodes.get(id.0 as usize);
        let Some(node) = node.filter(|_| depth < MAX_DEPTH && self.steps.charge(1)) else {
            return Origin::stored().into();
        };
        let argument = |argument: &QueryArgument| self.query_argument(query, argument);
        let trace = |id: NodeId, known: &Known| self.node(query, id, known, depth + 1);
        let from = |edge: &QueryEdge| trace(edge.node, known);
        // An array of rows also holds the rows that the page shows elsewhere,
        // which can have taken other arms.
        let every = |edge: &QueryEdge| trace(edge.node, &Known::new());
        let array = |edge: &QueryEdge| Origin::from(every(edge).all());
        // The arrays come first, and the values that all rows share last.
        let supplied = |sources: &[QueryEdge], arguments: &[QueryArgument]| {
            let (own, shared) = QueryArgument::split_shared(arguments);
            let mut supplied: Vec<_> = sources.iter().map(array).collect();
            supplied.extend(own.iter().map(argument));
            if let Some(function) = QueryArgument::shared_function(shared) {
                let values = self.call(function, supplied.clone(), id.0, &Known::new());
                supplied.extend(shared.iter().map(|argument| match argument {
                    QueryArgument::Shared { field, .. } => values.field(*field).all().into(),
                    _ => Origin::stored(),
                }));
            }
            supplied
        };
        // A function that returns rows returns an array of them.
        let call = |function: &FunctionId, parameters| {
            let Origin {
                contents, parts, ..
            } = self.call(*function, parameters, id.0, known);
            match parts {
                Parts::Single(row) => {
                    let mut row = *row;
                    row.select(&contents);
                    Rows { row, set: contents }
                }
                parts => {
                    let mut row = Origin::from(parts);
                    row.contents.add(&contents);
                    row.into()
                }
            }
        };
        // A function that chooses or orders rows receives `count` of them.
        let chosen = |edge: &QueryEdge, function: FunctionId, count: usize| {
            let Rows { row, set } = every(edge);
            let decides = self.call(function, vec![row; count], id.0, &Known::new());
            let mut rows = from(edge);
            rows.select(&decides.all());
            rows.select(&set);
            rows
        };
        match &node.operator {
            Operator::Input { input, arguments } => {
                let row = match self.inputs.owners.get(input) {
                    Some(&owner) => self.export(owner, node.row_type),
                    None => self.input(*input).into(),
                };
                let set = row.contents.clone();
                let mut rows = Rows { row, set };
                for value in arguments.values() {
                    rows.select(&argument(value).all());
                }
                rows
            }
            Operator::Members { from: edge, .. } => Origin::from(from(edge).all()).into(),
            Operator::Filter {
                from: edge,
                predicate,
            } => chosen(edge, *predicate, 1),
            Operator::Sort {
                from: edge,
                compare,
            } => chosen(edge, *compare, 2),
            Operator::Window { from: edge, spec } => {
                let mut rows = from(edge);
                let Rows { row, set } = every(edge);
                rows.select(&set);
                for key in &spec.order {
                    if let OrderColumn::Field { field } = key.column {
                        rows.select(&row.field(field.0).all());
                    }
                }
                let anchor = match &spec.anchor {
                    WindowAnchor::Cursor { value } => Some(value),
                    WindowAnchor::Start | WindowAnchor::End | WindowAnchor::Slice => None,
                };
                for value in anchor.into_iter().chain(&spec.offset).chain([&spec.count]) {
                    rows.select(&argument(value).all());
                }
                rows
            }
            Operator::Map {
                from: edge,
                function,
                sub_key: None,
            } => {
                let Rows { row, set } = from(edge);
                let row = call(function, vec![row]).row;
                Rows { row, set }
            }
            Operator::Apply { sources, function } => {
                call(function, sources.iter().map(array).collect())
            }
            Operator::ApplyWithArguments {
                sources,
                arguments,
                function,
                ..
            } => call(function, supplied(sources, arguments)),
            Operator::Project {
                from: edge,
                sources,
                arguments,
                function,
                filter,
                first,
            } => {
                let mut rows = from(edge);
                // The first row that passes depends on all of them.
                if *first {
                    rows.select(&every(edge).set);
                }
                // The function receives the row last.
                let mut parameters = supplied(sources, arguments);
                parameters.push(rows.row.clone());
                let result = call(function, parameters).row;
                if !*filter {
                    let Rows { set, .. } = rows;
                    return Rows { row: result, set };
                }
                rows.select(&result.all());
                if *first && !known.is_empty() {
                    rows.select(&trace(id, &Known::new()).set);
                }
                rows
            }
            _ => Origin::stored().into(),
        }
    }

    fn query_argument(&self, query: &QueryDef, argument: &QueryArgument) -> Origin {
        let parameter = |id: &ParameterId| {
            self.steps.charge(query.parameters.len());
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

    /// Traces the result of a function. A form that is not modeled makes the
    /// result depend on every parameter. `caller` is the node that calls it.
    fn call(
        &self,
        function: FunctionId,
        parameters: Vec<Origin>,
        caller: u32,
        known: &Known,
    ) -> Origin {
        let Some(def) = self.plan.functions.get(function.0 as usize) else {
            return Origin::stored();
        };
        let mut all = Contents::default();
        parameters.iter().for_each(|p| all.add(&p.all()));
        // A local value can come from any instruction before.
        if def.body.parameters.len() == parameters.len() && def.locals.is_empty() {
            let parameters = (0..).zip(parameters).map(|(index, origin)| Origin {
                site: Some(vec![caller, PARAMETERS, index]),
                ..origin
            });
            let site = &mut vec![caller];
            let result = self.block(&def.body, parameters.collect(), site, known, true);
            if let Some(Some(origin)) = result {
                return origin;
            }
        }
        self.function(function).result(all).into()
    }

    fn value(&self, values: &[Origin], id: &ValueId) -> Origin {
        match values.get(id.0 as usize) {
            Some(value) if self.steps.charge(value.weight()) => value.clone(),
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
        let mut types = block.parameters.clone();
        for (index, instruction) in block.instructions.iter().enumerate() {
            let operation = &instruction.operation;
            // The instructions after it do not always run.
            if operation.may_leave_block() {
                return None;
            }
            site.push(index as u32);
            let result = self.operation(operation, &values, site, known);
            site.pop();
            let Some(mut result) = result else {
                return Some(None);
            };
            if self.borrows(instruction) {
                result = Origin::stored();
            }
            // Several values can name the collection that changes.
            if self.body(operation).changes {
                let used = self.computed(operation, &values).all();
                for (value, ty) in values.iter_mut().zip(&types) {
                    if self.collects(*ty) {
                        value.select(&used);
                    }
                }
            }
            if let Some(ty) = instruction.result {
                values.push(result);
                types.push(ty);
            }
        }
        match &block.exit {
            Exit::Yield { value: Some(id) } if !outer => Some(Some(self.value(&values, id))),
            Exit::Return { value: Some(id) } if outer => Some(Some(self.value(&values, id))),
            Exit::Fault { .. } | Exit::InvalidValue => Some(None),
            _ => None,
        }
    }

    /// Whether a value of this type can name a collection that changes.
    fn collects(&self, ty: TypeId) -> bool {
        let mut pending = vec![ty];
        let mut seen = BTreeSet::new();
        while let Some(ty) = pending.pop() {
            if !seen.insert(ty) {
                continue;
            }
            if !self.steps.charge(1) {
                return true;
            }
            match self.plan.types.get(ty.0 as usize) {
                Some(
                    TypeDef::Bool
                    | TypeDef::Number
                    | TypeDef::Int
                    | TypeDef::Decimal { .. }
                    | TypeDef::String
                    | TypeDef::Enum { .. }
                    | TypeDef::Reference { .. },
                ) => {}
                Some(TypeDef::Optional { value }) => pending.push(*value),
                Some(TypeDef::Record { fields }) => {
                    pending.extend(fields.values().map(|field| field.ty));
                }
                Some(TypeDef::Row { fields }) => {
                    pending.extend(fields.values().map(|field| field.ty));
                }
                _ => return true,
            }
        }
        false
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
        if !self.steps.charge(1) {
            return Some(Origin::stored());
        }
        let value = |id: &ValueId| self.value(values, id);
        let mut result = match operation {
            Copy { value: id } => return Some(value(id)),
            OptionalSome { value: id } | OptionalGet { value: id } => value(id),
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
        let mut operands = Contents::default();
        operation.operands(|id| operands.add(&self.value(values, id).all()));
        self.body(operation).result(operands).into()
    }

    /// Whether an instruction takes a reference to an instance from an export.
    fn borrows(&self, instruction: &Instruction) -> bool {
        follows(&instruction.operation)
            && instruction.result.is_none_or(|ty| self.holds_reference(ty))
    }

    /// What a function does, including those that it calls.
    fn function(&self, id: FunctionId) -> Body {
        if let Some(&body) = self.functions.borrow().get(&id) {
            return body;
        }
        let body = self.run(vec![], [id].into());
        self.functions.borrow_mut().insert(id, body);
        body
    }

    /// What an operation does, including its blocks and the functions it calls.
    fn body(&self, operation: &Operation) -> Body {
        let mut blocks = vec![];
        operation.push_blocks(&mut blocks);
        let called = called(operation).into_iter().collect();
        let inner = self.run(blocks, called);
        Body {
            computes: is_computation(operation) && inner.computes,
            changes: is_change(operation) || inner.changes,
            follows: follows(operation) || inner.follows,
            borrows: inner.borrows,
            throws: inner.throws,
            sends: is_member_call(operation) || inner.sends,
        }
    }

    /// What `blocks` and the functions in `called` do.
    fn run<'p>(&'p self, mut blocks: Vec<&'p Block>, called: BTreeSet<FunctionId>) -> Body {
        let mut body = Body {
            computes: true,
            changes: false,
            follows: false,
            borrows: false,
            throws: false,
            sends: false,
        };
        let mut functions: Vec<_> = called.iter().copied().collect();
        let mut seen = called;
        loop {
            while let Some(block) = blocks.pop() {
                body.throws |= matches!(block.exit, Exit::Fault { .. });
                for instruction in &block.instructions {
                    let operation = &instruction.operation;
                    let borrows = self.borrows(instruction);
                    body.computes &= is_computation(operation) && !borrows;
                    body.changes |= is_change(operation);
                    body.follows |= follows(operation);
                    body.borrows |= borrows;
                    body.sends |= is_member_call(operation);
                    operation.push_blocks(&mut blocks);
                    functions.extend(self::called(operation).filter(|&id| seen.insert(id)));
                    if !self.steps.charge(1) {
                        return Body {
                            computes: false,
                            changes: true,
                            follows: true,
                            borrows: true,
                            throws: true,
                            sends: true,
                        };
                    }
                }
            }
            let Some(id) = functions.pop() else {
                return body;
            };
            body.computes &= self.plan.reads_nothing(id);
            blocks.extend(self.plan.functions.get(id.0 as usize).map(|f| &f.body));
        }
    }
}

/// Positions in [`Walk::conditions`], each with what it is known to have chosen.
type Causes = BTreeMap<usize, Side>;

/// What an instruction that runs shows about a condition before it.
#[derive(Clone, Copy, Eq, PartialEq)]
enum Side {
    /// The condition chose this block of its operation.
    Block(u32),
    /// It chose one of the blocks that go on at a place in the handler. The
    /// number names the place: that many conditions come before it.
    After(usize),
}

/// Follows what a handler writes into the fields behind its parameters.
struct Walk<'a, 'b> {
    analysis: &'b Analysis<'a>,
    def: &'b HandlerDef,
    /// Everything that the handler reads or receives.
    used: &'b Contents,
    /// What each condition in the handler is made from.
    conditions: Vec<Contents>,
    /// The conditions that can turn out differently in each turn of a loop.
    repeated: BTreeSet<usize>,
    /// The operations around the current block, below the handler itself.
    frames: Vec<Frame>,
    writes: Vec<Write>,
    /// All calls of the handler, in any of its blocks: the instance, if only
    /// one is possible, and what decides whether the call is reached.
    calls: Vec<(Option<InputId>, Causes)>,
    /// The fields that something else than a `FieldSet` can write.
    others: BTreeSet<FieldUse>,
    /// The conditions that decide whether the handler ends with a fault.
    faults: BTreeSet<usize>,
}

/// An operation with blocks.
#[derive(Default)]
struct Frame {
    /// Its own condition, which is the first one inside it.
    first: usize,
    /// What its result is made from.
    result: Contents,
    /// The block of the operation that is being followed.
    block: u32,
    /// The blocks after which the next instruction can run.
    open: BTreeSet<u32>,
    /// The instances that the handler has called whenever that one runs, as in
    /// [`Sending`].
    called: Option<BTreeSet<Option<InputId>>>,
    /// What decides whether the rest of its current block is skipped. A
    /// condition has the block that it chose if only that one goes on.
    skipped: BTreeMap<usize, Option<u32>>,
    /// The values that the next turn of a loop receives.
    turn: Option<Vec<Traced>>,
    /// Whether the next turn can differ from those that were followed.
    grew: bool,
}

/// What an instruction leaves behind.
#[derive(Default)]
struct Outcome {
    /// What its result is made from.
    contents: Contents,
    /// The instances that it has called if the next instruction runs, as in
    /// [`Sending`].
    called: BTreeSet<Option<InputId>>,
}

impl From<Contents> for Outcome {
    fn from(contents: Contents) -> Self {
        Self {
            contents,
            ..Self::default()
        }
    }
}

impl Frame {
    fn outcome(self) -> Outcome {
        Outcome {
            contents: self.result,
            called: self.called.unwrap_or_default(),
        }
    }
}

struct Write {
    field: FieldUse,
    value: Contents,
    /// Whether the value is or holds a collection.
    collects: bool,
    /// What decides whether it is reached.
    causes: Causes,
    /// The calls that run if it does.
    calls: Vec<Sending>,
}

/// A call that a handler makes.
#[derive(Clone)]
struct Sending {
    /// The input that names the called instance, if only one is possible.
    instance: Option<InputId>,
    /// What decides whether it is reached.
    causes: Causes,
}

impl Walk<'_, '_> {
    /// What the field shows after a write. `called` is as in
    /// [`Analysis::stores`].
    fn contents(&self, write: &Write, called: &BTreeSet<InputId>) -> Contents {
        let mut contents = write.value.clone();
        let mut add = |condition: &usize, shown: &dyn Fn(&Sending, bool) -> bool| {
            let mut condition = self.conditions[*condition].clone();
            for call in &write.calls {
                let Some(instance) = &call.instance else {
                    continue;
                };
                if shown(call, false) {
                    condition.references.remove(instance);
                }
                if called.contains(instance) && shown(call, true) {
                    condition.exports.remove(instance);
                }
            }
            contents.add(&condition);
        };
        for cause in write.causes.keys() {
            add(cause, &|call, exports| self.shows(call, *cause, exports));
        }
        // A fault undoes the write and the call.
        self.faults
            .iter()
            .for_each(|fault| add(fault, &|_, _| true));
        contents
    }

    /// Whether `call` shows how the condition `cause` turned out. It does not
    /// if the handler can call the same instance after another outcome. For
    /// what the instance `exports`, that includes calls through other inputs,
    /// which can name the same instance, and other turns of a loop.
    fn shows(&self, call: &Sending, cause: usize, exports: bool) -> bool {
        if exports && self.repeated.contains(&cause) {
            return false;
        }
        let Some(side) = call.causes.get(&cause) else {
            return false;
        };
        let steps = self.calls.len() + call.causes.len();
        self.analysis.steps.charge(steps)
            && self.calls.iter().all(|(instance, causes)| {
                !exports && instance.is_some() && *instance != call.instance
                    || causes.get(&cause) == Some(side)
                    // An earlier condition decides which of the two can run.
                    || call.causes.range(..cause).any(|(earlier, side)| {
                        !self.repeated.contains(earlier) && matches!(
                            (side, causes.get(earlier)),
                            (Side::Block(one), Some(Side::Block(other))) if one != other
                        )
                    })
            })
    }

    /// Follows a block of the last frame. `causes` decide whether it runs, and
    /// `calls` come before it. The result is `None` if the handler has a form
    /// that is not followed.
    fn block(
        &mut self,
        block: &Block,
        mut values: Vec<Traced>,
        causes: &Causes,
        calls: &[Sending],
    ) -> Option<()> {
        let analysis = self.analysis;
        let mut types = block.parameters.clone();
        let mut causes = causes.clone();
        let mut calls = calls.to_vec();
        // The writes after which nothing has skipped the rest of the block.
        let mut reached = self.writes.len();
        self.frames.last_mut()?.skipped.clear();
        for instruction in &block.instructions {
            let operation = &instruction.operation;
            if !analysis.steps.charge(values.len() + causes.len() + 1) {
                return None;
            }
            let outcome = self.instruction(instruction, &values, &types, &causes, &calls)?;
            for (&condition, &block) in &self.frames.last()?.skipped {
                causes.entry(condition).or_insert_with(|| {
                    reached = self.writes.len();
                    block.map_or(Side::After(self.conditions.len()), Side::Block)
                });
            }
            for instance in outcome.called {
                if calls.iter().any(|call| call.instance == instance) {
                    continue;
                }
                let causes = causes.clone();
                let call = Sending { instance, causes };
                let writes = &mut self.writes[reached..];
                writes
                    .iter_mut()
                    .for_each(|write| write.calls.push(call.clone()));
                calls.push(call);
            }
            // Several values can name the collection that changes.
            if analysis.body(operation).changes {
                for (value, ty) in values.iter_mut().zip(&types) {
                    if analysis.collects(*ty) {
                        value.contents.add(self.used);
                    }
                }
                let writes = self.writes.iter_mut().filter(|write| write.collects);
                writes.for_each(|write| write.value.add(self.used));
            }
            if let Some(ty) = instruction.result {
                types.push(ty);
                values.push(Traced {
                    parameter: None,
                    contents: outcome.contents,
                });
            }
        }
        let carried = |walk: &Self, ids: &[ValueId]| -> Vec<_> {
            ids.iter().map(|id| walk.value(&values, id)).collect()
        };
        match &block.exit {
            Exit::Yield { value } => {
                let last = self.frames.len() - 1;
                self.leave(last, &causes);
                self.go_on(last, &calls);
                for value in carried(self, value.as_slice()) {
                    self.frames[last].result.add(&value.contents);
                }
                Some(())
            }
            Exit::Branch { target } => {
                let carried = carried(self, &target.arguments);
                self.branch(target, carried, &causes, &calls)
            }
            Exit::BranchIf { condition, yes, no } => {
                let condition = self.value(&values, condition).contents;
                let condition = self.condition(condition);
                causes.insert(condition, Side::After(condition));
                for target in [yes, no] {
                    let carried = carried(self, &target.arguments);
                    self.branch(target, carried, &causes, &calls)?;
                }
                Some(())
            }
            Exit::Return { .. } => {
                self.leave(0, &causes);
                Some(())
            }
            Exit::Fault { .. } => {
                self.faults.extend(causes.keys());
                Some(())
            }
            // The compiler ends a block so only where the types exclude it. The
            // runtime's own labels do count it.
            Exit::InvalidValue => Some(()),
        }
    }

    /// Follows the end of a block that goes on at another operation.
    fn branch(
        &mut self,
        branch: &Branch,
        carried: Vec<Traced>,
        causes: &Causes,
        calls: &[Sending],
    ) -> Option<()> {
        let target = self.frames.len().checked_sub(1 + branch.depth as usize)?;
        self.leave(target, causes);
        let first = self.frames[target].first;
        let mut chosen = Contents::default();
        for (&cause, _) in causes.range(first..) {
            chosen.add(&self.conditions[cause]);
        }
        if branch.kind == BranchKind::Leave {
            self.go_on(target, calls);
        }
        let frame = &mut self.frames[target];
        match branch.kind {
            BranchKind::Leave => {
                carried
                    .iter()
                    .for_each(|value| frame.result.add(&value.contents));
                frame.result.add(&chosen);
            }
            BranchKind::Continue => {
                let turn = frame.turn.as_mut()?;
                if turn.len() != carried.len() {
                    return None;
                }
                for (next, value) in turn.iter_mut().zip(carried) {
                    let before = next.clone();
                    if value.parameter.is_none() || value.parameter != next.parameter {
                        next.parameter = None;
                        next.contents.add(&chosen);
                    }
                    next.contents.add(&value.contents);
                    frame.grew |= *next != before;
                }
            }
        }
        Some(())
    }

    /// Notes that the instruction after the operation in the frame `target` can
    /// run after `calls`.
    fn go_on(&mut self, target: usize, calls: &[Sending]) {
        let frame = &mut self.frames[target];
        frame.open.insert(frame.block);
        let mut called: BTreeSet<_> = calls.iter().map(|call| call.instance).collect();
        if let Some(before) = &frame.called {
            called.retain(|instance| before.contains(instance));
        }
        frame.called = Some(called);
    }

    /// Notes that `causes` decide whether the current block goes on at the
    /// operation in the frame `target` or outside of it.
    fn leave(&mut self, target: usize, causes: &Causes) {
        let last = self.frames.len() - 1;
        for frame in &mut self.frames[target..last] {
            frame
                .skipped
                .extend(causes.keys().map(|&cause| (cause, None)));
        }
        // They also decide whether a loop takes another turn.
        for frame in &mut self.frames[target..] {
            if frame.turn.is_some() {
                let mut contents = self.conditions[frame.first].clone();
                for (&cause, _) in causes.range(frame.first + 1..) {
                    contents.add(&self.conditions[cause]);
                }
                frame.grew |= contents != self.conditions[frame.first];
                self.conditions[frame.first] = contents;
            }
        }
    }

    fn condition(&mut self, contents: Contents) -> usize {
        let condition = self.conditions.len();
        self.conditions.push(contents);
        if self.frames.iter().any(|frame| frame.turn.is_some()) {
            self.repeated.insert(condition);
        }
        condition
    }

    fn instruction(
        &mut self,
        instruction: &Instruction,
        values: &[Traced],
        types: &[TypeId],
        causes: &Causes,
        calls: &[Sending],
    ) -> Option<Outcome> {
        let analysis = self.analysis;
        let operation = &instruction.operation;
        let value = |walk: &Self, id: &ValueId| walk.value(values, id);
        match operation {
            Operation::FieldGet { reference } => {
                return Some(value(self, reference).contents.into());
            }
            Operation::FieldSet {
                reference,
                value: id,
            } => {
                let field = self.place(value(self, reference).parameter?)?;
                let ty = types.get(id.0 as usize);
                self.writes.push(Write {
                    field,
                    value: value(self, id).contents,
                    collects: ty.is_none_or(|&ty| analysis.collects(ty)),
                    causes: causes.clone(),
                    calls: calls.to_vec(),
                });
                return Some(Outcome::default());
            }
            Operation::Block { arm } => {
                return self.arms([&**arm], values, Contents::default(), causes, calls);
            }
            Operation::If { condition, yes, no } => {
                let condition = value(self, condition).contents;
                return self.arms([&**yes, &**no], values, condition, causes, calls);
            }
            Operation::Switch {
                value: id,
                arms,
                default,
            } => {
                let chosen = value(self, id).contents;
                let arms = arms.values().chain(default.as_deref());
                return self.arms(arms, values, chosen, causes, calls);
            }
            Operation::Loop { initial, body } => {
                let turn = initial.iter().map(|id| value(self, id)).collect();
                return self.turns(body, turn, causes, calls);
            }
            _ => {}
        }
        let mut operands = Contents::default();
        let mut parameters = vec![];
        operation.operands(|id| {
            let value = value(self, id);
            operands.add(&value.contents);
            parameters.extend(value.parameter);
        });
        let places: Vec<_> = parameters
            .into_iter()
            .filter_map(|id| self.place(id))
            .collect();
        self.others.extend(places);
        // A local value can come from any instruction before.
        let local = matches!(operation, Operation::LocalGet { .. });
        let body = analysis.body(operation);
        let contents = if body.computes && !local && !analysis.borrows(instruction) {
            body.result(operands)
        } else {
            self.used.clone()
        };
        if body.throws {
            self.faults.extend(causes.keys());
            let fault = self.condition(contents.clone());
            self.faults.insert(fault);
        }
        let mut called = BTreeSet::new();
        if let Operation::SendMember { member, .. } = operation {
            let named = value(self, member).contents.only_reference();
            called.insert(named.first().copied());
        }
        if body.sends {
            let instance = called.first().copied().flatten();
            self.calls.push((instance, causes.clone()));
        }
        Some(Outcome { contents, called })
    }

    /// Follows the blocks of an operation, one of which runs. `chosen` is what
    /// decides which one.
    fn arms<'p>(
        &mut self,
        arms: impl IntoIterator<Item = &'p Arm>,
        values: &[Traced],
        chosen: Contents,
        causes: &Causes,
        calls: &[Sending],
    ) -> Option<Outcome> {
        let first = self.condition(chosen.clone());
        self.frames.push(Frame {
            first,
            result: chosen,
            ..Frame::default()
        });
        let mut causes = causes.clone();
        for (block, arm) in (0..).zip(arms) {
            self.frames.last_mut()?.block = block;
            causes.insert(first, Side::Block(block));
            let arguments = arm.arguments.iter().map(|id| self.value(values, id));
            self.block(&arm.body, arguments.collect(), &causes, calls)?;
        }
        let frame = self.frames.pop()?;
        // Going on then shows which block ran.
        if let (1, Some(&block)) = (frame.open.len(), frame.open.first())
            && let Some(skipped) = self.frames.last_mut()?.skipped.get_mut(&first)
        {
            *skipped = Some(block);
        }
        Some(frame.outcome())
    }

    /// Follows a loop until another turn adds nothing.
    fn turns(
        &mut self,
        body: &Block,
        turn: Vec<Traced>,
        causes: &Causes,
        calls: &[Sending],
    ) -> Option<Outcome> {
        let first = self.condition(Contents::default());
        self.repeated.insert(first);
        let mut causes = causes.clone();
        causes.insert(first, Side::Block(0));
        self.frames.push(Frame {
            first,
            turn: Some(turn),
            ..Frame::default()
        });
        let before = (self.writes.len(), self.calls.len());
        loop {
            // The last turn has everything that those before it had.
            self.writes.truncate(before.0);
            self.calls.truncate(before.1);
            let frame = self.frames.last_mut()?;
            frame.grew = false;
            let turn = frame.turn.clone()?;
            self.block(body, turn, &causes, calls)?;
            if !self.frames.last()?.grew {
                return Some(self.frames.pop()?.outcome());
            }
        }
    }

    fn value(&self, values: &[Traced], id: &ValueId) -> Traced {
        let value = values.get(id.0 as usize).cloned();
        value.unwrap_or_else(|| Traced {
            parameter: None,
            contents: self.used.clone(),
        })
    }

    /// The field that a parameter is a reference to.
    fn place(&self, parameter: ParameterId) -> Option<FieldUse> {
        let input = self.def.state.get(&parameter)?;
        self.analysis.written(*input)
    }
}

/// The function that an operation calls.
fn called(operation: &Operation) -> Option<FunctionId> {
    match operation {
        Operation::Call { function, .. }
        | Operation::ArraySort {
            compare: function, ..
        } => Some(*function),
        _ => None,
    }
}

/// Whether an operation calls a verb of the instance that a reference names.
fn is_member_call(operation: &Operation) -> bool {
    matches!(operation, Operation::SendMember { .. })
}

/// Whether an operation reads an export through a reference to its instance.
fn follows(operation: &Operation) -> bool {
    matches!(operation, Operation::Library { op, .. } if op.member_parts().is_some())
}

/// Whether an operation changes a collection in place.
fn is_change(operation: &Operation) -> bool {
    use Operation::*;
    matches!(
        operation,
        ArrayPush { .. }
            | ArraySet { .. }
            | ArrayPop { .. }
            | ArrayShift { .. }
            | ArraySplice { .. }
            | ArrayReverse { .. }
            | ArrayFill { .. }
            | ArraySort { .. }
            | MapSet { .. }
            | MapDelete { .. }
            | MapClear { .. }
            | SetAdd { .. }
            | SetDelete { .. }
            | SetClear { .. }
    )
}

/// Whether an operation reads nothing besides its operands and the function's
/// own locals, and has no effect outside. This does not cover its blocks and
/// the function that it calls.
fn is_computation(operation: &Operation) -> bool {
    use Operation::*;
    if let Library { op, .. } = operation {
        return is_pure(*op) || op.member_parts().is_some();
    }
    is_change(operation)
        || matches!(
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
                | ArraySlice { .. }
                | ArrayConcat { .. }
                | MapNew { .. }
                | MapGet { .. }
                | MapHas { .. }
                | MapSize { .. }
                | MapEntries { .. }
                | SetNew { .. }
                | SetHas { .. }
                | SetSize { .. }
                | SetValues { .. }
                | RefEq { .. }
                | RowGet { .. }
                | Block { .. }
                | If { .. }
                | Switch { .. }
                | Loop { .. }
                | Call { .. }
                | LocalGet { .. }
                | LocalSet { .. }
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
