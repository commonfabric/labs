//! A query returns one projected row for a scalar output or a JSX frame.
//! The template and event bindings refer only to fields of that projection.
use super::*;
use crate::limits::Budget;
use commonfabric_core_ir::plan::Function;
use commonfabric_core_oplib::profile::BootstrapLibraryOp as Op;
use commonfabric_core_oplib::{Fuel, numeric::to_decimal};
use commonfabric_core_verify::{component_hands_out, component_stands_alone, hands_out_inside};
mod application;
mod first;
mod guest;
mod late;
mod list;
mod presence;
mod selection;
mod shared;
mod style;
pub(super) use shared::TOTAL_WORK as SHARE_WORK;
pub(super) use style::TOTAL_WORK as STYLE_WORK;

const COLLECTION_MUTATION: &str =
    "A keyed JSX list cannot replay a source across a collection mutation or local assignment.";

/// The rule for what a page shows of a list of the tab.
const TAB_LIST: &str = "CLIENT-142";

/// Says when a place in a view cannot show the list `name` of the tab.
fn empty_tab_list(name: &str) -> String {
    format!(
        "When the server computes this part of the view, it shows no rows of the `PerSession` list `{name}` because only the browser has them. Keep the list in a `PerUser` field instead."
    )
}

pub(super) enum ComputedBound {
    Query(QueryArgument, Option<Parameter>, Trace),
    Snapshot(&'static str),
}

pub(super) struct ProjectionSnapshot {
    base: Frame,
    params: Vec<Parameter>,
    start: (usize, usize),
}

impl ProjectionSnapshot {
    fn new(f: &Frame, params: &[Parameter], budget: &mut Budget) -> Result<Self> {
        // Frame clones share the allocation counter, which advances as
        // enclosing guards allocate their own collections.
        Ok(Self {
            base: f.clone_with_budget(budget)?,
            params: params.to_vec(),
            start: f.callback_start(),
        })
    }
}

pub(super) struct ExtraArms {
    candidates: std::ops::RangeInclusive<u32>,
    reserved: Set<u32>,
}

/// A conditional binding can be absent from some arms. Each present
/// binding signs the disclosures of this control in its own template.
#[derive(Default)]
struct ControlEvents<'a> {
    pending: Vec<(Text, &'a Expression<'a>)>,
    disclosed: Option<Vec<ValueId>>,
    paired: bool,
    /// The elements in the control, and itself, that hand out that they are there.
    placed: Vec<(String, String, Span)>,
    /// The opening tag of the control.
    tag: Span,
}

/// The part of a capture that the binding computes from the projected row.
enum Deferred {
    Present(TypeId),
    Concat { literal: ConstantId, prefix: bool },
}

struct Projection {
    item: bool,
    view: ViewId,
    values: Vec<(FieldId, Value)>,
    holes: Map<HoleId, Hole>,
    nodes: u32,
    disclosures: Vec<Vec<ValueId>>,
    /// The file and the place of each control in `disclosures`.
    controls: Vec<(String, Span)>,
    /// Each act travels as the scalar holes signed by the existing review.
    access: Vec<(ValueId, Vec<HoleId>)>,
    /// For each entry of `disclosures`, the error for a control that sends more.
    undisclosed: Vec<Error>,

    forwarded_columns: Map<ValueId, (ValueId, FieldId)>,
    editors: PlanMap<HoleId, InputId>,
    private_texts: Vec<(HoleId, PrivateText)>,
    deferred: Map<FieldId, Deferred>,
    /// Properties that take public data only, with their names and places.
    public: Vec<(FieldId, String, Error)>,
    /// The columns of all properties that a private value makes the server refuse.
    public_only: Set<u32>,
    /// The conditions around elements that hand out that they are there, with the
    /// names and places of these elements.
    placed: Vec<(FieldId, String, Error)>,
    /// The Boolean column that brings a template of its own to an element in
    /// here, and the value for which it does.
    gate: Option<(FieldId, u32)>,
}

// Each spelling of item.title may emit another RowResolve and RowGet.
// Match the owner parameter and column, never the value.
fn row_column(frame: &Frame, value: ValueId) -> Option<(ValueId, FieldId)> {
    let Operation::RowGet { row, field } = frame.definition(value)? else {
        return None;
    };
    let row = match frame.definition(*row) {
        Some(Operation::RowResolve { row, .. }) => *row,
        _ => *row,
    };
    Some((row, *field))
}

impl Projection {
    fn new(view: ViewId) -> Self {
        Self {
            view,
            item: false,
            values: vec![],
            holes: Map::new(),
            nodes: 0,
            disclosures: vec![],
            controls: vec![],
            access: vec![],
            undisclosed: vec![],
            forwarded_columns: Map::new(),
            editors: PlanMap::new(),
            private_texts: vec![],
            deferred: Map::new(),
            public: vec![],
            public_only: Set::new(),
            placed: vec![],
            gate: None,
        }
    }

    fn column(&mut self, v: Value) -> FieldId {
        let field = FieldId(self.values.len() as u32);
        self.values.push((field, v));
        field
    }

    /// A displayed string and a literal can travel separately until a press
    /// needs their concatenation. This keeps a complete address out of the
    /// projection when a link to that address has no release.
    fn joined_text(&self, frame: &Frame, field: FieldId) -> Option<(ValueId, Deferred)> {
        let value = &self.values[field.0 as usize].1;
        let Operation::Library { op, arguments, .. } = frame.definition(value.id)? else {
            return None;
        };
        let &[left, right] = arguments.as_slice() else {
            return None;
        };
        if op.0 != Op::StringConcat as u32 {
            return None;
        }
        for (fixed, text, prefix) in [(left, right, true), (right, left, false)] {
            if let Some(Operation::Constant { constant }) = frame.definition(fixed)
                && frame.types[text.0 as usize] == value.ty
                && self.holes.values().any(|hole| {
                    matches!(hole.sink, SinkClass::Text | SinkClass::Title)
                        && self.values[hole.field.0 as usize].1.id == text
                })
            {
                return Some((
                    text,
                    Deferred::Concat {
                        literal: *constant,
                        prefix,
                    },
                ));
            }
        }
        None
    }

    /// Marks the next column as a property whose value leaves the page.
    fn public_property(&mut self, tag: &str, key: &str, at: Error) {
        let field = FieldId(self.values.len() as u32);
        self.public.push((field, format!("{tag} {key}"), at));
        self.public_only.insert(field.0);
    }

    fn hole(&mut self, v: Value, sink: SinkClass) -> HoleId {
        let id = HoleId(self.holes.len() as u32);
        let ty = v.ty;
        let field = self.column(v);
        self.holes.insert(id, Hole { field, ty, sink });
        id
    }
}

/// Explains why the verifier refuses a control whose press no field declares.
pub(super) fn undeclared_control(plan: &ExecutablePlan) -> Option<((TemplateId, u32), String)> {
    let name = |c: &UiContract| format!("`{}` on `{}`", c.action, c.trusted_pattern);
    for (&id, template) in &plan.templates {
        for (node, site) in template.reviewed_sites() {
            let EventBindingTarget::Reviewed { handler, .. } = site.event.target else {
                continue;
            };
            let Some(control) = site.contract(&plan.constants) else {
                continue;
            };
            let fields = plan.field_actions(handler);
            let fields = fields.filter_map(|atom| atom.ui_contract());
            let declared: Vec<_> = plan.template_actions(handler).chain(fields).collect();
            if !declared.is_empty() && !declared.contains(&control) {
                let declared: Set<_> = declared.iter().map(name).collect();
                let declared: Vec<_> = declared.into_iter().collect();
                let message = format!(
                    "no field that this handler writes declares the control {}. The declared \
                     control is {}. Its name, its surface and the evidence have to be the same",
                    name(&control),
                    declared.join(" or ")
                );
                return Some(((id, node), message));
            }
        }
    }
    None
}

impl<'a> Lower<'a, '_> {
    pub(super) fn verb(&self, f: &Frame, e: &Expression) -> Result<Option<HandlerId>> {
        if let Some(Binding::Verb(id)) = self.binding(f, e) {
            return Ok(Some(id));
        }
        let Expression::CallExpression(c) = e.get_inner_expression() else {
            return Ok(None);
        };
        if !matches!(self.graph.operation(&f.file, c)?, Ty::Handler(..)) {
            return Ok(None);
        }
        if let Expression::Identifier(id) = c.callee.get_inner_expression()
            && let Some(key) = self.graph.target(&f.file, id)
            && let Some(Expression::CallExpression(init)) = self.graph.initializer(&key)
            && let Some(handler) = self.handlers.get(&(key.0, init.span.start))
            && let [arg] = c.arguments.as_slice()
            && let Some(Binding::State) = arg.as_expression().and_then(|x| self.binding(f, x))
        {
            return Ok(Some(*handler));
        }
        Err(self.graph.error(
            &f.file,
            c.span,
            "PLAN-18",
            "bind the declared handler to the pattern state",
        ))
    }

    fn member_event(
        &mut self,
        f: &mut Frame,
        p: &mut Projection,
        m: &'a StaticMemberExpression<'a>,
        call: Option<&'a CallExpression<'a>>,
        event: &Text,
    ) -> Result<EventBinding> {
        let v = self.expr(f, &m.object)?;
        let (member, interface, verb, ty) = self.member_verb(f, v, m.property.name.as_str())?;
        let handler = self.member_handlers[&(interface, verb)];
        let TypeDef::Row { mut fields } = self.plan.types[ty.0 as usize].clone() else {
            return Err(f.fail("expected an event row"));
        };
        let receiver = FieldId(fields.len() as u32);
        let names = self.event_names[&(interface, verb)].clone();
        let mut arguments = self.verb_arguments(f, p, event, &names, &fields, call)?;
        fields.insert(receiver, field_type(member.ty));
        arguments.insert(
            receiver,
            EventArgument::Column {
                field: p.column(member.clone()),
            },
        );
        let argument_row_type = self.ty(TypeDef::Row {
            fields: fields.clone(),
        });
        if !self.plan.handlers.contains_key(&handler) {
            let mut inner = self.frame(&f.file, false);
            let row = inner.param(argument_row_type);
            let mut values = Map::new();
            for (field, def) in fields {
                let trace = [self.influence(&inner, "event", m.span, None, true)].into();
                values.insert(
                    field,
                    inner.push(
                        self.read_type(&def),
                        Operation::RowGet { row: row.id, field },
                        trace,
                    ),
                );
            }
            let target = values.remove(&receiver).unwrap();
            let event = self.event_record(&mut inner, ty, values);
            self.send_member(&mut inner, m.span, target, interface, verb, event)?;
            let result = self.ty(TypeDef::Unit);
            let function = self.finish(inner, result, true)?;
            let effects = self.plan.functions[function.0 as usize].effects.clone();
            self.plan.handlers.insert(
                handler,
                HandlerDef {
                    function,
                    argument_row_type,
                    state: Map::new(),
                    result,
                    exported_verb: None,
                    bound: true,
                    effects,
                },
            );
        }
        Ok(EventBinding {
            target: EventBindingTarget::Handler { handler },
            argument_row_type,
            arguments,
            lookups: vec![],
            session_reads: Set::new(),
            prediction: Prediction::ConfirmedOnly,
        })
    }

    /// Reports an event that changes the view only once the server answers.
    fn unpredicted(&mut self, f: &Frame, span: Span) {
        self.notice(
            &f.file,
            span,
            "CLIENT-50",
            "The server confirms this event before the view updates.",
        );
    }

    fn reviewable(&self, id: HandlerId) -> bool {
        self.plan.interface.reviewed_writers.contains(&id)
            || self.plan.reviews_membership(id)
            || self.plan.field_actions(id).next().is_some()
    }

    /// Reports whether a function, or one that it calls, uses a library
    /// operation that `test` accepts.
    fn uses(&self, function: FunctionId, test: impl Fn(LibraryOpId) -> bool) -> bool {
        let mut pending = vec![function];
        let mut seen = Set::new();
        let mut found = false;
        while let Some(id) = pending.pop() {
            if seen.insert(id) {
                let function = &self.plan.functions[id.0 as usize];
                pending.extend(&function.calls);
                function.body.operations(&mut |op| {
                    found |= matches!(op, Operation::Library { op, .. } if test(*op));
                });
            }
        }
        found
    }

    /// Reports whether a function, or one that it calls, uses an operation
    /// that the browser build leaves out.
    pub(super) fn server_only(&self, function: FunctionId) -> bool {
        self.uses(function, |op| Op::server_only(op.0))
    }

    /// Reports whether a handler changes state of the session. Only the
    /// browser applies such a change (CLIENT-54).
    pub(super) fn changes_session(&self, h: &HandlerDef) -> bool {
        let session = |id: &RelationId| self.plan.relations[id].scope == Scope::PerSession;
        // The type names the row also where a child pattern writes a field of
        // its parent, which is no slot of the child's own state.
        let refers = |input: &InputId| {
            let input = &self.plan.inputs[input];
            let TypeDef::Reference {
                kind:
                    RefKind::RowRef { row_type }
                    | RefKind::FieldRef { row_type, .. }
                    | RefKind::Writable { row_type, .. }
                    | RefKind::Collection { row_type }
                    | RefKind::Output { row_type },
            } = &self.plan.types[input.ty.0 as usize]
            else {
                return false;
            };
            let mut relations = self.plan.relations.values();
            input.scope == Some(Scope::PerSession)
                || relations.any(|r| r.row_type == *row_type && r.scope == Scope::PerSession)
        };
        let effects = &h.effects;
        let mut written = effects.writes_through_parameters.keys();
        effects.creates.iter().chain(&effects.removes).any(session)
            || effects.writes.iter().any(|field| session(&field.relation))
            || written.any(|param| h.state.get(param).is_some_and(refers))
    }

    fn event_prediction(&self, id: HandlerId, h: &HandlerDef) -> Prediction {
        if self.reviewable(id)
            || self.server_only(h.function)
            || self.plan.interface.owner_handlers.contains(&id)
            || self.plan.interface.trusted_actions.contains_key(&id)
            || self.plan.interface.event_floors.contains_key(&id)
            || self.plan.interface.member_requirements.contains_key(&id)
            || h.state.values().any(|id| {
                self.plan.inputs[id].wish.is_some()
                    || self.plan.inputs[id].requires_integrity.is_some()
            })
            || self.uses(h.function, |op| op.member_parts().is_some())
        {
            return Prediction::ConfirmedOnly;
        }
        let effects = &h.effects;
        let session = |id: &RelationId| self.plan.relations[id].session_local(&self.plan.policies);
        let external = !effects.sends.is_empty()
            || !effects.effects.is_empty()
            || !effects.creates_instances.is_empty();
        let direct = !effects.writes.is_empty()
            || !effects.creates.is_empty()
            || !effects.removes.is_empty();
        let slot = |param| {
            let input = h.state.get(param)?;
            self.state
                .values()
                .find(|slot| slot.writable == Some(*input))
        };
        let writes = &effects.writes_through_parameters;
        let local = !external
            && !effects.context.contains(&ContextValue::SessionKey)
            && !effects.context.contains(&ContextValue::Time)
            && !effects.context.contains(&ContextValue::Random)
            && effects.reads.queries.iter().all(|q| {
                self.plan
                    .queries
                    .get(q)
                    .is_some_and(QueryDef::reads_presence)
            })
            && effects.reads.inputs.iter().all(|input| {
                effects
                    .reads
                    .through_parameters
                    .keys()
                    .any(|param| h.state.get(param) == Some(input))
            })
            && effects.reads.relations.iter().all(session)
            && effects
                .reads
                .fields
                .iter()
                .all(|field| session(&field.relation))
            && effects.reads.through_parameters.keys().all(|param| {
                slot(param).is_some_and(|slot| !slot.explicit_ref && session(&slot.relation))
            })
            && (direct || !writes.is_empty())
            && effects.writes.iter().all(|field| session(&field.relation))
            && effects.creates.iter().chain(&effects.removes).all(session)
            && writes.keys().all(|param| {
                slot(param).is_some_and(|slot| !slot.explicit_ref && session(&slot.relation))
            });
        if local {
            Prediction::SessionLocal
        } else if commonfabric_core_verify::predictable(&self.plan, id, |_| true) {
            Prediction::Predict { holes: Set::new() }
        } else {
            Prediction::ConfirmedOnly
        }
    }

    /// A direct binding takes the fields of the event. An arrow supplies
    /// the arguments of its call.
    fn verb_arguments(
        &mut self,
        f: &mut Frame,
        p: &mut Projection,
        event: &Text,
        names: &[String],
        fields: &Map<FieldId, FieldType>,
        call: Option<&'a CallExpression<'a>>,
    ) -> Result<Map<FieldId, EventArgument>> {
        let mut sent = Map::new();
        let Some(call) = call else {
            for (i, name) in names.iter().enumerate() {
                let id = FieldId(i as u32);
                sent.insert(id, self.host_argument(event, name, &fields[&id]));
            }
            return Ok(sent);
        };
        for (field, value) in self.event_expressions(f, names, &call.arguments)? {
            let want = self.read_type(&fields[&field]);
            let argument = match self.sent(f, event, value, &fields[&field])? {
                Some(payload) => payload,
                None => EventArgument::Column {
                    field: p.column(self.expected(f, value, want)?),
                },
            };
            sent.insert(field, argument);
        }
        Ok(sent)
    }

    /// The argument that holds a value which the event arrow takes from its event.
    fn sent(
        &self,
        f: &Frame,
        event: &Text,
        value: &Expression,
        field: &FieldType,
    ) -> Result<Option<EventArgument>> {
        let span = value.span();
        let place = (f.file.clone(), span.start, span.end);
        let Some(name) = self.graph.facts.event_values.get(&place) else {
            return Ok(None);
        };
        let ty = &self.plan.types[field.ty.0 as usize];
        if field.optional && matches!(ty, TypeDef::Array { .. } | TypeDef::Principal) {
            return Err(f.fail(
                "the handler's field for a file or a person has a value in every event, so write \
                 it without `?`",
            ));
        }
        Ok(Some(self.host_argument(event, name, field)))
    }

    /// The host names a dropped row by its handle, which the kernel looks up on
    /// the page. It supplies the value of every other field, and a guest supplies
    /// all of them.
    fn host_argument(&self, event: &Text, name: &str, field: &FieldType) -> EventArgument {
        if event.index_key() != b"cf-drop" {
            return EventArgument::Payload { name: name.into() };
        }
        let is_row = |ty: TypeId| {
            matches!(
                self.plan.types[ty.0 as usize],
                TypeDef::Reference {
                    kind: RefKind::RowRef { .. }
                }
            )
        };
        let in_detail = match &self.plan.types[field.ty.0 as usize] {
            TypeDef::Record { fields } => fields.values().any(|field| is_row(field.ty)),
            _ => false,
        };
        if is_row(field.ty) || in_detail {
            // `detail` holds nothing else (CLIENT-30).
            return EventArgument::Handle {
                name: "sourceCell".into(),
            };
        }
        EventArgument::Payload { name: name.into() }
    }

    /// A direct event binding uses the same local write path as a handler.
    fn presence_event(
        &mut self,
        f: &Frame,
        name: &str,
        span: Span,
        clear: bool,
    ) -> Result<EventBinding> {
        let slot = &self.state[name];
        let input = slot
            .writable
            .ok_or_else(|| f.fail("expected writable presence"))?;
        let path = self
            .lock
            .relations
            .active
            .iter()
            .find(|(_, id)| **id == slot.relation.0)
            .ok_or_else(|| f.fail("unknown presence relation"))?
            .0;
        let prefix = if clear { "clear-presence" } else { "presence" };
        let handler = HandlerId(self.lock.handlers.active[&format!("{prefix}:{path}.{name}")]);
        let ty = self.plan.relations[&slot.relation].fields[&slot.field.unwrap()]
            .ty
            .ty;
        let record = matches!(self.plan.types[ty.0 as usize], TypeDef::Record { .. });
        let fields: Map<_, _> = match &self.plan.types[ty.0 as usize] {
            _ if clear => Map::new(),
            TypeDef::Record { fields } => fields
                .iter()
                // Native events supply scalars. An optional row reference
                // can only be populated by a pattern handler.
                .filter(|(_, field)| {
                    !field.optional
                        || !matches!(
                            self.plan.types[field.ty.0 as usize],
                            TypeDef::Reference { .. }
                        )
                })
                .map(|(&id, field)| (FieldId(id), field.clone()))
                .collect(),
            _ => [(FieldId(0), field_type(ty))].into(),
        };
        let arguments = fields
            .keys()
            .map(|&id| {
                let key = if record {
                    self.names[&ty][id.0 as usize].as_str()
                } else {
                    "value"
                };
                (id, EventArgument::Payload { name: key.into() })
            })
            .collect();
        let argument_row_type = self.ty(TypeDef::Row {
            fields: fields.clone(),
        });
        if !self.plan.handlers.contains_key(&handler) {
            let mut inner = self.frame(&f.file, false);
            let row = inner.param(argument_row_type);
            let reference = inner.param(self.plan.inputs[&input].ty);
            let state = [(ParameterId(reference.id.0), input)].into();
            inner.slots.insert(name.into(), reference);
            let mut values = Map::new();
            for (field, def) in fields {
                let trace = [self.influence(&inner, "event", span, None, true)].into();
                let argument = self.read_type(&def);
                values.insert(
                    field,
                    inner.push(argument, Operation::RowGet { row: row.id, field }, trace),
                );
            }
            let value = if clear {
                inner.push(self.optional(ty), Operation::OptionalNone, Trace::new())
            } else if record {
                self.event_record(&mut inner, ty, values)
            } else {
                values.remove(&FieldId(0)).unwrap()
            };
            self.write(&mut inner, name, span, value)?;
            let result = self.ty(TypeDef::Unit);
            let function = self.finish(inner, result, true)?;
            let effects = self.plan.functions[function.0 as usize].effects.clone();
            self.plan.handlers.insert(
                handler,
                HandlerDef {
                    function,
                    argument_row_type,
                    state,
                    result,
                    exported_verb: None,
                    bound: true,
                    effects,
                },
            );
        }
        Ok(EventBinding {
            target: EventBindingTarget::Handler { handler },
            argument_row_type,
            arguments,
            lookups: vec![],
            session_reads: Set::new(),
            prediction: Prediction::SessionLocal,
        })
    }

    /// Binds one event of a control. A failure that has no place of its own
    /// names the expression that handles the event.
    fn event(
        &mut self,
        f: &mut Frame,
        p: &mut Projection,
        e: &'a Expression<'a>,
        event: &Text,
    ) -> Result<EventBinding> {
        self.event_binding(f, p, e, event)
            .map_err(|error| self.locate(&f.file, e.span(), error))
    }

    fn event_binding(
        &mut self,
        f: &mut Frame,
        p: &mut Projection,
        e: &'a Expression<'a>,
        event: &Text,
    ) -> Result<EventBinding> {
        let (handler, invocation) =
            if let Expression::ArrowFunctionExpression(a) = e.get_inner_expression() {
                let Some(Expression::CallExpression(c)) = Body::arrow(a)
                    .returned()
                    .map(Expression::get_inner_expression)
                else {
                    return Err(f.fail("call a bound handler in the event"));
                };
                if !a.expression {
                    return Err(f.fail("write one handler call in the event arrow"));
                }
                (self.verb(f, &c.callee)?, Some(c))
            } else if let Expression::CallExpression(c) = e.get_inner_expression()
                && matches!(self.graph.operation(&f.file, c)?, Ty::Verb(_))
            {
                (self.verb(f, &c.callee)?, Some(c))
            } else {
                (self.verb(f, e)?, None)
            };
        if handler.is_none() {
            let callee = invocation.map_or(e, |c| &c.callee);
            if let Some(Binding::Field(name)) = self.binding(f, callee)
                && let Some(slot) = self.state.get(&name)
                && self.plan.relations[&slot.relation].presence()
            {
                return self.presence_event(f, &name, callee.span(), false);
            }
            if let Some(Binding::Field(name)) = self.binding(f, callee)
                && let Some(slot) = self.state.get(&name)
                && let TypeDef::Reference {
                    kind: RefKind::Verb { signature },
                } = self.plan.types[self.plan.inputs[&slot.input].ty.0 as usize]
            {
                let input = slot.input;
                let TypeDef::Signature { parameters, .. } = &self.plan.types[signature.0 as usize]
                else {
                    return Err(f.fail("invalid verb"));
                };
                let argument_row_type = parameters[0];
                let TypeDef::Row { fields } = self.plan.types[argument_row_type.0 as usize].clone()
                else {
                    return Err(f.fail("expected an event row"));
                };
                let Ty::Verb(payload) = self.graph.checked(&f.file, callee.span())?.clone() else {
                    return Err(f.fail("expected a verb"));
                };
                let (_, names) = self.verb_row(&payload)?;
                let arguments =
                    self.verb_arguments(f, p, event, &names, &fields, invocation.map(|v| &**v))?;
                // The browser resolves the handler at the mount. The notice
                // belongs to this press, including when several mounts use it.
                if event.index_key() == b"cf-files" || self.local_verbs.get(&input) != Some(&true) {
                    self.unpredicted(f, e.span());
                }
                return Ok(EventBinding {
                    target: EventBindingTarget::VerbRef {
                        reference: commonfabric_core_ir::plan::Binding::Input { input },
                    },
                    argument_row_type,
                    arguments,
                    lookups: vec![],
                    session_reads: Set::new(),
                    prediction: Prediction::ConfirmedOnly,
                });
            }
            if let Expression::StaticMemberExpression(m) = callee.get_inner_expression()
                && matches!(
                    self.graph.checked(&f.file, m.object.span())?,
                    Ty::Instance(_)
                )
            {
                self.unpredicted(f, e.span());
                return self.member_event(f, p, m, invocation.map(|v| &**v), event);
            }
        }
        let handler = handler.ok_or_else(|| {
            self.graph
                .error(&f.file, e.span(), "PLAN-18", "unresolved event handler")
        })?;
        self.plan.handlers.get_mut(&handler).unwrap().bound = true;
        let h = &self.plan.handlers[&handler];
        // Only the server can admit an upload receipt into the event.
        let prediction = if event.index_key() == b"cf-files" {
            Prediction::ConfirmedOnly
        } else {
            self.event_prediction(handler, h)
        };
        let argument_row_type = h.argument_row_type;
        // The rows of a list have fields of their own.
        let mut session_reads: Set<_> = (h.effects.reads.fields.iter())
            .filter(|field| self.plan.relations[&field.relation].scope == Scope::PerSession)
            .cloned()
            .collect();
        for (param, fields) in &h.effects.reads.through_parameters {
            for slot in self.state.values() {
                if slot.writable.as_ref() == h.state.get(param)
                    && self.plan.relations[&slot.relation].scope == Scope::PerSession
                {
                    for &field in fields {
                        session_reads.insert(FieldUse {
                            relation: slot.relation,
                            field,
                        });
                    }
                }
            }
        }
        let lookups = h
            .effects
            .reads
            .queries
            .iter()
            .map(|&query| EventLookup {
                query,
                parameters: Map::new(),
            })
            .collect();
        let event_fields = self.events[&handler].clone();
        let mut arguments = Map::new();
        if let Some(c) = invocation {
            if let [arg] = c.arguments.as_slice()
                && let Some(Expression::ObjectExpression(o)) = arg.as_expression()
            {
                for prop in &o.properties {
                    let ObjectPropertyKind::ObjectProperty(prop) = prop else {
                        return Err(f.fail("name each event field"));
                    };
                    let key = prop
                        .key
                        .static_name()
                        .filter(|_| !prop.computed)
                        .ok_or_else(|| f.fail("name each event field"))?;
                    let id = *event_fields
                        .get(key.as_ref())
                        .ok_or_else(|| f.fail("unknown event field"))?;
                    let TypeDef::Row { fields } = &self.plan.types[argument_row_type.0 as usize]
                    else {
                        return Err(f.fail("invalid event row"));
                    };
                    let argument = if let Some(sent) =
                        self.sent(f, event, &prop.value, &fields[&id])?
                    {
                        sent
                    } else {
                        let want = self.read_type(&fields[&id].clone());
                        let value = self.expected(f, &prop.value, want)?;
                        // LANG-122 admits literals independently of the disclosure set.
                        // Keep them in the signed template, including inside a region.
                        if self.reviewable(handler)
                            && let Some(Operation::Constant { constant }) = f.definition(value.id)
                        {
                            EventArgument::Constant { value: *constant }
                        } else {
                            EventArgument::Column {
                                field: p.column(value),
                            }
                        }
                    };
                    if arguments.insert(id, argument).is_some() {
                        return Err(f.fail("duplicate event field"));
                    }
                }
            } else if !c.arguments.is_empty() {
                return Err(f.fail("use a record literal for the event"));
            }
        } else {
            let TypeDef::Row { fields } = &self.plan.types[argument_row_type.0 as usize] else {
                return Err(f.fail("invalid event row"));
            };
            for (name, id) in event_fields {
                arguments.insert(id, self.host_argument(event, &name, &fields[&id]));
            }
        }
        if prediction == Prediction::ConfirmedOnly {
            self.unpredicted(f, e.span());
        }
        Ok(EventBinding {
            target: EventBindingTarget::Handler { handler },
            argument_row_type,
            arguments,
            lookups,
            session_reads,
            prediction,
        })
    }

    /// Records the properties of a finished page or list item that take public
    /// data only. The trace of a computed value holds the conditions around it
    /// by now.
    fn record_public(&mut self, file: &str, p: &mut Projection) -> Result<()> {
        for (field, name, at) in std::mem::take(&mut p.public) {
            let value = self.carried(file, &p.values[field.0 as usize].1.trace)?;
            self.public_properties.push(flow::PublicProperty {
                name,
                at,
                value,
                place: false,
            });
        }
        Ok(())
    }

    /// Records an element that hands out that it is there, with the reads that
    /// decide it.
    fn record_place(&mut self, file: &str, name: &str, span: Span) -> Result<()> {
        self.placed.push((file.into(), name.into(), span));
        let size = self.around.iter().map(|reads| reads.len()).sum();
        self.graph.budget.charge(file, size)?;
        let around: Trace = self.around.iter().flatten().cloned().collect();
        if around.is_empty() {
            return Ok(());
        }
        let value = self.carried(file, &around)?;
        self.public_properties.push(flow::PublicProperty {
            name: name.into(),
            at: self.graph.error(file, span, "D18", ""),
            value,
            place: true,
        });
        Ok(())
    }

    fn install_template(
        &mut self,
        frame: Option<&Frame>,
        id: TemplateId,
        mut root: TemplateNode,
        p: &mut Projection,
    ) -> Result<()> {
        let column = |value: ValueId| {
            p.forwarded_columns
                .get(&value)
                .copied()
                .or_else(|| row_column(frame?, value))
        };
        let record_field = |value| {
            let Operation::RecordGet { record, field } = frame?.definition(value)? else {
                return None;
            };
            Some((*record, *field))
        };
        let same = |a, b| {
            a == b
                || column(a).is_some_and(|v| column(b) == Some(v))
                || record_field(a).is_some_and(|v| record_field(b) == Some(v))
        };
        let shown = (!p.disclosures.is_empty()).then(|| root.shown_holes());
        let members: Set<_> = root
            .sites()
            .into_iter()
            .filter_map(|node| match node {
                TemplateNode::MemberView { member, .. } => Some(*member),
                _ => None,
            })
            .collect();
        let mut pending = vec![&mut root];
        while let Some(item) = pending.pop() {
            match item {
                TemplateNode::Element {
                    events, children, ..
                }
                | TemplateNode::Component {
                    events, children, ..
                } => {
                    for event in events.values_mut() {
                        let EventBindingTarget::Reviewed {
                            node, discloses, ..
                        } = &mut event.target
                        else {
                            // Only native controls evaluate a capture on press. A
                            // guest needs a column and a review signs the original.
                            for argument in event.arguments.values() {
                                if let EventArgument::Column { field } = argument
                                    && let Some(frame) = frame
                                    && let Some((text, capture)) = p.joined_text(frame, *field)
                                {
                                    // Keep the capture's own column and read checks.
                                    p.values[field.0 as usize].1.id = text;
                                    p.deferred.insert(*field, capture);
                                }
                            }
                            continue;
                        };
                        for value in &p.disclosures[*node as usize] {
                            let mut acts = p.access.iter().filter(|(id, holes)| {
                                same(*id, *value)
                                    && children
                                        .iter()
                                        .any(|child| child.shown_holes().contains(&holes[0]))
                            });
                            if let Some((_, holes)) = acts.next() {
                                if acts.next().is_some() {
                                    return Err(Error::error(
                                        "",
                                        "LANG-122",
                                        "show a disclosed act once in its control",
                                    ));
                                }
                                for &hole in holes {
                                    discloses.insert(hole);
                                    let shown = p.holes[&hole].field;
                                    for arg in event.arguments.values_mut() {
                                        if let EventArgument::Column { field } = arg
                                            && same(
                                                p.values[field.0 as usize].1.id,
                                                p.values[shown.0 as usize].1.id,
                                            )
                                        {
                                            *field = shown;
                                        }
                                    }
                                }
                                continue;
                            }
                            let (&id, hole) = p
                                .holes
                                .iter()
                                .filter(|(id, hole)| {
                                    (members.contains(*id)
                                        || shown.as_ref().is_some_and(|set| set.contains(*id)))
                                        && !matches!(
                                            hole.sink,
                                            SinkClass::InsideLink
                                                | SinkClass::OutsideLink
                                                | SinkClass::Title
                                        )
                                        && same(p.values[hole.field.0 as usize].1.id, *value)
                                })
                                .min_by_key(|(id, _)| members.contains(id))
                                .ok_or_else(|| {
                                    Error::error(
                                        "",
                                        "LANG-122",
                                        "a disclosed value must fill a hole in the same template",
                                    )
                                })?;
                            // The part's address cannot attest a reference. A direct
                            // row argument keeps its typed column and the verifier
                            // checks its origin independently.
                            if members.contains(&id) {
                                continue;
                            }
                            discloses.insert(id);
                            for arg in event.arguments.values_mut() {
                                if let EventArgument::Column { field } = arg
                                    && same(p.values[field.0 as usize].1.id, *value)
                                {
                                    *field = hole.field;
                                }
                            }
                        }
                    }
                    pending.extend(children);
                }
                TemplateNode::Fragment { children } => pending.extend(children),
                _ => {}
            }
        }
        self.private_texts.extend(
            std::mem::take(&mut p.private_texts)
                .into_iter()
                .map(|(hole, text)| (id, hole, text)),
        );
        let undisclosed = std::mem::take(&mut p.undisclosed).into_iter();
        self.undisclosed.extend(
            undisclosed
                .zip(0..)
                .map(|(error, node)| ((id, node), error)),
        );
        if !p.editors.is_empty() {
            self.plan
                .interface
                .region_editors
                .insert(id, std::mem::take(&mut p.editors));
        }
        let template = TemplateDef {
            view: p.view,
            root,
            holes: std::mem::take(&mut p.holes),
        };
        self.explain_words(&template, &p.controls);
        self.plan.templates.insert(id, template);
        for node in 0..p.nodes {
            self.plan.labels.insert(
                LabelTarget::TemplateExistence { template: id, node },
                LabelExpr::Dynamic,
            );
        }
        Ok(())
    }

    /// Explains when a control's full text cannot be a command (LABEL-129).
    /// A value that the control discloses can still be one on its own.
    fn explain_words(&mut self, template: &TemplateDef, controls: &[(String, Span)]) {
        let mut silent = vec![];
        for (node, site) in &template.reviewed_sites() {
            let EventBindingTarget::Reviewed {
                handler, discloses, ..
            } = &site.event.target
            else {
                continue;
            };
            let Some(contract) = site.contract(&self.plan.constants) else {
                continue;
            };
            let control = CommandControl::new(*handler, &contract);
            let mut arguments = site.event.arguments.values();
            let typed = arguments.any(|a| matches!(a, EventArgument::Payload { .. }));
            if typed || !self.plan.interface.commands.contains_key(&control) {
                continue;
            }
            let shown = |hole| discloses.contains(&hole).then(String::new);
            if site.words(&self.plan.constants, &shown).is_some() {
                continue;
            }
            let values = site.words(&self.plan.constants, &|_| Some(String::new()));
            let other = if values.is_some() {
                "a value that `discloses` does not list. List it, and the whole text counts"
            } else {
                "something with words of its own. Show that beside the control"
            };
            let (action, name) = (contract.action, "data-ui-action");
            let message = format!(
                "a press on the control with `{name}=\"{action}\"` does not give its whole text as a command, because \
                 beside its words it shows {other}"
            );
            silent.push((controls[*node as usize].clone(), message));
        }
        for ((file, span), message) in silent {
            self.notice(&file, span, "LABEL-129", &message);
        }
    }

    // A closed application has no source arrays or parameters. Its
    // function can still depend on the queries it reads.
    fn closed_query(
        &mut self,
        query: QueryId,
        row_type: TypeId,
        function: FunctionId,
        inputs: Set<ViewInput>,
    ) {
        let node = NodeId(0);
        self.plan.queries.insert(
            query,
            QueryDef {
                parameters: vec![],
                nodes: vec![QueryNode {
                    row_type,
                    operator: Operator::Apply {
                        sources: vec![],
                        function,
                    },
                }],
                output: QueryEdge { node, row_type },
                viewer_dependent: false,
                inputs,
                identity: ElementIdentity::Untraced,
                row_set_mode: RowSetMode::Strict,
                evaluation: Evaluation::Recompute,
                guards: vec![],
            },
        );
        for target in [
            LabelTarget::ElementOrder { query, node },
            LabelTarget::ElementExistence { query, node },
        ] {
            self.plan.labels.insert(target, LabelExpr::Dynamic);
        }
    }

    /// Replaces each parameter that holds a whole collection by a scan, and
    /// returns the relations. A function takes the rows of its sources before
    /// its other arguments.
    pub(super) fn scan_collections(
        &mut self,
        query: QueryId,
        collections: &Map<InputId, RelationId>,
        parameters: &mut Vec<Parameter>,
        nodes: &mut Vec<QueryNode>,
        sources: &mut Vec<QueryEdge>,
    ) -> Set<RelationId> {
        let mut scans = Set::new();
        parameters.retain(|p| {
            let ParameterSource::Input { input } = p.source else {
                return true;
            };
            let Some(&relation) = collections.get(&input) else {
                return true;
            };
            let node = NodeId(nodes.len() as u32);
            let row = self.plan.relations[&relation].row_type;
            let reference = TypeDef::Reference {
                kind: RefKind::RowRef { row_type: row },
            };
            let row_type = self.plan.types.iter().position(|t| *t == reference);
            let row_type = TypeId(row_type.unwrap() as u32);
            nodes.push(QueryNode {
                row_type,
                operator: Operator::Scan { relation },
            });
            sources.push(QueryEdge { node, row_type });
            scans.insert(relation);
            for target in [
                LabelTarget::ElementExistence { query, node },
                LabelTarget::ElementOrder { query, node },
            ] {
                self.plan
                    .labels
                    .insert(target, LabelExpr::Existence { relation });
            }
            false
        });
        scans
    }

    /// Whether the input is a wish for a list that cannot be `undefined`. A
    /// view reads one only where it handles its refusal.
    pub(super) fn is_wished_list(&self, input: InputId) -> bool {
        let input = &self.plan.inputs[&input];
        let ty = &self.plan.types[input.ty.0 as usize];
        input.wish.is_some() && matches!(ty, TypeDef::Array { .. })
    }

    /// Refuses a function that reads a wished collection and does not handle
    /// its refusal.
    pub(super) fn wishes_guarded(
        &self,
        f: &Frame,
        parameters: &[Parameter],
        guard_slots: &Map<InputId, ValueId>,
        live: &Map<ValueId, ValueId>,
        guards: &[GuardedInput],
    ) -> Result<()> {
        if parameters.iter().any(|p| {
            let ParameterSource::Input { input } = p.source else {
                return false;
            };
            self.is_wished_list(input)
                && guard_slots.get(&input).is_none_or(|slot| {
                    // A list stage can guard its input before it calls the function.
                    !live.contains_key(slot)
                        && !guards
                            .iter()
                            .any(|guard| ValueId(guard.parameter.0) == *slot)
                })
        }) {
            return Err(f.fail("handle refusal before reading a wished collection"));
        }
        Ok(())
    }

    /// Adds what a query reads through its function: rows, and the inputs of
    /// the queries that the function runs, such as that of a request's answer.
    pub(super) fn count_reads(&self, function: FunctionId, inputs: &mut Set<ViewInput>) {
        let reads = &self.plan.functions[function.0 as usize].effects.reads;
        for nested in &reads.queries {
            inputs.extend(self.plan.queries[nested].inputs.iter().cloned());
        }
        for &relation in &reads.relations {
            inputs.insert(ViewInput::Relation { relation });
        }
    }

    /// Records what a query pays for the collections that it scans.
    pub(super) fn count_scans(
        &mut self,
        file: &str,
        span: Span,
        scans: &Set<RelationId>,
        inputs: &mut Set<ViewInput>,
    ) {
        for &relation in scans {
            inputs.insert(ViewInput::Relation { relation });
            self.plan
                .interface
                .relation_work
                .insert(relation, work(scans.clone()));
            self.notice(
                file,
                span,
                "VIEW-11",
                "Recomputing this projection scans an unbounded collection.",
            );
        }
    }

    /// Mounts one provider projection behind a parameterless interface row.
    /// The nested view owns the typed holes, captures and region selectors,
    /// which can differ even between providers of the same interface.
    pub(super) fn member_view(
        &mut self,
        local: ViewId,
        alias: ViewId,
        row_type: TypeId,
    ) -> Result<()> {
        let query = QueryId(alias.0);
        let template = TemplateId(alias.0);
        let mut frame = self.frame(&self.graph.request.entry, true);
        let rows = self.literal(
            &mut frame,
            TypeDef::Array { element: row_type },
            Literal::Array {
                elements: vec![Literal::Record { fields: vec![] }],
            },
        );
        frame.block.exit = Exit::Return {
            value: Some(rows.id),
        };
        let function = self.finish(frame, rows.ty, false)?;
        self.closed_query(query, row_type, function, Set::new());
        let view = &self.plan.views[&local];
        let item = view
            .template
            .ok_or_else(|| Error::error("", "PLAN-14", "missing provider template"))?;
        let key = ElementIdentity::Input {
            from: self.plan.queries[&view.query].output.node,
        };
        self.plan.views.insert(
            alias,
            ViewDef {
                query,
                row_type,
                demand: Demand::Maintained,
                inputs: Set::new(),
                kept: None,
                template: Some(template),
                label: view.label.clone(),
            },
        );
        let root = TemplateNode::List {
            view: local,
            window: self.window(None, None),
            item,
            key,
        };
        let mut projection = Projection::new(alias);
        projection.nodes = 1;
        self.install_template(None, template, root, &mut projection)?;
        Ok(())
    }

    fn template_root(
        &mut self,
        f: &mut Frame,
        p: &mut Projection,
        e: Option<&'a Expression<'a>>,
    ) -> Result<TemplateNode> {
        match e.map(Expression::get_inner_expression) {
            Some(Expression::JSXElement(x)) => self.element(f, p, x),
            Some(e) if self.regions.contains_key(&(f.file.clone(), e.span().start)) => {
                let ids = self.regions[&(f.file.clone(), e.span().start)][0]
                    .each_ref()
                    .map(|path| TemplateId(self.lock.templates.active[path]));
                self.region(f, p, e, ids)
            }
            Some(e) if self.graph.checked(&f.file, e.span())?.shows_instance() => {
                let v = self.expr(f, e)?;
                self.mount(f, p, v)
            }
            Some(Expression::ComputedMemberExpression(m)) => self.child_call(f, p, m),
            Some(Expression::JSXFragment(x)) => {
                p.nodes += 1;
                Ok(TemplateNode::Fragment {
                    children: self.children(f, p, &x.children)?,
                })
            }
            Some(e)
                if self.lists.contains_key(&(f.file.clone(), e.span().start))
                    && crate::frontend::called(e).is_some() =>
            {
                let call = crate::frontend::called(e).ok_or_else(|| f.fail("expected a list"))?;
                self.list(f, p, call)
            }
            None => {
                p.nodes += 1;
                Ok(TemplateNode::Fragment { children: vec![] })
            }
            Some(other) => {
                Err(self
                    .graph
                    .error(&f.file, other.span(), "PLAN-61", "return JSX for UI"))
            }
        }
    }

    fn projection_field(&self, ty: TypeId, deferred: bool) -> FieldType {
        if let TypeDef::Optional { value } = self.plan.types[ty.0 as usize]
            && (self.is_instance(value)
                || self.plan.types[value.0 as usize] == TypeDef::Blob
                || deferred
                    && matches!(
                        self.plan.types[value.0 as usize],
                        TypeDef::Principal | TypeDef::Union { .. }
                    ))
        {
            FieldType {
                optional: true,
                ..field_type(value)
            }
        } else {
            field_type(ty)
        }
    }

    fn inactive_value(&self, f: &Frame, ty: TypeId) -> Result<Literal> {
        Ok(match &self.plan.types[ty.0 as usize] {
            TypeDef::Bool => Literal::Bool { value: false },
            TypeDef::Int => Literal::Int { value: 0 },
            TypeDef::Number => Literal::Number {
                value: Number::new(0.),
            },
            TypeDef::String => Literal::String { value: "".into() },
            TypeDef::Optional { .. } => Literal::None,
            TypeDef::Array { .. } => Literal::Array { elements: vec![] },
            TypeDef::Enum { cases } => Literal::Enum {
                tag: *cases.keys().next().ok_or_else(|| f.fail("empty enum"))?,
            },
            _ => return Err(f.fail("bind the event reference before the conditional")),
        })
    }

    fn region(
        &mut self,
        f: &mut Frame,
        p: &mut Projection,
        e: &'a Expression<'a>,
        ids: [TemplateId; 2],
    ) -> Result<TemplateNode> {
        // The value before `??` or `||` is the test and stands in one arm.
        let (test, absence, branches) = match e {
            Expression::ConditionalExpression(c) => {
                (&c.test, false, [Some(&c.alternate), Some(&c.consequent)])
            }
            Expression::LogicalExpression(l) => match l.operator.as_str() {
                "&&" => (&l.left, false, [None, Some(&l.right)]),
                operator => (&l.left, operator == "??", [Some(&l.right), Some(&l.left)]),
            },
            _ => return Err(f.fail("expected a conditional JSX child")),
        };
        let start = p.values.len();
        let region =
            self.branch_template(f, p, (test, absence), ids, |this, inner, arm, i, value| {
                let Some(child) = branches[i] else {
                    return this.template_root(inner, arm, None);
                };
                let place = child.get_inner_expression().span();
                let ty = this.graph.checked(&inner.file, place)?.clone();
                if matches!(ty, Ty::Null | Ty::Undefined) || crate::types::jsx::empty_list(child) {
                    this.template_root(inner, arm, None)
                } else if std::ptr::eq(child, test) {
                    // It is no element, so a drawing cannot hold it.
                    if this.drawing {
                        return Err(this.only_shapes(inner, place));
                    }
                    this.shown_value(inner, arm, value.clone(), &ty)
                } else {
                    this.shown(inner, arm, child)
                }
            })?;
        if branches[0].is_none()
            && p.values.len() == start + 1
            && let TemplateNode::Region { selector, arms, .. } = &region
            && let Some(list) = self.presence_region(f, p, test, [arms[&0], arms[&1]], *selector)?
        {
            return Ok(list);
        }
        Ok(region)
    }

    /// Puts an element that hands out what it gets, or copies it, into a template
    /// of its own, so that a page can leave it out and keep what is around it. A
    /// list with such an element in its rows gets one too. The page gives the
    /// rows of the list no other reason why the list is there.
    fn alone(
        &mut self,
        f: &mut Frame,
        p: &mut Projection,
        content: impl FnOnce(&mut Self, &mut Frame, &mut Projection) -> Result<TemplateNode>,
    ) -> Result<TemplateNode> {
        let ty = self.ty(TypeDef::Bool);
        p.nodes += 1;
        let (field, shown) = match p.gate {
            Some(gate) => gate,
            None => {
                let always = self.literal(f, TypeDef::Bool, Literal::Bool { value: true });
                let field = p.column(always);
                p.public_only.insert(field.0);
                *p.gate.insert((field, 1))
            }
        };
        let selector = HoleId(p.holes.len() as u32);
        let sink = SinkClass::Text;
        p.holes.insert(selector, Hole { field, ty, sink });
        let mut own = Projection::new(p.view);
        own.item = p.item;
        own.gate = p.gate;
        own.values = std::mem::take(&mut p.values);
        let root = content(self, f, &mut own)?;
        let id = self.extra_template(f)?;
        self.install_template(Some(f), id, root, &mut own)?;
        p.values = own.values;
        p.deferred.extend(own.deferred);
        p.public.extend(own.public);
        p.public_only.extend(own.public_only);
        p.placed.extend(own.placed);
        let empty = self.extra_template(f)?;
        let nothing = TemplateNode::Fragment { children: vec![] };
        self.install_template(None, empty, nothing, &mut Projection::new(p.view))?;
        Ok(TemplateNode::Region {
            selector,
            arms: [(shown, id), (1 - shown, empty)].into(),
            default: None,
        })
    }

    // Unrolling a tuple expands the same source branch several times.
    // Each copy binds different columns. Keep the declared ID for the
    // first copy and give later copies plan-local IDs outside the lock.
    fn arm_template(&mut self, f: &Frame, id: TemplateId) -> Result<TemplateId> {
        if self.plan.templates.contains_key(&id) {
            return self.extra_template(f);
        }
        Ok(id)
    }

    /// An ID for a template that the lock does not name.
    fn extra_template(&mut self, f: &Frame) -> Result<TemplateId> {
        let extra = match &mut self.extra_arms {
            Some(extra) => extra,
            slot @ None => slot.insert(ExtraArms {
                candidates: 1..=u32::MAX,
                reserved: self
                    .lock
                    .normalize()
                    .map_err(|_| f.fail("invalid plan lock"))?,
            }),
        };
        extra
            .candidates
            .rfind(|n| !extra.reserved.contains(n))
            .map(TemplateId)
            .ok_or_else(|| f.fail("no template IDs available"))
    }

    /// Refuses an export that changes a value another export reads. Each
    /// export evaluates from its own copy of the body's values.
    fn export_changes(
        &mut self,
        f: &Frame,
        start: (usize, usize),
        file: &str,
        name: &str,
        e: &Expression<'a>,
        exports: &Map<String, &'a Expression<'a>>,
    ) -> Result<()> {
        let mut observed = false;
        if f.wrote_capture(start, self.graph.budget)? {
            for (_, other) in exports.iter().filter(|(other, _)| **other != name) {
                let symbols = self.graph.callback_symbols(file, other.span())?;
                observed |= symbols.iter().any(|key| f.changed_since(key, start.1));
            }
        }
        if observed {
            return Err(self.graph.error(
                file,
                e.span(),
                "LANG-116",
                "This export changes a value that the pattern's body made, and another \
                 export cannot see the change. Change a copy in the called function, such \
                 as `[...items]`, and return it.",
            ));
        }
        Ok(())
    }

    // A stored scalar can enter the arm in a parent slot. Keep the direct
    // slot for session edits, which the browser overlays on the delivered row.
    fn guarded_scalar(&self, f: &Frame, value: &Value) -> bool {
        // An instance member can be unavailable while the arm that reads it
        // is inactive.
        if self.projections.keys().any(|(name, label)| {
            f.slots
                .get(&format!("{name}.{label}"))
                .is_some_and(|slot| slot.id == value.id)
        }) {
            return true;
        }
        let ty = match self.plan.types[value.ty.0 as usize] {
            TypeDef::Optional { value } => value,
            _ => value.ty,
        };
        matches!(
            self.plan.types[ty.0 as usize],
            TypeDef::String | TypeDef::Bool | TypeDef::Int | TypeDef::Number | TypeDef::Enum { .. }
        ) && value.trace.iter().any(|read| {
            (read.policy.is_some() || read.dynamic)
                && f.slots
                    .get(&read.read)
                    .is_some_and(|slot| slot.id == value.id)
                && self.state.get(&read.read).is_some_and(|slot| {
                    let relation = &self.plan.relations[&slot.relation];
                    relation.scope != Scope::PerSession
                        && slot.field.is_some_and(|field| {
                            relation.fields[&field].storage == StorageClass::Column
                        })
                })
        })
    }

    /// Builds one template for each side of `test`, or of whether its value is
    /// there at all if `absence` is set. `build` gets the value of `test`, which
    /// runs once.
    fn branch_template(
        &mut self,
        f: &mut Frame,
        p: &mut Projection,
        (test, absence): (&'a Expression<'a>, bool),
        mut ids: [TemplateId; 2],
        mut build: impl FnMut(
            &mut Self,
            &mut Frame,
            &mut Projection,
            usize,
            &Value,
        ) -> Result<TemplateNode>,
    ) -> Result<TemplateNode> {
        let value = self.expr(f, test)?;
        let condition = value.clone();
        let condition = match self.plan.types[condition.ty.0 as usize] {
            TypeDef::Optional { .. } if absence => f.push(
                self.ty(TypeDef::Bool),
                Operation::OptionalIsSome {
                    value: condition.id,
                },
                condition.trace,
            ),
            _ if absence => self.literal(f, TypeDef::Bool, Literal::Bool { value: true }),
            _ => self.truthy(f, condition)?,
        };
        p.nodes += 1;
        let placed = self.placed.len();
        let selector = p.hole(condition.clone(), SinkClass::Text);
        for (index, id) in ids.iter_mut().enumerate() {
            *id = self.arm_template(f, *id)?;
            let mut arm = Projection::new(p.view);
            arm.item = p.item;
            arm.gate = Some((p.holes[&selector].field, index as u32));
            let start = p.values.len();
            arm.values = std::mem::take(&mut p.values);
            let mut inner = self.branch_frame(f, (1 - index) as u32)?;
            inner.branch.extend(condition.trace.iter().cloned());
            self.narrow_wish(&mut inner, test, index == 1)?;
            self.around.push(condition.trace.clone());
            let root = build(self, &mut inner, &mut arm, index, &value)?;
            self.around.pop();
            f.merge_bindings(&inner, self.graph.budget)?;
            self.install_template(Some(&inner), *id, root, &mut arm)?;

            p.values = arm.values;
            p.deferred.extend(arm.deferred);
            p.public.extend(arm.public);
            p.public_only.extend(arm.public_only);
            p.placed.extend(arm.placed);
            // Both arms share the delivered row. Keep a protected scalar
            // out of the inactive arm even when reading it emits no code.
            let mut computed = p.values[start..]
                .iter_mut()
                .filter(|(_, v)| v.id.0 as usize >= f.types.len() || self.guarded_scalar(f, v))
                .collect::<Vec<_>>();
            if computed.is_empty() {
                // Nothing shows a value of this arm, but a statement in it runs.
                if self.acts(&mut inner)? {
                    let other = self.branch_frame(f, index as u32)?;
                    let mut arms = [inner, other].map(|arm| Box::new(arm.into_arm()));
                    if index == 0 {
                        arms.reverse();
                    }
                    let [yes, no] = arms;
                    let condition = condition.id;
                    f.effect(Operation::If { condition, yes, no });
                }
                continue;
            }
            let mut empty = vec![];
            for (field, v) in &mut computed {
                if matches!(
                    self.plan.types[v.ty.0 as usize],
                    TypeDef::Blob
                        | TypeDef::Principal
                        | TypeDef::Reference { .. }
                        | TypeDef::Record { .. }
                        | TypeDef::Union { .. }
                ) {
                    p.deferred.insert(*field, Deferred::Present(v.ty));
                    let ty = self.optional(v.ty);
                    *v = self.cast_value(&mut inner, v.clone(), ty, test.span())?;
                }
                let literal = self.inactive_value(f, v.ty)?;
                empty.push(self.constant(v.ty, literal));
            }
            let mut computed = computed.into_iter().zip(empty).collect::<Vec<_>>();
            let early = self.split_arm(&mut p.public_only, &mut inner, &mut computed)?;
            let (frame, first) = early.unzip();
            let (first, rest): (Vec<_>, Vec<_>) = computed
                .into_iter()
                .partition(|((field, _), _)| first.iter().any(|first| first.contains(&field.0)));
            let parts = frame.map(|frame| (frame, first)).into_iter();
            for (mut active, mut part) in parts.chain([(inner, rest)]) {
                let values = part.iter().map(|((_, v), _)| v.clone()).collect::<Vec<_>>();
                let ty = self.layout(&values.iter().map(|v| v.ty).collect::<Vec<_>>());
                let mut inactive = self.branch_frame(f, index as u32)?;
                let empty = part.iter().map(|((_, v), constant)| {
                    let constant = *constant;
                    inactive.push(v.ty, Operation::Constant { constant }, Trace::new())
                });
                let empty = empty.collect::<Vec<_>>();
                let blank = self.value_record(&mut inactive, ty, &empty);
                let record = self.value_record(&mut active, ty, &values);
                let mut yes = Box::new(active.arm(ty, Some(record.id)));
                let mut no = Box::new(inactive.arm(ty, Some(blank.id)));
                if index == 0 {
                    std::mem::swap(&mut yes, &mut no)
                }
                let selected = f.push(
                    ty,
                    Operation::If {
                        condition: condition.id,
                        yes,
                        no,
                    },
                    condition.trace.clone(),
                );
                for (field, ((_, v), _)) in part.iter_mut().enumerate() {
                    v.id = f.column(&selected, field as u32, v.ty).id;
                    v.trace.extend(condition.trace.clone());
                }
            }
        }
        // An element that hands out that it is there needs this answer without
        // the label of what else the page computes.
        let field = p.holes[&selector].field;
        for (file, name, span) in &self.placed[placed..] {
            let at = self.graph.error(file, *span, "D18", "");
            p.placed.push((field, name.clone(), at));
            p.public_only.insert(field.0);
        }
        Ok(TemplateNode::Region {
            selector,
            arms: [(0, ids[0]), (1, ids[1])].into(),
            default: None,
        })
    }

    fn children(
        &mut self,
        f: &mut Frame,
        p: &mut Projection,
        children: &'a [JSXChild<'a>],
    ) -> Result<Vec<TemplateNode>> {
        let mut nodes = vec![];
        for child in children {
            match child {
                JSXChild::Element(x) => nodes.push(self.element(f, p, x)?),
                JSXChild::Fragment(x) => nodes.extend(self.children(f, p, &x.children)?),
                JSXChild::Text(t) => {
                    let text = t.value.to_string();
                    let lines = text.lines().collect::<Vec<_>>();
                    let value = lines
                        .iter()
                        .enumerate()
                        .map(|(i, line)| {
                            let line = if i > 0 { line.trim_start() } else { line };
                            if i + 1 < lines.len() {
                                line.trim_end()
                            } else {
                                line
                            }
                        })
                        .filter(|x| !x.is_empty())
                        .collect::<Vec<_>>()
                        .join(" ");
                    if !value.is_empty() {
                        if self.drawing && !value.trim().is_empty() {
                            return Err(self.only_shapes(f, t.span));
                        }
                        p.nodes += 1;
                        nodes.push(TemplateNode::Text {
                            value: crate::frontend::jsx_text(&value).as_str().into(),
                        });
                    }
                }
                JSXChild::ExpressionContainer(c) => {
                    if let Some(e) = c.expression.as_expression() {
                        nodes.push(self.shown(f, p, e)?);
                    }
                }
                _ => return Err(f.fail("unsupported JSX child")),
            }
        }
        Ok(nodes)
    }

    /// Shows an expression in the place of a child.
    fn shown(
        &mut self,
        f: &mut Frame,
        p: &mut Projection,
        e: &'a Expression<'a>,
    ) -> Result<TemplateNode> {
        let inner = e.get_inner_expression();
        let ty = self.graph.checked(&f.file, inner.span())?.clone();
        let site = (f.file.clone(), inner.span().start);
        let list = self.lists.contains_key(&site) && ty.placed_list();
        if self.drawing
            && !self.regions.contains_key(&site)
            && !list
            && !matches!(
                inner,
                Expression::JSXElement(_) | Expression::JSXFragment(_)
            )
        {
            return Err(self.only_shapes(f, inner.span()));
        }
        if let Expression::StaticMemberExpression(m) = inner
            && let Some(output) = self.slot_output(f, p, m)?
        {
            return Ok(output);
        }
        if ty.placed() || self.regions.contains_key(&site) || list {
            return self.template_root(f, p, Some(inner));
        }
        let v = self.expr(f, e)?;
        self.shown_value(f, p, v, &ty)
    }

    /// Shows an instance or a text. Nothing stands in the place of a value that
    /// is absent or `null`.
    fn shown_value(
        &mut self,
        f: &mut Frame,
        p: &mut Projection,
        mut v: Value,
        ty: &Ty,
    ) -> Result<TemplateNode> {
        if ty.shows_instance() {
            return self.mount(f, p, v);
        }
        if self.admits_null(v.ty) {
            v = self.absent_if_null(f, v)?;
        }
        if let Ty::Array(item, _) = ty.present() {
            v = self.map_optional(f, v, |this, f, v| this.run_together(f, v, &item))?;
        }
        p.nodes += 1;
        Ok(TemplateNode::Hole {
            hole: p.hole(v, SinkClass::Text),
        })
    }

    /// Shows an instance. Nothing stands in the place of one that is absent or
    /// `null`.
    fn mount(&mut self, f: &mut Frame, p: &mut Projection, v: Value) -> Result<TemplateNode> {
        let v = match self.admits_null(v.ty) {
            true => self.absent_if_null(f, v)?,
            false => v,
        };
        let mut shown = None;
        let member = self.map_optional(f, v, |this, f, v| {
            let (member, interface) = this.instance(f, v)?;
            shown = Some((member.ty, interface));
            Ok(member)
        })?;
        let (ty, interface) = shown.ok_or_else(|| f.fail("expected an instance"))?;
        p.nodes += 1;
        let member = p.hole(
            member,
            SinkClass::ComponentProperty {
                property: "member".into(),
            },
        );
        // The column can be empty, and the hole names what it holds otherwise.
        if let Some(hole) = p.holes.get_mut(&member) {
            hole.ty = ty;
        }
        Ok(TemplateNode::MemberView {
            member,
            interface,
            view: ViewId(interface.0),
        })
    }

    /// Each hole in a review signs a scalar. An act chosen at run time can
    /// change its fields, so every case supplies the same columns. False
    /// marks an absent field and is distinct from every membership value.
    fn access_fields(
        &mut self,
        f: &mut Frame,
        act: &Value,
        span: Span,
    ) -> Result<Vec<(String, Value)>> {
        let TypeDef::Union { cases } = self.plan.types[act.ty.0 as usize].clone() else {
            let names = self
                .names
                .get(&act.ty)
                .cloned()
                .ok_or_else(|| f.fail("expected one membership act"))?;
            return names
                .into_iter()
                .map(|name| {
                    let field = self.member(f, act.clone(), &name, span)?;
                    Ok((name, field))
                })
                .collect();
        };
        let mut fields = Vec::new();
        let absent = self.ty(TypeDef::Bool);
        for name in [
            "act", "space", "subject", "role", "limit", "until", "members",
        ] {
            let payload = self.ty(match name {
                "subject" => TypeDef::Principal,
                "limit" | "until" | "members" => TypeDef::Number,
                _ => TypeDef::String,
            });
            let ty = if matches!(name, "act" | "space") {
                payload
            } else {
                self.ty(TypeDef::Union {
                    cases: [(0, payload), (1, absent)].into(),
                })
            };
            let mut arms = Map::new();
            for (&tag, &case) in &cases {
                let mut arm = self.branch_frame(f, tag)?;
                let value = if self
                    .names
                    .get(&case)
                    .is_some_and(|names| names.iter().any(|n| n == name))
                {
                    let record = arm.push(
                        case,
                        Operation::UnionGet { union: act.id, tag },
                        act.trace.clone(),
                    );
                    let field = self.member(&mut arm, record, name, span)?;
                    self.cast_value(&mut arm, field, payload, span)?
                } else {
                    self.literal(&mut arm, TypeDef::Bool, Literal::Bool { value: false })
                };
                let column = self.cast_value(&mut arm, value, ty, span)?;
                arms.insert(tag, arm.arm(ty, Some(column.id)));
            }
            let field = f.push(
                ty,
                Operation::Switch {
                    value: act.id,
                    arms,
                    default: None,
                },
                act.trace.clone(),
            );
            fields.push((name.to_owned(), field));
        }
        Ok(fields)
    }

    fn element(
        &mut self,
        f: &mut Frame,
        p: &mut Projection,
        x: &'a JSXElement<'a>,
    ) -> Result<TemplateNode> {
        let open = &x.opening_element;
        let shape = matches!(&open.name, JSXElementName::Identifier(id)
            if id.name != "svg" && crate::types::jsx::drawing(&id.name));
        if self.drawing && !shape {
            return Err(self.only_shapes(f, open.name.span()));
        }
        if shape && !self.drawing {
            return Err(self.graph.error(
                &f.file,
                open.name.span(),
                "PLAN-7",
                "A shape belongs to a drawing. Put it inside an `svg`.",
            ));
        }
        let guest = self
            .graph
            .facts
            .guests
            .get(&(f.file.clone(), open.span.start))
            .cloned();
        let alone = guest.is_some()
            || matches!(&open.name, JSXElementName::Identifier(id)
                if id.name.starts_with("cf-")
                    && component_stands_alone(&id.name));
        if alone && (p.gate.is_none() || p.nodes > 0) {
            return self.alone(f, p, |this, f, own| this.element(f, own, x));
        }
        if let Some((declaration, contract)) = guest {
            return self.guest(
                f,
                p,
                x,
                declaration.frame(&self.graph.request.modules)?,
                &contract,
            );
        }
        if let Some(symbol) = self.graph.sources[f.file.as_str()]
            .refs
            .get(&open.name.span().start)
            && let Some(binding) = f.env.get(&(f.file.clone(), *symbol)).cloned()
        {
            let v = match binding {
                Binding::Local(v) => Some(std::rc::Rc::unwrap_or_clone(v)),
                Binding::Field(n) => Some(self.read(f, &n, open.span)?),
                _ => None,
            };
            if let Some(v) = v
                && self.is_instance(v.ty)
            {
                return self.mount(f, p, v);
            }
        }
        let JSXElementName::Identifier(id) = &open.name else {
            return self.child_element(f, p, x);
        };
        let mut choices = ControlEvents::default();
        let node = if let Some(paths) = self.regions.get(&(f.file.clone(), open.span.start)) {
            let ids = paths
                .iter()
                .map(|pair| {
                    pair.each_ref()
                        .map(|path| TemplateId(self.lock.templates.active[path]))
                })
                .collect::<Vec<_>>();
            // The template owns a static event map. Share the element's ordinary
            // holes and children across its arms, evaluating event arguments only
            // in the arm that binds them.
            let start = p.values.len();
            let placed = self.placed.len();
            let mut shared = Projection::new(p.view);
            shared.item = p.item;
            shared.values = std::mem::take(&mut p.values);
            let node = self.element_body(f, &mut shared, x, id.name.as_str(), &mut choices)?;
            // A branch forwards outer values as parameters with the same IDs
            // but no definitions. Preserve the origins of shared disclosures,
            // holes and arguments before lowering the conditional handlers.
            if choices.disclosed.is_some() || !shared.disclosures.is_empty() {
                for id in shared.values[start..]
                    .iter()
                    .map(|(_, v)| v.id)
                    .chain(shared.access.iter().map(|(id, _)| *id))
                    .chain(shared.disclosures.iter().flatten().copied())
                    .chain(choices.disclosed.iter().flatten().copied())
                {
                    if let Some(origin) = row_column(f, id) {
                        shared.forwarded_columns.insert(id, origin);
                    }
                }
            }
            p.values = std::mem::take(&mut shared.values);
            p.deferred.append(&mut shared.deferred);
            p.public.append(&mut shared.public);
            p.public_only.append(&mut shared.public_only);
            p.placed.append(&mut shared.placed);
            // Another handler makes the element and what is in it anew.
            choices.placed = self.placed[placed..].to_vec();
            let place = |(file, _, span): &(String, _, Span)| (file.clone(), span.start);
            choices.placed.sort_by_key(place);
            choices.placed.dedup_by_key(|placed| place(placed));
            self.event_tree(f, p, &mut ids.into_iter(), &shared, &node, &mut choices)?
        } else {
            self.element_body(f, p, x, id.name.as_str(), &mut choices)?
        };
        if !choices.paired && choices.disclosed.is_some() {
            return Err(f.fail("discloses requires a reviewed event"));
        }
        Ok(node)
    }

    /// The private field that a text control shows, directly or with a literal
    /// for an empty one. Other values can hold public text, so they pass.
    fn private_text(
        &self,
        f: &Frame,
        tag: &str,
        e: &Expression,
        value: &Value,
    ) -> Option<PrivateText> {
        if !matches!(tag, "cf-input" | "cf-textarea") {
            return None;
        }
        let mut shown = e.get_inner_expression();
        while let Expression::LogicalExpression(choice) = shown
            && matches!(choice.operator.as_str(), "??" | "||")
            && match choice.right.get_inner_expression() {
                Expression::StringLiteral(_) => true,
                Expression::TemplateLiteral(text) => text.expressions.is_empty(),
                _ => false,
            }
        {
            shown = choice.left.get_inner_expression();
        }
        let Binding::Field(name) = self.binding(f, shown)? else {
            return None;
        };
        let slot = self.state.get(&name)?;
        let relation = &self.plan.relations[&slot.relation];
        value.trace.iter().find(|read| {
            let policy = read
                .policy
                .and_then(|id| self.plan.policies.get(&PolicyId(id)));
            read.read == name && policy.is_some_and(flow::restricts_readers)
        })?;
        let personal = matches!(relation.scope, Scope::PerUser | Scope::PerSession);
        let mut ty = &self.plan.types[value.ty.0 as usize];
        while let TypeDef::Optional { value } = ty {
            ty = &self.plan.types[value.0 as usize];
        }
        let advice = if personal && *ty == TypeDef::String {
            format!(
                "Give the control one edit handler that writes its text to `{name}` and does \
                 nothing else, and derive other values in the view"
            )
        } else {
            format!(
                "Edit a private text in a `PerUser` or `PerSession` field, and write `{name}` \
                 in another handler"
            )
        };
        let message = format!("`{tag}` would stay blank, because `{name}` is private. {advice}");
        Some(PrivateText {
            row_type: relation.row_type,
            field: slot.field?,
            personal,
            error: self.graph.error(&f.file, e.span(), "CLIENT-62", message),
        })
    }

    fn event_tree(
        &mut self,
        f: &mut Frame,
        p: &mut Projection,
        ids: &mut impl Iterator<Item = [TemplateId; 2]>,
        shared: &Projection,
        node: &TemplateNode,
        choices: &mut ControlEvents<'a>,
    ) -> Result<TemplateNode> {
        if let Some((index, c)) = choices
            .pending
            .iter()
            .enumerate()
            .find_map(|(i, (_, expr))| match *expr {
                Expression::ConditionalExpression(c) => Some((i, c)),
                _ => None,
            })
        {
            let pair = ids.next().ok_or_else(|| f.fail("missing event region"))?;
            let original = choices.pending[index].1;
            let region =
                self.branch_template(f, p, (&c.test, false), pair, |this, inner, arm, i, _| {
                    choices.pending[index].1 =
                        [&c.alternate, &c.consequent][i].get_inner_expression();
                    this.event_tree(inner, arm, ids, shared, node, choices)
                })?;
            choices.pending[index].1 = original;
            return Ok(region);
        }
        for (file, name, span) in &choices.placed {
            self.record_place(file, name, *span)?;
        }
        p.holes.clone_from(&shared.holes);
        p.nodes = shared.nodes;
        // Shared children keep their editor and disclosure bindings in each arm.
        p.editors.clone_from(&shared.editors);
        p.private_texts.clone_from(&shared.private_texts);
        p.disclosures.clone_from(&shared.disclosures);
        p.controls.clone_from(&shared.controls);
        p.access.clone_from(&shared.access);
        p.undisclosed.clone_from(&shared.undisclosed);
        p.forwarded_columns.clone_from(&shared.forwarded_columns);
        let mut node = node.clone();
        let (TemplateNode::Element {
            events, attributes, ..
        }
        | TemplateNode::Component {
            events,
            properties: attributes,
            ..
        }) = &mut node
        else {
            unreachable!()
        };
        for (key, e) in &choices.pending {
            if !self.undefined(f, e) {
                let binding = self.event(f, p, e, key)?;
                if events.insert(key.clone(), binding).is_some() {
                    return Err(f.fail("duplicate event"));
                }
            }
        }
        self.pair_control(f, p, attributes, events, choices)?;
        Ok(node)
    }

    fn pair_control(
        &self,
        f: &Frame,
        p: &mut Projection,
        attributes: &Map<Text, Attribute>,
        events: &mut Map<Text, EventBinding>,
        choices: &mut ControlEvents<'a>,
    ) -> Result<()> {
        let mut reviewed = false;
        if attributes.contains_key(&Text::from("data-ui-action")) {
            for binding in events.values_mut() {
                let EventBindingTarget::Handler { handler } = binding.target else {
                    continue;
                };
                if !self.reviewable(handler) {
                    continue;
                }
                if reviewed {
                    return Err(f.fail("bind one reviewed event per control"));
                }
                binding.prediction = Prediction::ConfirmedOnly;
                let node = p.disclosures.len() as u32;
                p.controls.push((f.file.clone(), choices.tag));
                p.disclosures
                    .push(choices.disclosed.clone().unwrap_or_default());
                p.undisclosed.push(self.graph.error(
                    &f.file,
                    choices.tag,
                    "LANG-122",
                    "a reviewed control sends a value that it does not disclose. Show the value \
                     in the same template and list it in `discloses`, or send what the person \
                     entered",
                ));
                binding.target = EventBindingTarget::Reviewed {
                    handler,
                    node,
                    discloses: Set::new(),
                };
                reviewed = true;
            }
        }
        choices.paired |= reviewed;
        Ok(())
    }

    fn element_body(
        &mut self,
        f: &mut Frame,
        p: &mut Projection,
        x: &'a JSXElement<'a>,
        tag: &str,
        choices: &mut ControlEvents<'a>,
    ) -> Result<TemplateNode> {
        let open = &x.opening_element;
        choices.tag = open.span;
        let mut principal = None;
        let component = tag.starts_with("cf-");
        if component && component_hands_out(tag) {
            self.record_place(&f.file, tag, open.name.span())?;
        }
        let vector = crate::types::jsx::drawing(tag);
        let mut attributes = Map::new();
        let mut events = Map::new();
        p.nodes += 1;
        for attr in &open.attributes {
            let JSXAttributeItem::Attribute(a) = attr else {
                return Err(f.fail("name each JSX attribute"));
            };
            let JSXAttributeName::Identifier(id) = &a.name else {
                return Err(f.fail("use a named attribute"));
            };
            let key = id.name.as_str();
            let key = match key {
                "$value"
                    if matches!(tag, "cf-author" | "cf-code-editor")
                        || tag.starts_with("cf-cfc-") =>
                {
                    "value"
                }
                "$terms" | "$policy" | "$output" => &key[1..],
                "$cell" | "$profile" | "$messages" | "$previewMessage" => &key[1..],
                "className" => "class",
                "strokeWidth" => "stroke-width",
                "strokeLinecap" => "stroke-linecap",
                "strokeLinejoin" => "stroke-linejoin",
                "fillRule" => "fill-rule",
                "fillOpacity" => "fill-opacity",
                "strokeOpacity" => "stroke-opacity",
                _ => key,
            };
            let value = match &a.value {
                _ if tag == "cf-cfc-render-boundary" && key == "maxConfidentiality" => {
                    let element = self.ty(TypeDef::String);
                    let ty = self.ty(TypeDef::Array { element });
                    Attribute::Constant {
                        value: self.constant(ty, Literal::Array { elements: vec![] }),
                    }
                }
                Some(JSXAttributeValue::ExpressionContainer(c)) => {
                    let e = c
                        .expression
                        .as_expression()
                        .ok_or_else(|| f.fail("empty JSX expression"))?;
                    if key == "discloses" {
                        let Expression::ArrayExpression(array) = e else {
                            return Err(f.fail("expected a disclosure set"));
                        };
                        let mut values = vec![];
                        for item in &array.elements {
                            let item = item
                                .as_expression()
                                .ok_or_else(|| f.fail("expected a view value"))?;
                            let value = self.expr(f, item)?;
                            if self.admits_null(value.ty) {
                                return Err(self.graph.error(
                                    &f.file,
                                    item.span(),
                                    "LANG-122",
                                    "a disclosed value cannot be `null`. Show and disclose a text made from it, as in `const note = row.note === null ? \"none\" : row.note`",
                                ));
                            }
                            values.push(value.id);
                        }
                        choices.disclosed = Some(values);
                        continue;
                    }
                    if let Some(event) = key.strip_prefix("on") {
                        if vector {
                            return Err(self.graph.error(
                                &f.file,
                                a.span,
                                "PLAN-7",
                                format!(
                                    "A drawing handles no events. Put `{key}` on an element \
                                     around it."
                                ),
                            ));
                        }
                        let event = event.to_ascii_lowercase().as_str().into();
                        let e = e.get_inner_expression();
                        if matches!(e, Expression::ConditionalExpression(_)) {
                            choices.pending.push((event, e));
                            continue;
                        }
                        if self.undefined(f, e) {
                            continue;
                        }
                        let binding = self.event(f, p, e, &event)?;
                        if events.insert(event, binding).is_some() {
                            return Err(f.fail("duplicate event"));
                        }
                        continue;
                    }
                    if tag == "cf-access" && key == "value" {
                        let act = self.expr(f, e)?;
                        let mut holes = Vec::new();
                        for (name, field) in self.access_fields(f, &act, a.span)? {
                            let property = match name.as_str() {
                                "act" => "accessAct",
                                "space" => "accessSpace",
                                "subject" => "accessSubject",
                                "role" => "accessRole",
                                "limit" => "accessLimit",
                                "until" => "accessUntil",
                                "members" => "accessMembers",
                                _ => return Err(f.fail("unexpected field in a membership act")),
                            };
                            let shape = self.property_shape(f, tag, property, field.ty)?;
                            let sink = SinkClass::ComponentProperty {
                                property: property.into(),
                            };
                            if self.takes_public_data(tag, property, &sink, field.ty) {
                                p.public_property(
                                    tag,
                                    property,
                                    self.graph.error(&f.file, a.span, "D18", ""),
                                );
                            }
                            let hole = p.hole(field, sink);
                            holes.push(hole);
                            let attribute = match shape {
                                Some(shape) => Attribute::Named {
                                    hole,
                                    shape: shape.into(),
                                },
                                None => Attribute::Hole { hole },
                            };
                            attributes.insert(property.into(), attribute);
                        }
                        p.access.push((act.id, holes));
                        continue;
                    }
                    if tag == "cf-principal" && key == "value" {
                        p.nodes += 1;
                        let value = self.expr(f, e)?;
                        principal = Some(p.hole(self.present(f, value)?, SinkClass::Text));
                        continue;
                    }
                    if tag == "cf-profile-badge" && key == "person" {
                        // A reference's fields travel by position, so its
                        // kind would be lost on the way to the face. The
                        // checked type says which it is, and the property
                        // the value is sent to carries that.
                        let value = self.expr(f, e)?;
                        let property = match self.names.get(&value.ty).map(Vec::as_slice) {
                            Some([name]) if name == "principal" => "personPrincipal",
                            Some([name]) if name == "address" => "personAddress",
                            _ => {
                                return Err(f.fail(
                                    "name a person by { principal } or by { address }, one in each face",
                                ));
                            }
                        };
                        let hole = p.hole(
                            value,
                            SinkClass::ComponentProperty {
                                property: property.into(),
                            },
                        );
                        if attributes
                            .insert(property.into(), Attribute::Hole { hole })
                            .is_some()
                        {
                            return Err(f.fail("duplicate attribute"));
                        }
                        continue;
                    }
                    if matches!(
                        (tag, key),
                        ("cf-person-input", "excludeAddresses" | "excludePrincipals")
                            | ("cf-people", "addresses" | "principals")
                    ) {
                        // As for a face: the kind of the references is in
                        // the property they are sent to, which the checked
                        // type of each property fixes.
                        let value = self.expr(f, e)?;
                        let named = match self.plan.types[value.ty.0 as usize] {
                            TypeDef::Array { element } => {
                                self.names.get(&element).map(Vec::as_slice)
                            }
                            _ => None,
                        };
                        let wanted = if key.to_ascii_lowercase().ends_with("principals") {
                            "principal"
                        } else {
                            "address"
                        };
                        if !matches!(named, Some([name]) if name == wanted) {
                            return Err(
                                f.fail("give a list projected to { principal } or to { address }")
                            );
                        }
                        let hole = p.hole(
                            value,
                            SinkClass::ComponentProperty {
                                property: key.into(),
                            },
                        );
                        if attributes
                            .insert(key.into(), Attribute::Hole { hole })
                            .is_some()
                        {
                            return Err(f.fail("duplicate attribute"));
                        }
                        continue;
                    }
                    if key == "style" && !vector {
                        self.style(f, p, e)?
                    } else if vector && let Some((ty, value)) = drawn(e) {
                        let ty = self.ty(ty);
                        Attribute::Constant {
                            value: self.constant(ty, value),
                        }
                    } else if vector {
                        self.check_drawn(f, (tag, key), e)?;
                        let value = self.expr(f, e)?;
                        Attribute::Hole {
                            hole: p.hole(value, SinkClass::Attribute),
                        }
                    } else if (component || key.starts_with("aria-"))
                        && let Some((ty, value)) = scalar(e)
                    {
                        // A literal is part of the template, so the conditions
                        // around the element add no label to it. `record_place` asks
                        // for theirs.
                        let ty = self.ty(ty);
                        Attribute::Constant {
                            value: self.constant(ty, value),
                        }
                    } else {
                        let mut value = if key == "href" && self.undefined(f, e) {
                            let string = self.ty(TypeDef::String);
                            let optional = self.optional(string);
                            self.expected(f, e, optional)?
                        } else {
                            self.expr(f, e)?
                        };
                        let sink = if key == "src" {
                            // The verifier refuses anything but a stored file.
                            SinkClass::BlobSource
                        } else if key == "href" {
                            if self.member_records.contains(&value.ty) {
                                value = self.instance(f, value)?.0;
                            }
                            let mut ty = value.ty;
                            if let TypeDef::Optional { value } = self.plan.types[ty.0 as usize] {
                                ty = value;
                            }
                            match self.plan.types[ty.0 as usize] {
                                TypeDef::Reference {
                                    kind: RefKind::Instance { .. } | RefKind::RowRef { .. },
                                } => SinkClass::InsideLink,
                                TypeDef::String => SinkClass::OutsideLink,
                                _ => {
                                    return Err(
                                        f.fail("expected a row, instance or string for href")
                                    );
                                }
                            }
                        } else if component || matches!(key, "disabled" | "value" | "checked") {
                            SinkClass::ComponentProperty {
                                property: key.into(),
                            }
                        } else {
                            SinkClass::Attribute
                        };
                        if matches!(key, "cell" | "profile")
                            && self.member_records.contains(&value.ty)
                        {
                            value = self.instance(f, value)?.0;
                        }
                        let shape =
                            if component && matches!(sink, SinkClass::ComponentProperty { .. }) {
                                self.property_shape(f, tag, key, value.ty)?
                            } else {
                                None
                            };
                        // The row holds an empty text for a bound editor. The text
                        // itself comes in the editor's stream, whose readers the
                        // server checks.
                        let editor = tag == "cf-code-editor" && id.name == "$value";
                        if component && !editor && self.takes_public_data(tag, key, &sink, value.ty)
                        {
                            let at = self.graph.error(&f.file, a.span, "D18", "");
                            p.public_property(tag, key, at);
                        }
                        let private = match key {
                            "value" => self.private_text(f, tag, e, &value),
                            _ => None,
                        };
                        let hole = p.hole(value, sink);
                        p.private_texts.extend(private.map(|text| (hole, text)));
                        if editor {
                            let Some(Binding::Field(name)) = self.binding(f, e) else {
                                return Err(f.fail("bind the editor to a stored Text field"));
                            };
                            let slot = &self.state[&name];
                            p.editors.insert(
                                hole,
                                slot.writable
                                    .ok_or_else(|| f.fail("editor needs a writable field"))?,
                            );
                        }
                        match shape {
                            Some(shape) => Attribute::Named {
                                hole,
                                shape: shape.into(),
                            },
                            None => Attribute::Hole { hole },
                        }
                    }
                }
                Some(JSXAttributeValue::StringLiteral(l)) if key == "href" => {
                    let value = self.literal(
                        f,
                        TypeDef::String,
                        Literal::String {
                            value: crate::frontend::jsx_attribute(l),
                        },
                    );
                    Attribute::Hole {
                        hole: p.hole(value, SinkClass::OutsideLink),
                    }
                }
                Some(JSXAttributeValue::StringLiteral(l)) => {
                    let value = crate::frontend::jsx_attribute(l);
                    if key == "style" {
                        self.check_style(f, l.span, &String::from_utf16_lossy(&value.to_utf16()))?;
                    }
                    let ty = self.ty(TypeDef::String);
                    Attribute::Constant {
                        value: self.constant(ty, Literal::String { value }),
                    }
                }
                None => {
                    let ty = self.ty(TypeDef::Bool);
                    Attribute::Constant {
                        value: self.constant(ty, Literal::Bool { value: true }),
                    }
                }
                _ => return Err(f.fail("unsupported attribute value")),
            };
            if vector
                && let Attribute::Constant { value } = value
                && let Constant::Value { value, .. } = &self.plan.constants[value.0 as usize]
                && commonfabric_core_verify::drawing_attribute(&key.into(), value) != Some(true)
            {
                return Err(self.refused_drawing(f, a.span, (tag, key), value));
            }
            if attributes.insert(key.into(), value).is_some() {
                return Err(f.fail("duplicate attribute"));
            }
        }
        if tag == "cf-url-param" && !choices.pending.is_empty() {
            return Err(f.fail(
                "`cf-url-param` does nothing in a conditional, so bind one handler and \
                 choose inside it",
            ));
        }
        if tag == "cf-url-param"
            && (events.is_empty()
                || events
                    .values()
                    .any(|event: &EventBinding| event.prediction != Prediction::SessionLocal))
        {
            return Err(f.fail(
                "opening a link sends this event, so bind a handler that writes only \
                 `PerSession` state",
            ));
        }
        if choices.pending.is_empty() {
            self.pair_control(f, p, &attributes, &mut events, choices)?;
        }
        let first_child = HoleId(p.holes.len() as u32);
        let children = if let Some(hole) = principal {
            vec![TemplateNode::Hole { hole }]
        } else {
            let outer = std::mem::replace(&mut self.drawing, vector);
            let children = self.children(f, p, &x.children);
            self.drawing = outer;
            children?
        };
        if tag == "cf-cfc-render-boundary" {
            let policy = PolicyId(self.lock.policies.active["render:public"]);
            self.plan.policies.insert(policy, schema::empty_policy());
            for (_, hole) in p.holes.range_mut(first_child..) {
                if hole.sink == SinkClass::Text {
                    hole.sink = SinkClass::Trusted { policy };
                }
            }
        }
        Ok(if component {
            TemplateNode::Component {
                component: tag.into(),
                properties: attributes,
                events,
                children,
            }
        } else {
            TemplateNode::Element {
                tag: tag.into(),
                attributes,
                events,
                children,
            }
        })
    }

    pub(super) fn fork_projection(&mut self, f: &mut Frame) {
        let locals = self.plan.functions[f.id.0 as usize].locals.clone();
        f.id = self.frame(&f.file, true).id;
        self.plan.functions[f.id.0 as usize].locals = locals;
    }

    // A window expression is evaluated once for the query. Compact the
    // enclosing projection so only its actual input reaches the window.
    pub(super) fn computed_bound(
        &mut self,
        mut f: Frame,
        e: &'a Expression<'a>,
        next: Option<ParameterId>,
    ) -> Result<ComputedBound> {
        self.graph.budget.charge(
            &f.file,
            64 * (1 + f.types.len() + f.env.len() + f.block.instructions.len()),
        )?;
        self.fork_projection(&mut f);
        let start = f.callback_start();
        let value = self.expr(&mut f, e)?;
        let wrote_capture = f.wrote_capture(start, self.graph.budget)?;
        if self.plan.types[value.ty.0 as usize] != TypeDef::Number {
            return Err(f.fail("use a numeric slice bound"));
        }
        f.block.exit = Exit::Return {
            value: Some(value.id),
        };
        let live = compact_block(&self.plan.functions, &mut f.block, None)?;
        let count = f.block.parameters.len();
        let parameter = f.slots.iter().find_map(|(name, slot)| {
            let state = self.state.get(name)?;
            (state.field.is_some() && live.contains_key(&slot.id)).then_some(Parameter {
                id: next.unwrap_or(ParameterId(slot.id.0)),
                ty: slot.ty,
                source: ParameterSource::Input { input: state.input },
            })
        });
        let function = self.finish(f, value.ty, false)?;
        if wrote_capture {
            return Ok(ComputedBound::Snapshot(COLLECTION_MUTATION));
        }
        if count > 1 || count == 1 && parameter.is_none() {
            return Ok(ComputedBound::Snapshot(
                "Use at most one scalar input per list slice bound, or slice an array snapshot.",
            ));
        }
        let argument = match &parameter {
            Some(p) => QueryArgument::ComputeWithParameter { id: p.id, function },
            None => QueryArgument::Compute { function },
        };
        Ok(ComputedBound::Query(argument, parameter, value.trace))
    }

    pub(super) fn member_inputs(&mut self, root: &str) -> Result<()> {
        for (name, slot) in &self.state {
            let slot_ty = self.plan.inputs[&slot.input].ty;
            let (ty, absent) = match self.plan.types[slot_ty.0 as usize] {
                TypeDef::Optional { value } => (value, true),
                _ => (slot_ty, false),
            };
            if let TypeDef::Reference {
                kind: RefKind::Instance { interface },
            } = self.plan.types[ty.0 as usize]
            {
                for (&export, field) in &self.plan.interface.requires[&interface].outputs {
                    let label = String::from_utf16(&field.name.current.to_utf16())
                        .map_err(|_| Error::error("", "PLAN-14", "invalid output name"))?;
                    let path = format!("member:{root}.{name}.{label}");
                    // Only a list that the page shows has a name where the
                    // instance can be absent.
                    if absent && !self.lock.exports.active.contains_key(&path) {
                        continue;
                    }
                    let input = InputId(self.lock.exports.active[&path]);
                    let declared = &self.plan.types[field.ty.ty.0 as usize];
                    let declared = matches!(declared, TypeDef::Optional { .. });
                    let ty = if field.ty.optional || absent && !declared {
                        let ty = TypeDef::Optional { value: field.ty.ty };
                        TypeId(
                            self.plan
                                .types
                                .iter()
                                .position(|t| *t == ty)
                                .unwrap_or_else(|| {
                                    self.plan.types.push(ty);
                                    self.plan.types.len() - 1
                                }) as u32,
                        )
                    } else {
                        field.ty.ty
                    };
                    self.plan.inputs.insert(
                        input,
                        InputDef {
                            wish: None,
                            scope: None,
                            ty,
                            kind: if matches!(
                                self.plan.types[ty.0 as usize],
                                TypeDef::Reference { .. }
                            ) {
                                InputKind::Reference {
                                    reads: Set::new(),
                                    writes: Set::new(),
                                }
                            } else {
                                InputKind::Value
                            },
                            default: None,
                            requires_integrity: field.ty.requires_integrity,
                        },
                    );
                    // A page gets the fields of an instance by their names. The
                    // lists of one that can be absent need a source without it.
                    if !self.entry || absent {
                        self.plan.interface.member_inputs.insert(
                            input,
                            MemberInput {
                                instance: slot.input,
                                export,
                            },
                        );
                    }
                    let fields = match absent {
                        true => &mut self.optional_lists,
                        false => &mut self.projections,
                    };
                    fields.insert((name.clone(), label), input);
                }
            }
        }
        Ok(())
    }
    pub(super) fn outputs(
        &mut self,
        file: &str,
        body: Body<'a>,
        root: &str,
        outputs: Map<String, &'a Expression<'a>>,
        declared: &Fields,
        delegate: Option<&'a Expression<'a>>,
    ) -> Result<()> {
        let mut f = self.frame(file, true);
        let mut parameters = vec![];
        let mut inputs = Set::new();
        let mut collections = Map::new();
        let mut instance_sources = Map::new();
        for (key, app) in &self.applications {
            if let Some(t) = self.graph.facts.instance_args.get(key) {
                instance_sources.insert(
                    key.clone(),
                    (
                        SubPlanUseId(self.lock.derived_sites.active[&app.site]),
                        t.clone(),
                    ),
                );
            }
        }
        let mut handles = Map::new();
        for (start, (sub_plan, t)) in instance_sources {
            let interface = self.contract(None, &t)?;
            let element = self.ty(TypeDef::Reference {
                kind: RefKind::Instance { interface },
            });
            let ty = self.ty(TypeDef::Array { element });
            let array = f.param(ty);
            parameters.push(Parameter {
                id: ParameterId(array.id.0),
                source: ParameterSource::Caller,
                ty,
            });
            handles.insert(ParameterId(array.id.0), (sub_plan, element));
            self.instances.insert(start, array);
        }
        // Apply receives source arrays before its other arguments.
        let lists: Vec<_> = self
            .state
            .iter()
            .filter(|(_, s)| s.field.is_none())
            .map(|(n, s)| (n.clone(), s.input, s.relation))
            .collect();
        for (name, input, relation) in lists {
            let row_type = self.plan.relations[&relation].row_type;
            let element = self.ty(TypeDef::Reference {
                kind: RefKind::RowRef { row_type },
            });
            let ty = self.ty(TypeDef::Array { element });
            let v = f.param(ty);
            parameters.push(Parameter {
                id: ParameterId(v.id.0),
                source: ParameterSource::Input { input },
                ty,
            });
            collections.insert(input, relation);
            f.slots.insert(name, v);
        }
        for (name, slot) in &self.state {
            if slot.field.is_none() {
                continue;
            }
            let input = slot.input;
            let ty = self.plan.inputs[&input].ty;
            let v = f.param(ty);
            parameters.push(Parameter {
                id: ParameterId(v.id.0),
                source: ParameterSource::Input { input },
                ty,
            });
            inputs.insert(ViewInput::Binding { input });
            f.slots.insert(name.clone(), v);
        }
        // Guards consume the availability wrapper. Compaction keeps this
        // argument only in projections that actually test the input.
        let mut guard_slots = Map::new();
        for (name, input) in self
            .state
            .iter()
            .map(|(n, s)| (n.clone(), s.input))
            .collect::<Vec<_>>()
        {
            let def = &self.plan.inputs[&input];
            if def.wish.is_none() {
                continue;
            }
            let ty = def.ty;
            let available = self.ty(TypeDef::Available { value: ty });
            let v = f.param(available);
            guard_slots.insert(input, v.id);
            parameters.push(Parameter {
                id: ParameterId(v.id.0),
                source: ParameterSource::Input { input },
                ty,
            });
            f.slots.insert(format!("?{name}"), v);
        }
        for ((name, label), input) in self.projections.clone() {
            if !self.state.contains_key(&name) {
                continue;
            }
            let ty = self.plan.inputs[&input].ty;
            let available = self.ty(TypeDef::Available { value: ty });
            let value = f.param(ty);
            let wrapper = f.param(available);
            for id in [value.id, wrapper.id] {
                parameters.push(Parameter {
                    id: ParameterId(id.0),
                    source: ParameterSource::Input { input },
                    ty,
                });
            }
            inputs.insert(ViewInput::Binding { input });
            guard_slots.insert(input, wrapper.id);
            f.slots.insert(format!("?{name}.{label}"), wrapper);
            f.slots.insert(format!("{name}.{label}"), value);
        }
        if let Some(param) = body.params.items.first() {
            if param.initializer.is_some() {
                return Err(f.fail("use declared defaults"));
            }
            self.bind_fields(&mut f, &param.pattern, Binding::State)?;
        }
        // A role read implicitly uses the viewer. Compaction removes unused parameters.
        if body.params.items.len() > 1
            || !self.graph.facts.guests.is_empty()
            || self.graph.facts.calls.values().any(
                |(_, t, _)| matches!(t, Ty::Author(name) if name == "myRole" || name == "members"),
            )
        {
            let mut context = vec![
                (
                    "viewer".to_owned(),
                    TypeDef::Principal,
                    ParameterSource::Viewer,
                    ViewInput::Viewer,
                ),
                (
                    "utcDay".to_owned(),
                    TypeDef::Date,
                    ParameterSource::CurrentDate,
                    ViewInput::CurrentDate,
                ),
            ];
            context.extend(self.periods()?.into_iter().map(|seconds| {
                (
                    period::name(seconds),
                    TypeDef::Time,
                    ParameterSource::TimeBucket { seconds },
                    ViewInput::TimeBucket { seconds },
                )
            }));
            for (name, definition, source, input) in context {
                let ty = self.ty(definition);
                let v = f.param(ty);
                parameters.push(Parameter {
                    id: ParameterId(v.id.0),
                    source,
                    ty,
                });
                inputs.insert(input);
                f.context.insert(name, v);
            }
        }
        // Allocate caller arguments before the body emits instructions. Each
        // projection keeps only its own parameters during SSA compaction.
        let mut queries = Map::new();
        for (name, expr) in &outputs {
            let symbol = match expr.get_inner_expression() {
                Expression::Identifier(id) => self.graph.symbol(file, id),
                _ => None,
            };
            let Some(&number) = self.lock.views.active.get(&format!("{root}.{name}")) else {
                continue;
            };
            let Some(ty) = declared
                .get(name)
                .map(|d| &d.ty)
                .or_else(|| self.graph.checked(file, expr.span()).ok())
            else {
                continue;
            };
            self.tool_views
                .insert(name.clone(), (ViewId(number), ty.clone(), symbol.clone()));
            if let Ty::Function(args, _, crate::types::Effect::PURE) = ty {
                let Expression::ArrowFunctionExpression(arrow) = symbol
                    .as_ref()
                    .and_then(|key| self.graph.initializer(key))
                    .unwrap_or_else(|| expr.get_inner_expression())
                else {
                    return Err(f.fail("expected a query arrow"));
                };
                let ([arg], [param]) = (args.as_slice(), arrow.params.items.as_slice()) else {
                    return Err(f.fail("expected one query parameter"));
                };
                let ty = self.scalar(&arg.clone())?;
                let v = f.param(ty);
                parameters.push(Parameter {
                    id: ParameterId(v.id.0),
                    source: ParameterSource::Caller,
                    ty,
                });
                queries.insert(name.clone(), (arrow, param, v));
            }
        }
        self.response_inputs(&mut f, &mut parameters, &mut inputs)?;
        if let Some(param) = body.params.items.get(1) {
            if param.initializer.is_some() {
                return Err(f.fail("use the supplied pattern context"));
            }
            self.bind_fields(&mut f, &param.pattern, Binding::Context)?;
        }
        for st in &body.body.statements[..body.body.statements.len() - 1] {
            if let Statement::ExpressionStatement(statement) = st
                && let Expression::CallExpression(call) =
                    statement.expression.get_inner_expression()
                && matches!(self.graph.operation(file,call)?, Ty::Author(name) if name=="onInsert")
            {
                let [Argument::CallExpression(source), handler] = call.arguments.as_slice() else {
                    return Err(f.fail("use onInsert(members(), handler(state))"));
                };
                if !source.arguments.is_empty()
                    || !matches!(self.graph.operation(file,source)?,Ty::Author(name) if name=="members")
                {
                    return Err(
                        f.fail("use the current space's members() as the insertion trigger")
                    );
                }
                let handler = self
                    .verb(
                        &f,
                        handler
                            .as_expression()
                            .ok_or_else(|| f.fail("expected a bound handler"))?,
                    )?
                    .ok_or_else(|| f.fail("expected a bound handler"))?;
                self.member_rule(&f, handler)?;
                continue;
            }
            self.statement(&mut f, st)?
        }
        let mut captures = false;
        if f.block.instructions.is_empty() {
            for e in outputs.values() {
                captures = captures || self.output_captures(&f, e)? == Captures::Inputs;
            }
        }
        if captures
            || !self.lists.is_empty()
            || !self.sites.is_empty()
            || !collections.is_empty()
            || self
                .graph
                .facts
                .calls
                .values()
                .any(|(_, t, _)| matches!(t,Ty::Author(name) if name=="members" || name=="present"))
        {
            self.projection = Some(ProjectionSnapshot::new(&f, &parameters, self.graph.budget)?);
        }
        if let Some(source) = delegate {
            let Some(Binding::Field(name)) = self.binding(&f, source) else {
                return Err(self.graph.error(
                    file,
                    source.span(),
                    "PLAN-61",
                    "spread a bound InstanceRef input",
                ));
            };
            let input = self.state[&name].input;
            let def = &self.plan.inputs[&input];
            if def.wish.is_some()
                || !matches!(
                    self.plan.types[def.ty.0 as usize],
                    TypeDef::Reference {
                        kind: RefKind::Instance { .. }
                    }
                )
            {
                return Err(f.fail("spread a bound InstanceRef input"));
            }
            self.plan.interface.delegate = Some(input);
        }
        let base = f;
        let mut first = true;
        let title = outputs.get("[TITLE]").copied();
        // A nested mount must keep the wrapper as the parent of its provider.
        // Give it a private member template, outside the public export set.
        let exports = outputs.clone();
        let fallback = delegate.filter(|_| !outputs.contains_key("[UI]"));
        let projections = outputs
            .into_iter()
            .map(|(name, e)| (name, e, false))
            .chain(fallback.map(|source| ("[UI]".into(), source, true)));
        for (name, e, forwarding) in projections {
            let path = if forwarding {
                format!("{root}/delegate")
            } else {
                format!("{root}.{name}")
            };
            if declared.get(&name).is_some_and(|field| {
                field
                    .attributes
                    .iter()
                    .any(|(role, _)| schema::write_attribute(role))
            }) {
                let source = if let Expression::CallExpression(call) = e.get_inner_expression()
                    && call.arguments.is_empty()
                    && let Expression::StaticMemberExpression(m) = &call.callee
                    && m.property.name == "get"
                {
                    &m.object
                } else {
                    e
                };
                if !matches!(self.binding(&base, source), Some(Binding::Field(ref key)) if key == &name)
                    || self
                        .state
                        .get(&name)
                        .is_none_or(|slot| slot.field.is_none())
                {
                    return Err(self.graph.error(
                        file,
                        e.span(),
                        "PLAN-50",
                        "write policy requires a direct export of the stored field",
                    ));
                }
            }
            let verb = self.verb(&base, e)?;
            let key = if forwarding {
                format!("delegate:{root}")
            } else {
                export_path(Some(&self.lock), &path, verb.is_some())
            };
            let id = *self.lock.exports.active.get(&key).ok_or_else(|| {
                self.graph.error(
                    file,
                    e.span(),
                    "PLAN-18",
                    "expected a declared verb binding",
                )
            })?;
            if let Some(handler) = verb {
                let h = self.plan.handlers.get_mut(&handler).unwrap();
                if h.exported_verb.replace(VerbId(id)).is_some() {
                    return Err(base.fail("export each handler once"));
                }
                self.plan.interface.verbs.insert(
                    VerbId(id),
                    ExportVerb {
                        name: export(&name),
                        handler,
                        argument_row_type: h.argument_row_type,
                        result: h.result,
                        effects: h.effects.clone(),
                        caller_requirements: None,
                        work: work(h.effects.reads.relations.clone()),
                    },
                );
                continue;
            }
            self.graph.budget.charge(
                file,
                64 * (1 + base.block.instructions.len() + base.env.len() + base.slots.len()),
            )?;
            let mut f = base.clone_with_budget(self.graph.budget)?;
            if !first {
                self.fork_projection(&mut f);
            }
            first = false;
            let mut inputs = inputs.clone();
            let mut parameters = parameters.clone();
            let view = ViewId(self.lock.views.active[&path]);
            let mut projection = Projection::new(view);
            let declared_text = declared.get(&name).is_some_and(|field| {
                matches!(&field.ty, Ty::Text)
                    || matches!(&field.ty,Ty::Writable(t) if **t==Ty::Text)
            });
            if let Some(Binding::Field(source)) = self.binding(&f, e)
                && let Some(slot) = self.state.get(&source)
                && let Some(field) = slot.field
                && self.plan.relations[&slot.relation].fields[&field].storage
                    == StorageClass::CollaborativeText
                && (declared_text || !declared.contains_key(&name))
            {
                let writable = declared
                    .get(&name)
                    .is_some_and(|field| matches!(field.ty, Ty::Writable(_)));
                let input = if writable {
                    slot.writable
                        .ok_or_else(|| f.fail("missing writable text binding"))?
                } else {
                    slot.input
                };
                self.plan.interface.text_exports.insert(view, input);
            } else if declared_text {
                return Err(f.fail("a Text export requires a stored text field"));
            }
            let caller_slot = queries.get(&name).map(|(_, _, v)| v.id);
            let start = f.callback_start();
            let caller = if let Some((arrow, param, v)) = queries.remove(&name) {
                let value = match (&param.initializer, &self.plan.types[v.ty.0 as usize]) {
                    (Some(default), &TypeDef::Optional { value: ty }) => {
                        self.value_or(&mut f, v, (ty, None), param.span, |this, inner| {
                            this.expected(inner, default, ty)
                        })?
                    }
                    _ => v,
                };
                self.bind_value(&mut f, &param.pattern, value)?;
                let body = Body::arrow(arrow);
                let returned = body
                    .returned()
                    .ok_or_else(|| f.fail("expected a query return value"))?;
                for st in &body.body.statements[..body.body.statements.len() - 1] {
                    self.statement(&mut f, st)?;
                }
                Some(returned)
            } else {
                None
            };
            let collection_output = match e.get_inner_expression() {
                Expression::CallExpression(c) => {
                    matches!(self.graph.operation(file,c)?,Ty::Method(_,method) if matches!(method.as_str(),"map"|"some"|"every"))
                }
                Expression::StaticMemberExpression(m) if m.property.name == "length" => {
                    matches!(m.object.get_inner_expression(),Expression::CallExpression(c) if matches!(self.graph.operation(file,c)?,Ty::Method(t,method) if matches!(&**t, Ty::Array(..)) && matches!(method.as_str(),"filter"|"toSorted"|"toReversed"|"slice")))
                }
                _ => false,
            };
            let reduction = !matches!(
                e.get_inner_expression(),
                Expression::CallExpression(c)
                    if matches!(self.graph.operation(file, c)?, Ty::Method(_, method) if method == "map")
            );
            let query = QueryId(id);
            let target = UiTarget::from_export(&name);
            let presentation = target.is_some() || name == "[UI]";
            let pipeline = if presentation {
                None
            } else if let Some(returned) = caller
                && self.caller_collection(&f, returned, &parameters)?
            {
                // The pipeline replaces the frame and the changes it records.
                self.export_changes(&f, start, file, &name, e, &exports)?;
                let saved = self.projection.replace(ProjectionSnapshot::new(
                    &f,
                    &parameters,
                    self.graph.budget,
                )?);
                let result = self.pipeline_output(&mut f, returned, query, &path)?;
                self.projection = saved;
                result
            } else if caller.is_some() {
                None
            } else {
                self.pipeline_output(&mut f, e, query, &path)?
            };
            let window = pipeline.as_ref().and_then(|p| p.window.clone());
            let untraced = pipeline.as_ref().is_some_and(|p| p.untraced);
            let mapped = pipeline.as_ref().is_some_and(|v| v.mapped);
            let piped = pipeline.is_some();
            if !presentation
                && pipeline.is_none()
                && collection_output
                && !self.contains_request(&f, e)
                // The query leaves out the work of the pattern body. Beside such
                // work, a list keeps its delivery as one array value.
                && if reduction {
                    ProjectionEffects::new(&self.plan.functions).can_replace_frame(&base)
                } else {
                    base.block.instructions.is_empty()
                }
            {
                // Only the function evaluator gives an output a declared label.
                let labeled = declared
                    .get(&name)
                    .is_some_and(|field| !field.attributes.is_empty());
                if !labeled && self.collection_output(&f, e, &name, view, id)? {
                    continue;
                }
            }
            let mut fields = Map::new();
            let mut template = None;
            let mut collection_type = None;
            let mut public = Set::new();
            let (value, dynamic) = if presentation {
                if !forwarding
                    && (target.is_none() || name == UiTarget::WEB)
                    && let Some(title) = title
                    && !self.undefined(&f, title)
                {
                    let value = self.expr(&mut f, title)?;
                    projection.hole(value, SinkClass::Title);
                }
                let root = self.template_root(&mut f, &mut projection, Some(e))?;
                let lists = (body.body.span, &collections);
                self.page_issues(&f, lists, &parameters, &inputs, &guard_slots)?;
                let tid = TemplateId(self.lock.templates.active[&path]);
                template = Some(tid);
                self.install_template(Some(&f), tid, root, &mut projection)?;
                public = self.public_columns(&mut projection);
                self.record_late(&f, &mut projection, &public)?;
                self.record_public(&f.file, &mut projection)?;
                (
                    projection
                        .values
                        .iter()
                        .flat_map(|(_, v)| v.trace.iter().cloned())
                        .collect(),
                    true,
                )
            } else {
                let value = match &pipeline {
                    Some(v) => v.value.clone(),
                    None if name == "[TITLE]" && self.undefined(&f, e) => {
                        let string = self.ty(TypeDef::String);
                        let optional = self.optional(string);
                        self.expected(&mut f, e, optional)?
                    }
                    None => self.expr(&mut f, caller.unwrap_or(e))?,
                };
                // A record window orders the exported columns themselves.
                // Keep their numeric positions in the source record layout.
                if window.is_some()
                    && self.names.contains_key(&value.ty)
                    && let TypeDef::Record { fields: columns } =
                        self.plan.types[value.ty.0 as usize].clone()
                {
                    let trace = value.trace.clone();
                    for (index, column) in columns {
                        let field = FieldId(index);
                        let ty = self.read_type(&column);
                        let name = &self.names[&value.ty][index as usize];
                        fields.insert(
                            ExportFieldId(index),
                            ExportField {
                                name: export(name),
                                field,
                                ty: self.projection_field(ty, false),
                            },
                        );
                        projection.values.push((field, f.column(&value, index, ty)));
                    }
                    (trace, false)
                } else if let Some(row_type) =
                    pipeline.as_ref().and_then(|pipe| pipe.collection_type)
                {
                    let (relation, row) = self.resolve_row(&mut f, value)?;
                    collection_type = Some(row_type);
                    let names = self.lock.fields[&relation.0].active.clone();
                    for (name, number) in names {
                        let field = FieldId(number);
                        let ty = self.plan.relations[&relation].fields[&field].ty.clone();
                        let read = self.read_type(&ty);
                        let column = f.push(
                            read,
                            Operation::RowGet { row: row.id, field },
                            row.trace.clone(),
                        );
                        fields.insert(
                            ExportFieldId(number),
                            ExportField {
                                name: export(&name),
                                field,
                                ty,
                            },
                        );
                        projection.values.push((field, column));
                    }
                    (row.trace, false)
                } else {
                    let field = FieldId(id);
                    fields.insert(
                        ExportFieldId(id),
                        ExportField {
                            name: export(&name),
                            field,
                            ty: self.projection_field(value.ty, false),
                        },
                    );
                    let trace = value.trace.clone();
                    projection.values.push((field, value));
                    (trace, false)
                }
            };
            self.export_changes(&f, start, file, &name, e, &exports)?;
            let mut ceiling = vec![];
            if let Some(field) = declared.get(&name) {
                for role in ["Confidential", "MaxConfidentiality"] {
                    let path = schema::output_path(Some(&self.lock), &path, role);
                    ceiling.extend(self.policy(&path, field, role)?)
                }
                if field.attributes.iter().any(|(role, _)| {
                    !schema::write_attribute(role)
                        && !matches!(
                            role.as_str(),
                            "Confidential"
                                | "Default"
                                | "PerSpace"
                                | "PerUser"
                                | "PerSession"
                                | "Presence"
                        )
                }) {
                    return Err(self.graph.error(
                        file,
                        e.span(),
                        "PLAN-50",
                        "use Confidential for an output label",
                    ));
                }
            }
            let label = ceiling
                .first()
                .map(|&policy| LabelExpr::Declared { policy })
                .unwrap_or(LabelExpr::Dynamic);
            if !ceiling.is_empty() {
                inputs.insert(ViewInput::PolicyPosition);
            }
            let exports = fields;
            let mut fields = Map::new();
            let mut entries = vec![];
            let output = projection.values.first().map(|(_, v)| (v.id, e));
            for (id, v) in projection.values {
                if fields
                    .insert(
                        id,
                        self.projection_field(v.ty, projection.deferred.contains_key(&id)),
                    )
                    .is_some()
                {
                    return Err(f.fail("duplicate projection field"));
                }
                entries.push(RecordEntry {
                    field: id.0,
                    value: v.id,
                });
            }
            let row_type = collection_type.unwrap_or_else(|| {
                self.ty(TypeDef::Row {
                    fields: fields.clone(),
                })
            });
            self.resolve_captures(file, view, row_type, projection.deferred)?;
            let row = f.push(
                row_type,
                Operation::RecordNew { fields: entries },
                Trace::new(),
            );
            let (result, returned) = if mapped {
                (row_type, row.id)
            } else {
                let result = self.ty(TypeDef::Array { element: row_type });
                let array = f.push(
                    result,
                    Operation::ArrayNew {
                        elements: vec![row.id],
                    },
                    Trace::new(),
                );
                (result, array.id)
            };
            f.block.exit = Exit::Return {
                value: Some(returned),
            };
            let mut nodes = vec![];
            let mut sources = vec![];
            let mut guards = vec![];
            let live = if let Some(v) = pipeline {
                guards = v.guards;
                inputs.retain(|i| matches!(i, ViewInput::PolicyPosition));
                inputs.extend(v.inputs);
                let declared =
                    caller_slot.and_then(|slot| parameters.get(slot.0 as usize).cloned());
                parameters = v.parameters;
                if let Some(caller) = declared
                    && !parameters
                        .iter()
                        .any(|p| p.source == ParameterSource::Caller)
                {
                    parameters.push(caller);
                }
                nodes = v.nodes;
                sources.push(v.edge);
                Map::new()
            } else {
                compact_with_caller(
                    &self.plan.functions,
                    &mut f.block,
                    &mut inputs,
                    &mut parameters,
                    caller_slot,
                )?
            };
            self.compute_first(&mut f, &public)?;
            // A response projection also depends on its request and the
            // stored row selected by the request key.
            for rule in self.plan.rules.values() {
                if let Some(site) = self.plan.views.values().find(|v| v.query == rule.query)
                    && site
                        .inputs
                        .difference(&self.plan.queries[&rule.query].inputs)
                        .any(|v| matches!(v, ViewInput::Binding { .. }) && inputs.contains(v))
                {
                    inputs.extend(site.inputs.iter().cloned());
                }
            }
            let indexed = !sources.is_empty();
            let mut site = f.site();
            site.instruction -= if mapped { 1 } else { 2 };
            self.sinks.push(Sink {
                write: false,
                membership: false,
                observes_replaced: false,
                direct: None,
                destination: Trace::new(),
                site,
                at: self.graph.error(file, e.span(), "D18", "output"),
                name: format!("output {name}"),
                value,
                branch: f.branch.clone(),
                earlier: f.earlier.clone(),
                ceiling,
                writers: None,
                dynamic,
            });
            let mut bound = vec![];
            parameters.retain(|p| {
                if p.source == ParameterSource::Caller
                    && let Some(&source) = handles.iter().find_map(|(id, source)| {
                        (live.get(&ValueId(id.0)) == Some(&ValueId(p.id.0))).then_some(source)
                    })
                {
                    bound.push(source);
                    false
                } else {
                    true
                }
            });
            self.wishes_guarded(&base, &parameters, &guard_slots, &live, &guards)?;
            let prefix = bound.len();
            let scans = self.scan_collections(
                query,
                &collections,
                &mut parameters,
                &mut nodes,
                &mut sources,
            );
            for (i, (sub_plan, ty)) in bound.into_iter().enumerate() {
                let owner = RelationId(self.lock.relations.active[&format!("{root}/PerSpace")]);
                let row_type = self.plan.relations[&owner].row_type;
                inputs.insert(ViewInput::Relation { relation: owner });
                let node = NodeId(nodes.len() as u32);
                let scan = QueryNode {
                    row_type,
                    operator: Operator::Scan { relation: owner },
                };
                let from = QueryEdge { node, row_type };
                let source = QueryId(sub_plan.0);
                self.plan.queries.insert(
                    source,
                    QueryDef {
                        parameters: parameters.clone(),
                        nodes: vec![scan.clone()],
                        output: QueryEdge {
                            node: NodeId(0),
                            row_type,
                        },
                        inputs: inputs.clone(),
                        viewer_dependent: inputs.contains(&ViewInput::Viewer),
                        identity: ElementIdentity::Input { from: NodeId(0) },
                        row_set_mode: RowSetMode::Strict,
                        evaluation: Evaluation::Recompute,
                        guards: vec![],
                    },
                );
                nodes.push(scan);
                let node = NodeId(nodes.len() as u32);
                nodes.push(QueryNode {
                    row_type: ty,
                    operator: Operator::PerRow { from, sub_plan },
                });
                sources.insert(i, QueryEdge { node, row_type: ty });
            }
            if prefix == 0 && !indexed && template.is_none() && !f.has_writes() {
                self.select_sources(
                    &base,
                    output,
                    &live,
                    &mut f.block,
                    (&mut nodes, &mut sources, query),
                )?;
            }
            let function = self.finish(f, result, false)?;
            self.count_reads(function, &mut inputs);
            self.count_scans(file, body.body.span, &scans, &mut inputs);

            let site = self
                .lock
                .site_id(&format!("{path}/apply"))
                .map_err(|_| Error::error(file, "PLAN-12", "missing projection site"))?;
            let operator = if mapped {
                Operator::Map {
                    from: sources.remove(0),
                    function,
                    sub_key: None,
                }
            } else if indexed {
                Operator::Apply { sources, function }
            } else {
                let arguments;
                (arguments, guards) =
                    query_arguments(&parameters, &guard_slots, &live, function, &mut inputs);
                Operator::ApplyWithArguments {
                    sources,
                    arguments,
                    function,
                    site,
                }
            };
            let projection_node = NodeId(nodes.len() as u32);
            nodes.push(QueryNode { row_type, operator });
            let mut node = projection_node;
            if let Some(spec) = window {
                let from = QueryEdge { node, row_type };
                node = NodeId(nodes.len() as u32);
                nodes.push(QueryNode {
                    row_type,
                    operator: Operator::Window { from, spec },
                });
            }
            let derived = if prefix == 0 && !indexed && scans.is_empty() {
                self.plan.functions[function.0 as usize]
                    .result_label
                    .clone()
            } else {
                LabelExpr::Dynamic
            };
            for index in projection_node.0..=node.0 {
                let node = NodeId(index);
                for &field in fields.keys() {
                    self.plan.labels.insert(
                        LabelTarget::OperatorColumn { query, node, field },
                        derived.clone(),
                    );
                }
                self.plan.labels.insert(
                    LabelTarget::ElementOrder { query, node },
                    LabelExpr::Dynamic,
                );
                self.plan.labels.insert(
                    LabelTarget::ElementExistence { query, node },
                    LabelExpr::Dynamic,
                );
            }
            let identity = nodes
                .iter()
                .enumerate()
                .rev()
                .find_map(|(i, node)| match node.operator {
                    Operator::FirstRows { key, site, .. } => {
                        Some(ElementIdentity::Distinct { key, site })
                    }
                    Operator::Union { .. } => Some(ElementIdentity::Input {
                        from: NodeId(i as u32),
                    }),
                    _ => None,
                })
                .unwrap_or(ElementIdentity::Input { from: NodeId(0) });
            self.plan.queries.insert(
                query,
                QueryDef {
                    parameters: parameters.clone(),
                    nodes,
                    output: QueryEdge { node, row_type },
                    viewer_dependent: inputs.contains(&ViewInput::Viewer),
                    inputs: inputs.clone(),
                    identity: if mapped && !untraced {
                        identity
                    } else {
                        ElementIdentity::Untraced
                    },
                    row_set_mode: RowSetMode::Strict,
                    evaluation: Evaluation::Recompute,
                    guards,
                },
            );
            let nodes = &self.plan.queries[&query].nodes;
            let filters = nodes
                .iter()
                .any(|node| matches!(node.operator, Operator::Project { filter: true, .. }));
            let scans = piped
                && nodes.iter().all(|node| {
                    matches!(
                        node.operator,
                        Operator::Scan { .. }
                            | Operator::Project { .. }
                            | Operator::Map { .. }
                            | Operator::Sort { .. }
                    )
                });
            if (filters || scans)
                && commonfabric_core_verify::row_lookup(&self.plan, query)
                    .and_then(|read| read.declares_read(&self.plan, query))
                    .is_none()
            {
                let message = if filters {
                    "The filter scans the collection."
                } else {
                    "The query scans the collection."
                };
                self.notice(file, e.span(), "VIEW-11", message);
            }
            self.plan.views.insert(
                view,
                ViewDef {
                    query,
                    row_type,
                    demand: Demand::Maintained,
                    inputs: inputs.clone(),
                    kept: None,
                    template,
                    label: label.clone(),
                },
            );
            if forwarding {
                self.plan.interface.delegate_mount = Some(view);
                continue;
            }
            if let Some(target) = target {
                self.plan.interface.presentations.insert(view, target);
                continue;
            }
            let def = &self.plan.queries[&query];
            if !def.presence_fields(&self.plan).is_empty() {
                if template.is_some() {
                    // Room projections belong only to the live view.
                    continue;
                }
                return Err(self.graph.error(
                    file,
                    e.span(),
                    "LANG-132",
                    format!("Output `{name}` reads presence. Use `present()` in the UI and remove this export."),
                ));
            }
            if template.is_some() {
                self.plan.interface.queries.insert(
                    ExportQueryId(view.0),
                    ExportQuery {
                        name: export(&name),
                        query,
                        parameters: def.parameters.clone(),
                        row_type,
                        work: work(
                            def.inputs
                                .iter()
                                .filter_map(|i| {
                                    if let ViewInput::Relation { relation } = i {
                                        Some(*relation)
                                    } else {
                                        None
                                    }
                                })
                                .collect(),
                        ),
                    },
                );
            } else {
                if mapped {
                    self.plan.interface.sequences.insert(view);
                }
                self.plan.interface.outputs.insert(
                    view,
                    ExportOutput {
                        name: export(&name),
                        row_type,
                        fields: exports,
                        label,
                    },
                );
            }
        }
        if first {
            if !base.block.instructions.is_empty() {
                return Err(base.fail("return the derived value in the pattern output"));
            }
            self.plan.functions.pop();
        }
        let lists = (body.body.span, &collections);
        self.serve_silent_issues(&base, lists, &parameters, &inputs, &guard_slots)
    }
}

/// Traces a projection's returned row and local mutations backwards so an
/// unrelated column cannot introduce a binding or a label.
pub(super) fn compact(
    functions: &[Function],
    block: &mut Block,
    inputs: &mut Set<ViewInput>,
    parameters: &mut Vec<Parameter>,
) -> Result<Map<ValueId, ValueId>> {
    compact_with_caller(functions, block, inputs, parameters, None)
}

// The provider's public signature includes an unused caller argument.
// Other exports in the same frame still discard that parameter.
fn compact_with_caller(
    functions: &[Function],
    block: &mut Block,
    inputs: &mut Set<ViewInput>,
    parameters: &mut Vec<Parameter>,
    keep: Option<ValueId>,
) -> Result<Map<ValueId, ValueId>> {
    let ids = compact_block(functions, block, keep)?;
    parameters.retain_mut(|p| {
        if let Some(new) = ids.get(&ValueId(p.id.0)) {
            p.id = ParameterId(new.0);
            true
        } else {
            match p.source {
                ParameterSource::Input { input } => inputs.remove(&ViewInput::Binding { input }),
                ParameterSource::Viewer => inputs.remove(&ViewInput::Viewer),
                ParameterSource::CurrentDate => inputs.remove(&ViewInput::CurrentDate),
                ParameterSource::TimeBucket { seconds } => {
                    inputs.remove(&ViewInput::TimeBucket { seconds })
                }
                _ => false,
            };
            false
        }
    });
    Ok(ids)
}

/// The arguments of a query's function, and the inputs among them whose
/// refusal the function handles. `live` maps the slots that compaction kept.
pub(super) fn query_arguments(
    parameters: &[Parameter],
    guard_slots: &Map<InputId, ValueId>,
    live: &Map<ValueId, ValueId>,
    function: FunctionId,
    inputs: &mut Set<ViewInput>,
) -> (Vec<QueryArgument>, Vec<GuardedInput>) {
    let mut guards = vec![];
    let arguments = parameters
        .iter()
        .map(|p| {
            if let ParameterSource::Input { input } = p.source {
                // Compaction removes an input with each parameter that it
                // removes, also when another parameter still reads it.
                inputs.insert(ViewInput::Binding { input });
                if let Some(slot) = guard_slots.get(&input).and_then(|id| live.get(id)) {
                    guards.push(GuardedInput {
                        parameter: p.id,
                        path: vec![],
                        consumer: function,
                    });
                    return QueryArgument::GuardedParameter {
                        id: p.id,
                        path: vec![],
                        available: slot.0 == p.id.0,
                    };
                }
            }
            QueryArgument::Parameter { id: p.id }
        })
        .collect();
    (arguments, guards)
}

fn collection_target(op: &Operation) -> Option<ValueId> {
    use Operation::*;
    match op {
        ArrayPush { array, .. }
        | ArraySet { array, .. }
        | ArrayPop { array }
        | ArrayShift { array }
        | ArraySplice { array, .. }
        | ArrayReverse { array }
        | ArrayFill { array, .. }
        | ArraySort { array, .. } => Some(*array),
        MapSet { map, .. } | MapDelete { map, .. } | MapClear { map } => Some(*map),
        SetAdd { set, .. } | SetDelete { set, .. } | SetClear { set } => Some(*set),
        _ => None,
    }
}

// The loop guard leaves with the current accumulator, even for empty input.
fn loop_result(body: &Block) -> Option<&ValueId> {
    body.instructions.iter().find_map(|i| {
        if let Operation::If { yes, .. } = &i.operation
            && let Exit::Branch { target } = &yes.body.exit
            && target.kind == BranchKind::Leave
            && let [result] = target.arguments.as_slice()
        {
            return yes.arguments.get(result.0 as usize);
        }
        None
    })
}

/// A collection is private when all its aliases are confined to the
/// computation being discarded. Elements of a fresh array can still be shared.
struct ProjectionEffects<'a> {
    functions: &'a [Function],
    visiting: Set<FunctionId>,
    check_writes: bool,
    check_faults: bool,
}

impl<'a> ProjectionEffects<'a> {
    fn new(functions: &'a [Function]) -> Self {
        Self {
            functions,
            visiting: Set::new(),
            check_writes: true,
            check_faults: true,
        }
    }

    /// Reports only writes, for a computation that still runs elsewhere.
    fn writes(functions: &'a [Function]) -> Self {
        Self {
            check_faults: false,
            ..Self::new(functions)
        }
    }

    /// Replacing a whole frame can discard its private collections. The
    /// allocation analysis checks their writes against each replayed source.
    fn can_replace_frame(mut self, frame: &Frame) -> bool {
        self.check_writes = false;
        frame.last_unknown_write == 0 && self.block(&frame.block, Set::new()).is_continue()
    }

    fn call_has_effects(&mut self, function: FunctionId, private: Set<ValueId>) -> bool {
        if !self.visiting.insert(function) {
            return true;
        }
        let body = &self.functions[function.0 as usize].body;
        let observable = self.block(body, private).is_break();
        self.visiting.remove(&function);
        observable
    }

    /// Stop at a fault or a write through a shared alias. Otherwise report
    /// whether every path yields a private collection.
    fn block(
        &mut self,
        block: &Block,
        mut private: Set<ValueId>,
    ) -> std::ops::ControlFlow<(), bool> {
        if self.check_faults && matches!(block.exit, Exit::Fault { .. }) {
            return std::ops::ControlFlow::Break(());
        }
        let mut next = block.parameters.len() as u32;
        for ins in &block.instructions {
            let local = self.operation(&ins.operation, &|id| private.contains(id))?;
            if ins.result.is_some() {
                if local {
                    private.insert(ValueId(next));
                }
                next += 1;
            }
        }
        std::ops::ControlFlow::Continue(
            matches!(&block.exit, Exit::Yield { value: Some(id) } if private.contains(id)),
        )
    }

    fn operation(
        &mut self,
        op: &Operation,
        private: &dyn Fn(&ValueId) -> bool,
    ) -> std::ops::ControlFlow<(), bool> {
        use Operation::*;
        use std::ops::ControlFlow::{Break, Continue};
        let forwarded = |args: &[ValueId]| {
            args.iter()
                .enumerate()
                .filter(|(_, arg)| private(arg))
                .map(|(i, _)| ValueId(i as u32))
                .collect::<Set<_>>()
        };
        let mut effect = |arm: &Arm| self.block(&arm.body, forwarded(&arm.arguments));
        let local = match op {
            Block { arm } => effect(arm)?,
            // Visit both arms for effects even when the first yields a captured value.
            If { yes, no, .. } => effect(yes)? & effect(no)?,
            Switch { arms, default, .. } => {
                let mut all_private = true;
                for arm in arms.values().chain(default.as_deref()) {
                    all_private &= effect(arm)?;
                }
                all_private
            }
            Loop { initial, body } => {
                let mut locals = forwarded(initial);
                // A reducer can replace its accumulator with a captured value.
                if let Exit::Branch { target } = &body.exit {
                    locals.retain(|id| target.arguments.get(id.0 as usize) == Some(id));
                }
                let private_result = loop_result(body).is_some_and(|id| locals.contains(id));
                self.block(body, locals)?;
                private_result
            }
            Call {
                function,
                arguments,
            } => {
                if self.call_has_effects(*function, forwarded(arguments)) {
                    return Break(());
                }
                false
            }
            // The sort receiver is a shallow copy. Both comparator parameters
            // can refer to collections that predate the copy.
            ArraySort { compare, .. } if self.call_has_effects(*compare, Set::new()) => {
                return Break(());
            }
            op if self.check_writes && collection_target(op).is_some_and(|id| !private(&id)) => {
                return Break(());
            }
            op => {
                function::allocates_collection(op)
                    || matches!(
                        op,
                        MapSet { .. } | SetAdd { .. } | ArrayReverse { .. } | ArraySort { .. }
                    )
            }
        };
        Continue(local)
    }
}

// A failed optional unwrap is part of its value expression. Keep a
// statement guard, but a dead map's value need not be computed per row.
fn needs_iteration(block: &Block) -> bool {
    if matches!(block.exit, Exit::Return { .. } | Exit::Fault { .. })
        || block.exit == Exit::InvalidValue && block.result.is_none()
    {
        return true;
    }
    block.instructions.iter().any(|i| match &i.operation {
        Operation::LocalSet { .. } | Operation::Switch { .. } | Operation::Loop { .. } => true,
        Operation::If { yes, no, .. } => needs_iteration(&yes.body) || needs_iteration(&no.body),
        Operation::Block { arm } => needs_iteration(&arm.body),
        _ => false,
    })
}

/// Whether a loop starts each pass with the arguments of the pass before. No
/// argument bounds the passes of such a loop, so it can run until the fuel ends.
fn repeats(body: &Block) -> bool {
    matches!(&body.exit, Exit::Branch { target }
        if target.kind == BranchKind::Continue
            && target.arguments.iter().zip(0..).all(|(arg, i)| arg.0 == i))
}

fn compact_block(
    functions: &[Function],
    block: &mut Block,
    keep: impl IntoIterator<Item = ValueId>,
) -> Result<Map<ValueId, ValueId>> {
    let mode = Compaction::Projection {
        functions,
        callback: None,
    };
    compact_slots(mode, block, Set::from_iter(keep))
}

/// Also moves the position where the callback begins in the outer block.
fn compact_callback(
    functions: &[Function],
    block: &mut Block,
    item: ValueId,
    callback: usize,
) -> Result<(Map<ValueId, ValueId>, usize)> {
    let position = std::cell::Cell::new(callback);
    let mode = Compaction::Projection {
        functions,
        callback: Some(&position),
    };
    let ids = compact_slots(mode, block, Set::from([item]))?;
    Ok((ids, position.get()))
}

/// Keeps every instruction and its site in a handler or helper. A read
/// contributes to admission even if its result is discarded.
pub(super) fn compact_arguments(
    block: &mut Block,
    mut unused: Set<ValueId>,
) -> Result<Option<Map<ValueId, ValueId>>> {
    state_uses(block, &mut unused)?;
    if unused.is_empty() {
        return Ok(None);
    }
    compact_slots(Compaction::Arguments(&unused), block, Set::new()).map(Some)
}

/// Gives each arm and loop of a pure helper only the values that it uses. The
/// lowering forwards the whole frame, and each value costs a copy and a join of
/// its label whenever the arm runs.
pub(super) fn compact_frames(block: &mut Block) -> Result<()> {
    let parameters = (0..block.parameters.len() as u32).map(ValueId).collect();
    compact_slots(Compaction::Frames, block, parameters).map(drop)
}

// Handler arms and loops forward the frame in slot order. A loop can add
// slots after it, such as the accumulator of `reduce`. A parameter used
// anywhere keeps its transfers on every path, including their labels.
fn state_uses(block: &mut Block, unused: &mut Set<ValueId>) -> Result<()> {
    if unused.is_empty() {
        return Ok(());
    }
    match &block.exit {
        Exit::Return { value } | Exit::Yield { value } => {
            if let Some(id) = value {
                unused.remove(id);
            }
        }
        Exit::Fault { reason } => {
            unused.remove(reason);
        }
        Exit::Branch { target } => {
            for (i, arg) in target.arguments.iter().enumerate() {
                if target.kind != BranchKind::Continue || arg.0 != i as u32 {
                    unused.remove(arg);
                    if target.kind == BranchKind::Continue {
                        unused.remove(&ValueId(i as u32));
                    }
                }
            }
        }
        Exit::InvalidValue => {}
        Exit::BranchIf { .. } => unused.clear(),
    }
    for ins in &mut block.instructions {
        if unused.is_empty() {
            break;
        }
        match &mut ins.operation {
            Operation::If { condition: id, .. } | Operation::Switch { value: id, .. } => {
                unused.remove(id);
            }
            Operation::Block { .. } | Operation::Loop { .. } => {}
            // The operand names a function parameter, even from a nested block.
            Operation::ReasonOf { .. } => unused.clear(),
            op => block_operands(op, false, |id| {
                unused.remove(id);
            })?,
        }
        visit_frames(&mut ins.operation, |args, body| {
            unused.retain(|id| args.get(id.0 as usize) == Some(id));
            for (i, arg) in args.iter().enumerate() {
                if arg.0 as usize != i {
                    unused.remove(arg);
                }
            }
            state_uses(body, unused)
        })?;
    }
    Ok(())
}

fn visit_frames(
    op: &mut Operation,
    mut visit: impl FnMut(&mut Vec<ValueId>, &mut Block) -> Result<()>,
) -> Result<()> {
    let mut arm = |a: &mut Arm| visit(&mut a.arguments, &mut a.body);
    match op {
        Operation::Block { arm: a } => arm(a)?,
        Operation::If { yes, no, .. } => {
            arm(yes)?;
            arm(no)?;
        }
        Operation::Switch { arms, default, .. } => {
            for a in arms.values_mut().chain(default.as_deref_mut()) {
                arm(a)?;
            }
        }
        Operation::Loop { initial, body } => visit(initial, body)?,
        _ => {}
    }
    Ok(())
}

#[derive(Clone, Copy)]
enum Compaction<'a> {
    Projection {
        functions: &'a [Function],
        callback: Option<&'a std::cell::Cell<usize>>,
    },
    Arguments(&'a Set<ValueId>),
    /// Keeps every instruction and every parameter of the function.
    Frames,
}

/// Compacts forwarded arguments along with the receiving block. Unchanged
/// loop arguments on the back edge alone do not keep a parameter alive.
fn compact_slots(
    mode: Compaction,
    block: &mut Block,
    mut live: Set<ValueId>,
) -> Result<Map<ValueId, ValueId>> {
    match &block.exit {
        Exit::Return { value } | Exit::Yield { value } => live.extend(value),
        Exit::InvalidValue => {}
        Exit::Fault { reason } => {
            live.insert(*reason);
        }
        Exit::Branch { target } => {
            for (i, &arg) in target.arguments.iter().enumerate() {
                if target.kind != BranchKind::Continue || i as u32 != arg.0 {
                    live.insert(arg);
                }
            }
        }
        Exit::BranchIf { .. } => {
            return Err(Error::error(
                "",
                "PLAN-61",
                "unsupported conditional branch exit",
            ));
        }
    }
    let inner = match mode {
        Compaction::Projection { functions, .. } => Compaction::Projection {
            functions,
            callback: None,
        },
        mode => mode,
    };
    for ins in &mut block.instructions {
        // An arm or loop initially forwards every slot. Prune those
        // arguments before counting uses so unused forwarding does not
        // make a fresh accumulator look shared.
        visit_frames(&mut ins.operation, |args, body| {
            let ids = compact_slots(inner, body, Set::new())?;
            prune(args, &ids);
            Ok(())
        })?;
    }
    match mode {
        Compaction::Projection {
            functions,
            callback,
        } => {
            let kept = retain_projection(functions, block, &mut live)?;
            if let Some(callback) = callback {
                let before = &kept[..callback.get()];
                callback.set(before.iter().filter(|kept| **kept).count());
            }
        }
        Compaction::Frames => {
            let mut next = block.parameters.len() as u32;
            for ins in &mut block.instructions {
                block_operands(&mut ins.operation, false, |id| {
                    live.insert(*id);
                })?;
                if ins.result.is_some() {
                    live.insert(ValueId(next));
                    next += 1;
                }
            }
        }
        Compaction::Arguments(unused) => {
            let results = block
                .instructions
                .iter()
                .filter(|ins| ins.result.is_some())
                .count();
            let slots = block.parameters.len() + results;
            live.extend(
                (0..slots as u32)
                    .map(ValueId)
                    .filter(|id| !unused.contains(id)),
            );
        }
    }
    let ids = live
        .into_iter()
        .enumerate()
        .map(|(i, v)| (v, ValueId(i as u32)))
        .collect::<Map<_, _>>();
    prune(&mut block.parameters, &ids);
    let rename = |v: &mut ValueId| *v = ids[v];
    for ins in &mut block.instructions {
        block_operands(
            &mut ins.operation,
            matches!(mode, Compaction::Projection { .. }),
            rename,
        )?
    }
    match &mut block.exit {
        Exit::Return { value } | Exit::Yield { value } => value.iter_mut().for_each(rename),
        Exit::InvalidValue => {}
        Exit::Fault { reason } => rename(reason),
        Exit::Branch { target } => {
            if target.kind == BranchKind::Continue {
                prune(&mut target.arguments, &ids)
            }
            target.arguments.iter_mut().for_each(rename)
        }
        Exit::BranchIf { .. } => unreachable!(),
    }
    Ok(ids)
}

/// Reports which instructions remain.
fn retain_projection(
    functions: &[Function],
    block: &mut Block,
    live: &mut Set<ValueId>,
) -> Result<Vec<bool>> {
    // A dead slot can alias a live collection. A fresh allocation is
    // private at its first use if no later operation reads it. An earlier
    // use could have stored it in a record or another collection.
    let mut first_use = Map::new();
    let mut next = block.parameters.len() as u32;
    for (index, ins) in block.instructions.iter_mut().enumerate() {
        operands(&mut ins.operation, |arg| {
            if let Some(first) = first_use.get_mut(arg) {
                *first = index.min(*first);
            }
        })?;
        if ins.result.is_some() {
            if function::allocates_collection(&ins.operation) {
                first_use.insert(ValueId(next), usize::MAX);
            }
            next += 1;
        }
    }
    let mut effects = ProjectionEffects::new(functions);
    let mut retained = vec![];
    for (index, ins) in block.instructions.iter_mut().enumerate().rev() {
        if ins.result.is_some() {
            next -= 1
        }
        // Projection sorts always reorder a copy, including the array of
        // wrapped row handles built by a mapping loop.
        let private = |id: &ValueId| {
            !live.contains(id)
                && (first_use.get(id) == Some(&index)
                    || matches!(&ins.operation, Operation::ArraySort { array, .. } if array == id))
        };
        let used = match &ins.operation {
            Operation::Loop { body, .. } if ins.result.is_none() => {
                needs_iteration(body) || repeats(body)
            }
            Operation::Call { .. } if ins.result.is_none() => false,
            _ => ins.result.is_none() || live.contains(&ValueId(next)),
        } || effects.operation(&ins.operation, &private).is_break();
        retained.push(used);
        if !used {
            continue;
        }
        if ins.result.is_some() {
            live.insert(ValueId(next));
        }
        operands(&mut ins.operation, |v| {
            live.insert(*v);
        })?;
    }
    retained.reverse();
    let mut kept = retained.iter();
    block.instructions.retain(|_| *kept.next().unwrap());
    Ok(retained)
}

pub(super) fn compact_helper(
    functions: &[Function],
    block: &mut Block,
    arguments: &mut Vec<ValueId>,
) -> Result<()> {
    let ids = compact_block(functions, block, None)?;
    prune(arguments, &ids);
    Ok(())
}

pub(super) fn prune<T>(slots: &mut Vec<T>, ids: &Map<ValueId, ValueId>) {
    let mut index = 0;
    slots.retain(|_| {
        index += 1;
        ids.contains_key(&ValueId(index - 1))
    })
}

fn operands(op: &mut Operation, visit: impl FnMut(&mut ValueId)) -> Result<()> {
    block_operands(op, true, visit)
}

fn block_operands(
    op: &mut Operation,
    projection: bool,
    visit: impl FnMut(&mut ValueId),
) -> Result<()> {
    use Operation::*;
    if projection
        && !matches!(
            op,
            RowSeek { .. }
                | Constant { .. }
                | RowScan { .. }
                | OptionalNone
                | Null
                | LocalGet { .. }
                | Block { .. }
                | If { .. }
                | Switch { .. }
                | Loop { .. }
                | RequireIntegrity { .. }
                | NumberArithmetic { .. }
                | NumberCompare { .. }
                | IntCompare { .. }
                | IntArithmetic { .. }
                | EnumEq { .. }
                | BoolEq { .. }
                | BlobEq { .. }
                | RefEq { .. }
                | ArrayPush { .. }
                | ArrayGet { .. }
                | MapGet { .. }
                | MapHas { .. }
                | MapDelete { .. }
                | SetDelete { .. }
                | SetHas { .. }
                | SetAdd { .. }
                | SearchRanks { .. }
                | LabelMeets { .. }
                | FieldGet { .. }
                | ToVector { .. }
                | ContextNumber { .. }
                | ReasonIs { .. }
                | OptionalIsSome { .. }
                | OptionalSome { .. }
                | OptionalGet { .. }
                | Not { .. }
                | BlobType { .. }
                | BlobSize { .. }
                | NumberNegate { .. }
                | ArrayLen { .. }
                | Convert { .. }
                | RowProbe { .. }
                | RowResolve { .. }
                | RowGet { .. }
                | RecordGet { .. }
                | SetValues { .. }
                | MapEntries { .. }
                | SetSize { .. }
                | SetClear { .. }
                | MapClear { .. }
                | ArrayPop { .. }
                | ArrayShift { .. }
                | Embedding { .. }
                | LocalSet { .. }
                | UnionGet { .. }
                | UnionNew { .. }
                | ArrayReverse { .. }
                | Request { .. }
                | Issue { .. }
                | MyRole { .. }
                | PrincipalOf { .. }
                | ArrayNew { .. }
                | ArrayConcat { .. }
                | Library { .. }
                | Query { .. }
                | Call { .. }
                | SetNew { .. }
                | RecordNew { .. }
                | ArraySort { .. }
                | ArraySet { .. }
                | ArraySplice { .. }
                | ArrayFill { .. }
                | ArraySlice { .. }
                | MapNew { .. }
                | MapSet { .. }
        )
    {
        return Err(Error::error(
            "",
            "PLAN-61",
            "unsupported projection operation",
        ));
    }
    op.visit_operands(visit);
    Ok(())
}

/// Reads a literal attribute of a drawing. The template holds a number as text.
fn drawn(e: &Expression<'_>) -> Option<(TypeDef, Literal)> {
    let value = match (e.get_inner_expression(), scalar(e)) {
        (Expression::StringLiteral(s), _) => crate::frontend::literal(s),
        (Expression::TemplateLiteral(t), _) if t.expressions.is_empty() => {
            crate::frontend::template(t.quasis.first()?)?
        }
        (_, Some((_, Literal::Number { value }))) => {
            to_decimal(f64::from_bits(value.bits()), &mut Fuel::new(1000)).ok()?
        }
        (_, literal) => return literal,
    };
    Some((TypeDef::String, Literal::String { value }))
}

/// Reads a number or a boolean written directly as a component property.
fn scalar(e: &Expression<'_>) -> Option<(TypeDef, Literal)> {
    let number = |value| {
        let value = Number::new(value);
        Some((TypeDef::Number, Literal::Number { value }))
    };
    match e.get_inner_expression() {
        Expression::NumericLiteral(n) => number(n.value),
        Expression::UnaryExpression(u) if u.operator.as_str() == "-" => {
            match u.argument.get_inner_expression() {
                Expression::NumericLiteral(n) => number(-n.value),
                _ => None,
            }
        }
        Expression::BooleanLiteral(b) => Some((TypeDef::Bool, Literal::Bool { value: b.value })),
        _ => None,
    }
}
