//! Captures child inputs from a template's checked projection.

use super::*;
use commonfabric_core_ir::plan::Binding as Capture;

fn resolve_columns(bindings: &mut Map<InputId, Capture>, functions: &Map<FieldId, FunctionId>) {
    for binding in bindings.values_mut() {
        if let Capture::Column { field } = binding
            && let Some(&function) = functions.get(field)
        {
            *binding = Capture::Compute { function };
        }
    }
}

fn resolve_node(node: &mut TemplateNode, functions: &Map<FieldId, FunctionId>) {
    let children = match node {
        TemplateNode::Application { bindings, .. } => return resolve_columns(bindings, functions),
        TemplateNode::Element {
            events, children, ..
        }
        | TemplateNode::Component {
            events, children, ..
        } => {
            for argument in events.values_mut().flat_map(|e| e.arguments.values_mut()) {
                if let EventArgument::Column { field } = argument
                    && let Some(&function) = functions.get(field)
                {
                    *argument = EventArgument::Compute { function };
                }
            }
            children
        }
        TemplateNode::Fragment { children } => children,
        _ => return,
    };
    for child in children {
        resolve_node(child, functions);
    }
}

enum ArgumentValue<'a> {
    Expression(&'a Expression<'a>),
    String(&'a StringLiteral<'a>),
    True,
}

impl<'a> Lower<'a, '_> {
    /// Builds the capture functions once the projection has a row type.
    pub(super) fn resolve_captures(
        &mut self,
        file: &str,
        view: ViewId,
        row_type: TypeId,
        deferred: Map<FieldId, Deferred>,
    ) -> Result<()> {
        if deferred.is_empty() {
            return Ok(());
        }
        let mut functions = Map::new();
        for (field, capture) in deferred {
            let mut f = self.frame(file, true);
            let row = f.param(row_type);
            let read = Operation::RowGet { row: row.id, field };
            let value = match capture {
                Deferred::Present(ty) => {
                    // An inactive arm has no reference to pass. Unwrap
                    // only where the active binding uses it.
                    let column = f.push(self.optional(ty), read, Trace::new());
                    self.present(&mut f, column)?
                }
                Deferred::Concat { literal, prefix } => {
                    let ty = self.ty(TypeDef::String);
                    let text = f.push(ty, read, Trace::new());
                    let fixed = f.push(ty, Operation::Constant { constant: literal }, Trace::new());
                    let parts = if prefix {
                        vec![fixed, text]
                    } else {
                        vec![text, fixed]
                    };
                    self.library(&mut f, Op::StringConcat, TypeDef::String, parts)
                }
            };
            f.block.exit = Exit::Return {
                value: Some(value.id),
            };
            functions.insert(field, self.finish(f, value.ty, false)?);
        }
        for template in self.plan.templates.values_mut().filter(|t| t.view == view) {
            resolve_node(&mut template.root, &functions);
        }
        for sub in self.pending.values_mut() {
            if matches!(sub.mode,SubPlanMode::PerRow{query} if query.0==view.0) {
                resolve_columns(&mut sub.bindings, &functions);
            }
        }
        Ok(())
    }

    pub(super) fn child_element(
        &mut self,
        f: &mut Frame,
        p: &mut Projection,
        x: &'a JSXElement<'a>,
    ) -> Result<TemplateNode> {
        if !x.children.is_empty() {
            return Err(f.fail("pass child inputs as attributes"));
        }
        let open = &x.opening_element;
        let mut args = vec![];
        for attr in &open.attributes {
            let JSXAttributeItem::Attribute(a) = attr else {
                return Err(f.fail("name each child input"));
            };
            let JSXAttributeName::Identifier(id) = &a.name else {
                return Err(f.fail("use a named child input"));
            };
            let value = match &a.value {
                Some(JSXAttributeValue::ExpressionContainer(c)) => ArgumentValue::Expression(
                    c.expression
                        .as_expression()
                        .ok_or_else(|| f.fail("empty child input"))?,
                ),
                Some(JSXAttributeValue::StringLiteral(s)) => ArgumentValue::String(s),
                None => ArgumentValue::True,
                _ => return Err(f.fail("use a value for the child input")),
            };
            args.push((id.name.to_string(), value));
        }
        let position = (f.file.clone(), open.span.start);
        if let Some(path) = self.sites.get(&position).cloned()
            && let Some((key, member)) = self.graph.facts.slots.get(&position).cloned()
        {
            let binding = f
                .env
                .get(&key)
                .cloned()
                .ok_or_else(|| f.fail("expected a pattern reference path"))?;
            let value = match (binding, member) {
                (Binding::State, Some(name)) | (Binding::Field(name), None) => {
                    self.read(f, &name, open.span)?
                }
                (Binding::Local(v), Some(name)) if p.item => {
                    self.member(f, std::rc::Rc::unwrap_or_clone(v), &name, open.span)?
                }
                (Binding::Local(v), None) => std::rc::Rc::unwrap_or_clone(v),
                (Binding::Row(rel, row), Some(name)) | (Binding::Column(rel, row, name), None)
                    if p.item =>
                {
                    let field = FieldId(
                        *self.lock.fields[&rel.0]
                            .active
                            .get(&name)
                            .ok_or_else(|| f.fail("missing pattern field"))?,
                    );
                    let def = self.plan.relations[&rel].fields[&field].clone();
                    let ty = self.read_type(&def.ty);
                    f.push(
                        ty,
                        Operation::RowGet { row, field },
                        [self.influence(f, &name, open.span, def.floor, true)].into(),
                    )
                }
                _ => return Err(f.fail("expected a pattern reference path")),
            };
            return self.reference_site(f, p, &path, value, args);
        }
        self.application(f, p, open.span, args)
    }

    /// A call followed by the authoring module's UI key mounts the same
    /// application as a JSX element.
    pub(super) fn child_call(
        &mut self,
        f: &mut Frame,
        p: &mut Projection,
        m: &'a ComputedMemberExpression<'a>,
    ) -> Result<TemplateNode> {
        if !self.graph.author(&f.file, m.expression.span(), "UI") {
            return Err(f.fail("expected the UI key"));
        }
        let init = match m.object.get_inner_expression() {
            Expression::Identifier(id) => self
                .graph
                .symbol(&f.file, id)
                .and_then(|k| self.graph.initializer(&k)),
            expression => Some(expression),
        };
        let Some(Expression::CallExpression(c)) = init else {
            return Err(f.fail("expected a pattern call"));
        };
        let Some(Expression::ObjectExpression(o)) = c
            .arguments
            .first()
            .and_then(Argument::as_expression)
            .map(Expression::get_inner_expression)
        else {
            return Err(f.fail("supply child inputs as a record"));
        };
        let mut args = vec![];
        for prop in &o.properties {
            let ObjectPropertyKind::ObjectProperty(prop) = prop else {
                return Err(f.fail("name each child input"));
            };
            let name = prop
                .key
                .static_name()
                .filter(|_| !prop.computed)
                .ok_or_else(|| f.fail("expected a named child input"))?;
            args.push((name.into_owned(), ArgumentValue::Expression(&prop.value)));
        }
        self.application(f, p, c.span, args)
    }

    fn provider_call(&self, f: &Frame, e: &Expression) -> Option<&'a CallExpression<'a>> {
        let Expression::Identifier(id) = e.get_inner_expression() else {
            return None;
        };
        let Expression::CallExpression(c) =
            self.graph.initializer(&self.graph.symbol(&f.file, id)?)?
        else {
            return None;
        };
        self.instances
            .contains_key(&(f.file.clone(), c.span.start))
            .then_some(c)
    }

    // A provider has one instance per owning singleton. The consumer gets
    // the opaque handle and only the scalar projections in its contract.
    fn provider(
        &mut self,
        f: &mut Frame,
        c: &'a CallExpression<'a>,
        ty: TypeId,
    ) -> Result<(Value, Map<String, Value>)> {
        let start = c.span.start;
        let provider = self
            .applications
            .remove(&(f.file.clone(), start))
            .ok_or_else(|| f.fail("expected a named provider"))?;
        let key = &self.graph.facts.applications[&(f.file.clone(), start)];
        let Some(Expression::CallExpression(decl)) = self.graph.initializer(key) else {
            return Err(f.fail("expected a provider declaration"));
        };
        let (file, body) = self.graph.resolved_callback(&key.0, decl)?;
        let Some(Expression::ObjectExpression(record)) =
            body.returned().map(Expression::get_inner_expression)
        else {
            return Err(f.fail("expected provider outputs"));
        };
        let [Argument::ObjectExpression(args)] = c.arguments.as_slice() else {
            return Err(f.fail("name the provider inputs"));
        };
        let mut bindings = Map::new();
        let mut values = Map::new();
        let mut trace = Trace::new();
        for arg in &args.properties {
            let ObjectPropertyKind::ObjectProperty(arg) = arg else {
                return Err(f.fail("name each provider input"));
            };
            let name = arg
                .key
                .static_name()
                .ok_or_else(|| f.fail("expected a named provider input"))?
                .into_owned();
            let field = provider
                .inputs
                .get(&name)
                .ok_or_else(|| f.fail("unknown provider input"))?;
            let want = self.scalar(&field.ty)?;
            let value = self.expected(f, &arg.value, want)?;
            let binding = if let Some(Binding::Field(source)) = self.binding(f, &arg.value) {
                Capture::Input {
                    input: self.state[&source].input,
                }
            } else if let Some(Operation::Constant { constant }) = value
                .id
                .0
                .checked_sub(f.block.parameters.len() as u32)
                .and_then(|i| f.block.instructions.get(i as usize))
                .map(|i| &i.operation)
            {
                Capture::Constant {
                    constant: *constant,
                }
            } else {
                return Err(f.fail("use an input or constant for the provider"));
            };
            let input =
                InputId(self.lock.exports.active[&format!("input:{}.{}", provider.target, name)]);
            self.pass(f, input, &value)?;
            trace.extend(value.trace.clone());
            bindings.insert(input, binding);
            values.insert(name, value);
        }
        let TypeDef::Reference {
            kind: RefKind::Instance { interface },
        } = self.plan.types[ty.0 as usize]
        else {
            return Err(f.fail("expected an instance input"));
        };
        let array = self
            .instances
            .get(&(f.file.clone(), start))
            .ok_or_else(|| f.fail("missing provider instance"))?
            .clone();
        let index = self.literal(f, TypeDef::Int, Literal::Int { value: 0 });
        let handle = f.push(
            ty,
            Operation::ArrayGet {
                array: array.id,
                index: index.id,
                out_of_range: OutOfRange::Fault,
            },
            trace,
        );
        let sub_plan = SubPlanUseId(self.lock.derived_sites.active[&provider.site]);
        let site = self
            .lock
            .site_id(&provider.site)
            .map_err(|_| f.fail("missing provider site"))?;
        self.pending.insert(
            sub_plan,
            PendingUse {
                site,
                target: provider.target,
                mode: SubPlanMode::PerRow {
                    query: QueryId(sub_plan.0),
                },
                bindings,
                element: None,
                stored: vec![],
            },
        );
        // A defaulted Text has a string projection even when its provider
        // requires no arguments. The binding itself stays on the provider.
        for (name, field) in &provider.inputs {
            if field.ty == Ty::Text
                && !values.contains_key(name)
                && let Some(Ty::Literal(value)) = schema::attribute(field, "Default")
            {
                values.insert(
                    name.clone(),
                    self.literal(
                        f,
                        TypeDef::String,
                        Literal::String {
                            value: value.clone(),
                        },
                    ),
                );
            }
        }
        let fields = values
            .values()
            .enumerate()
            .map(|(i, v)| (i as u32, field_type(v.ty)))
            .collect();
        let input = self.record_type(values.keys().cloned().collect(), fields);
        self.separate(&f.file, values.values().map(|value| &value.trace))?;
        let value = self.value_record(f, input, &values.into_values().collect::<Vec<_>>());
        let old_file = std::mem::replace(&mut f.file, file);
        let env = std::mem::take(&mut f.env);
        if let Some(param) = body.params.items.first() {
            self.bind_value(f, &param.pattern, value)?;
        }
        for st in &body.body.statements[..body.body.statements.len() - 1] {
            if let Statement::VariableDeclaration(vars) = st
                && vars.kind == VariableDeclarationKind::Const
                && vars.declarations.iter().all(|d| {
                    d.init.as_ref().is_some_and(|e| {
                        !matches!(self.graph.checked(&f.file, e.span()), Ok(Ty::Verb(_)))
                    })
                })
            {
                self.statement(f, st)?;
            }
        }
        let mut outputs = Map::new();
        for prop in &record.properties {
            let ObjectPropertyKind::ObjectProperty(prop) = prop else {
                continue;
            };
            if !prop.computed
                && let Some(name) = prop.key.static_name()
                && let Some(field) = self.plan.interface.requires[&interface]
                    .outputs
                    .values()
                    .find(|o| o.name.current.index_key() == name.as_bytes())
            {
                let value = self.expected(f, &prop.value, field.ty.ty)?;
                outputs.insert(name.into_owned(), value);
            }
        }
        f.file = old_file;
        f.env = env;
        Ok((handle, outputs))
    }

    pub(super) fn slot_output(
        &mut self,
        f: &mut Frame,
        p: &mut Projection,
        m: &'a StaticMemberExpression<'a>,
    ) -> Result<Option<TemplateNode>> {
        let object = m.object.get_inner_expression();
        let init = match object {
            Expression::Identifier(id) => self
                .graph
                .symbol(&f.file, id)
                .and_then(|key| self.graph.initializer(&key)),
            other => Some(other),
        };
        let Some(Expression::CallExpression(c)) = init else {
            return Ok(None);
        };
        let Some(path) = self.sites.get(&(f.file.clone(), c.span.start)).cloned() else {
            return Ok(None);
        };
        if !matches!(self.graph.operation(&f.file, c)?, Ty::Pattern(..)) {
            return Ok(None);
        }
        let value = self.expr(f, &c.callee)?;
        let [Argument::ObjectExpression(record)] = c.arguments.as_slice() else {
            return Err(f.fail("name the slot inputs"));
        };
        let mut args = vec![];
        for prop in &record.properties {
            let ObjectPropertyKind::ObjectProperty(prop) = prop else {
                return Err(f.fail("name the slot input"));
            };
            let key = prop
                .key
                .static_name()
                .ok_or_else(|| f.fail("expected a slot input"))?;
            args.push((key.into_owned(), ArgumentValue::Expression(&prop.value)));
        }
        let node = self.reference_site(f, p, &path, value, args)?;
        let TemplateNode::Application { sub_plan, .. } = node else {
            unreachable!()
        };
        let SubPlanTarget::Reference { interface } = self.plan.sub_plans[&sub_plan].target else {
            unreachable!()
        };
        let (&id, _) = self.plan.interface.requires[&interface]
            .outputs
            .iter()
            .find(|(_, field)| field.name.current.index_key() == m.property.name.as_bytes())
            .ok_or_else(|| f.fail("unknown slot output"))?;
        self.plan.interface.ref_outputs.insert(sub_plan, id);
        Ok(Some(node))
    }

    fn reference_site(
        &mut self,
        f: &mut Frame,
        p: &mut Projection,
        path: &str,
        value: Value,
        args: Vec<(String, ArgumentValue<'a>)>,
    ) -> Result<TemplateNode> {
        let ty = match self.plan.types[value.ty.0 as usize] {
            TypeDef::Optional { value } => value,
            _ => value.ty,
        };
        let TypeDef::Reference {
            kind: RefKind::PatternRef { interface },
        } = self.plan.types[ty.0 as usize]
        else {
            return Err(f.fail("expected a pattern reference"));
        };
        let sub_plan = SubPlanUseId(self.lock.derived_sites.active[path]);
        let site = self
            .lock
            .site_id(path)
            .map_err(|_| f.fail("missing slot site"))?;
        let mut bindings = Map::new();
        for (name, arg) in args {
            let input = interface::contract_input(&name);
            let ty = self.plan.interface.requires[&interface]
                .inputs
                .get(&input)
                .ok_or_else(|| f.fail("unknown slot input"))?
                .ty
                .ty;
            let capture = match arg {
                ArgumentValue::Expression(e)
                    if matches!(
                        self.plan.types[ty.0 as usize],
                        TypeDef::Reference {
                            kind: RefKind::Writable { .. }
                        }
                    ) =>
                {
                    let Some(Binding::Field(name)) = self.binding(f, e) else {
                        return Err(f.fail("pass a writable field"));
                    };
                    Capture::Input {
                        input: self.state[&name]
                            .writable
                            .ok_or_else(|| f.fail("expected a writable field"))?,
                    }
                }
                _ => {
                    let v = match arg {
                        ArgumentValue::Expression(e) => self.expected(f, e, ty)?,
                        ArgumentValue::String(s) => self.literal(
                            f,
                            TypeDef::String,
                            Literal::String {
                                value: crate::frontend::jsx_attribute(s),
                            },
                        ),
                        ArgumentValue::True => {
                            self.literal(f, TypeDef::Bool, Literal::Bool { value: true })
                        }
                    };
                    Capture::Column { field: p.column(v) }
                }
            };
            if bindings.insert(InputId(input.0), capture).is_some() {
                return Err(f.fail("duplicate slot input"));
            }
        }
        let mode = if p.item {
            SubPlanMode::PerRow {
                query: QueryId(p.view.0),
            }
        } else {
            SubPlanMode::Once
        };
        self.plan.interface.ref_sites.insert(
            sub_plan,
            Capture::Column {
                field: p.column(value),
            },
        );
        self.plan.sub_plans.insert(
            sub_plan,
            SubPlanUse {
                site,
                mode,
                target: SubPlanTarget::Reference { interface },
                bindings: Map::new(),
            },
        );
        p.nodes += 1;
        Ok(TemplateNode::Application { sub_plan, bindings })
    }

    fn application(
        &mut self,
        f: &mut Frame,
        p: &mut Projection,
        span: Span,
        args: Vec<(String, ArgumentValue<'a>)>,
    ) -> Result<TemplateNode> {
        let key = (f.file.clone(), span.start);
        let app = if self.positions.is_empty() {
            self.applications.remove(&key)
        } else {
            self.applications.get(&key).cloned()
        }
        .ok_or_else(|| {
            self.graph
                .error(&f.file, span, "PLAN-4", "missing child application site")
        })?;
        if !app.has_view {
            return Err(f.fail("a mounted child must export a view"));
        }
        let path = composition::positioned_site(&app.site, &self.positions);
        let Some(&id) = self.lock.derived_sites.active.get(&path) else {
            return Err(f.fail("missing position for a mapped child"));
        };
        let sub_plan = SubPlanUseId(id);
        if !self.mounted.insert(sub_plan) {
            return Err(f.fail("duplicate mounted child position"));
        }
        let site = self
            .lock
            .site_id(&path)
            .map_err(|_| f.fail("missing application site"))?;
        let child = app.target.rsplit(['#', '/']).next().unwrap_or(&app.target);
        let stored = self.stored_fields(f, &app, &args);
        let mut bindings = Map::new();
        for (name, arg) in args {
            let input = InputId(
                *self
                    .lock
                    .exports
                    .active
                    .get(&format!("input:{}.{}", app.target, name))
                    .ok_or_else(|| f.fail("unknown child input"))?,
            );
            let field = &app.inputs[&name];
            if schema::requires_own_claim(field)
                && matches!(field.ty.present(), Ty::Array(..))
                && let ArgumentValue::Expression(e) = arg
                && self.makes_list(&f.file, e)
            {
                return Err(self.plan_error(
                    &f.file,
                    e.span(),
                    format!(
                        "`{name}` requires integrity that belongs to one value, such as its \
                         author, and a list that a view makes has none. Pass a stored list, or \
                         let the pattern take one value and show it for each: \
                         `{{list.map((item) => <Pattern {name}={{item}} />)}}`. A value that the \
                         view computes has no author either.",
                    ),
                ));
            }
            if matches!(field.ty, Ty::Verb(_))
                && let ArgumentValue::Expression(e) = arg
                && let Some(handler) = self.verb(f, e)?
            {
                self.scalar(&field.ty)?;
                let h = self
                    .plan
                    .handlers
                    .get_mut(&handler)
                    .ok_or_else(|| f.fail("missing child handler"))?;
                h.bound = true;
                let (parameters, result) = (vec![h.argument_row_type], h.result);
                let state = h
                    .state
                    .iter()
                    .map(|(&id, &input)| (id, Capture::Input { input }))
                    .collect();
                // The verb can ask for less than the child gives it.
                let signature = self.ty(TypeDef::Signature { parameters, result });
                self.ty(TypeDef::Reference {
                    kind: RefKind::Verb { signature },
                });
                bindings.insert(input, Capture::Verb { handler, state });
                let local = self.entry
                    && commonfabric_core_verify::predictable(&self.plan, handler, |_| true);
                *self.local_verbs.entry(input).or_insert(true) &= local;
                continue;
            }
            if matches!(field.ty, Ty::Verb(_)) {
                self.local_verbs.insert(input, false);
            }
            if matches!(field.ty, Ty::Optional(_) | Ty::Nullable(_))
                && let ArgumentValue::Expression(e) = arg
                && let Some(Binding::Field(source)) = self.binding(f, e)
                && self.state[&source].field.is_none()
                && let Some(problem) = self.separate_rows(&app.target, &name, &field.ty, &source)
            {
                return Err(self.plan_error(&f.file, e.span(), format!("{problem}.")));
            }
            if let Ty::Array(element, _) = &field.ty
                && element.fields().is_some()
            {
                let ArgumentValue::Expression(e) = arg else {
                    return Err(f.fail("pass a collection reference"));
                };
                let Some(Binding::Field(source)) = self.binding(f, e) else {
                    return Err(self.plan_error(
                        &f.file,
                        e.span(),
                        "a view passes a stored collection here. To give an instance rows of its own, create it in a handler.",
                    ));
                };
                if let Some(problem) = self.separate_rows(&app.target, &name, &field.ty, &source) {
                    return Err(self.plan_error(&f.file, e.span(), format!("{problem}.")));
                }
                let relation = self.state[&source].relation;
                if self.plan.relations[&relation].scope == Scope::PerSession {
                    self.notice(&f.file, e.span(), TAB_LIST, &empty_tab_list(&source));
                }
                let row_type = self.plan.relations[&relation].row_type;
                self.ty(TypeDef::Reference {
                    kind: RefKind::Collection { row_type },
                });
                if bindings
                    .insert(input, Capture::Collection { relation })
                    .is_some()
                {
                    return Err(f.fail("duplicate child input"));
                }
                continue;
            }
            // The view reads the projected value. A handler also needs the
            // original field reference, including when forwarding a binding.
            if app.handler_fields.contains(&name) && !matches!(field.ty, Ty::Instance(_)) {
                let (at, source) = match arg {
                    ArgumentValue::Expression(e) => (e.span(), self.binding(f, e)),
                    _ => (span, None),
                };
                let Some(Binding::Field(source)) = source else {
                    return Err(self.plan_error(
                        &f.file,
                        at,
                        format!(
                            "The state of a handler in `{child}` has `{name}`, so pass a stored field of this page. To pass another value, leave `{name}` out of the state and send it with the event, as in `onClick={{() => press(s)({{ {name}: s.{name} }})}}`.",
                        ),
                    ));
                };
                let writable = self.state[&source]
                    .writable
                    .ok_or_else(|| f.fail("expected a writable parent field"))?;
                let state =
                    InputId(self.lock.exports.active[&format!("state:{}.{}", app.target, name)]);
                self.providers.forward(state, &self.state[&source])?;
                bindings.insert(state, Capture::Input { input: writable });
            }
            // Where the child refers to a stored row, an object is none, and a page
            // that stores no row of the type has nothing to refer to.
            let object = matches!(arg, ArgumentValue::Expression(e)
                if matches!(e.get_inner_expression(), Expression::ObjectExpression(_)));
            if let Some(key) = schema::referenced_row(field)
                && app.rows.contains(key)
                && (object || !self.row_types.contains_key(key))
            {
                let at = match arg {
                    ArgumentValue::Expression(e) => e.span(),
                    _ => span,
                };
                let row = self.graph.interface_name(key);
                return Err(self.plan_error(
                    &f.file,
                    at,
                    format!(
                        "`{child}` takes a stored row as `{name}`, because its type is the interface `{row}`. To pass an object, declare the type as `type {row} = {{ … }}`.",
                    ),
                ));
            }
            let ty = self.scalar(&field.ty)?;
            let value = match arg {
                ArgumentValue::Expression(e)
                    if matches!(field.ty, Ty::Instance(_))
                        && self.provider_call(f, e).is_some() =>
                {
                    let call = self.provider_call(f, e).unwrap();
                    if let Expression::Identifier(child) = e.get_inner_expression() {
                        let made = match call.callee.get_inner_expression() {
                            Expression::Identifier(id) => Some(id.name.as_str()),
                            other => other
                                .as_member_expression()
                                .and_then(|m| m.static_property_name()),
                        };
                        let pattern = made
                            .map_or_else(|| "the pattern".to_owned(), |name| format!("`{name}`"));
                        let message = format!(
                            "A server cannot open a page that passes on `{}` yet, because nothing stores that instance. Make it in a handler and store it, or render {pattern} directly on the page with its required inputs.",
                            child.name
                        );
                        self.notice(&f.file, child.span, "LANG-59", &message);
                    }
                    let (v, outputs) = self.provider(f, call, ty)?;
                    for (label, value) in outputs {
                        let id = InputId(
                            self.lock.exports.active
                                [&format!("member:{}.{}.{}", app.target, name, label)],
                        );
                        self.pass(f, id, &value)?;
                        bindings.insert(
                            id,
                            Capture::Column {
                                field: p.column(value),
                            },
                        );
                    }
                    v
                }
                // A value that can be absent leaves the input to the child's own
                // default, as it does for a column of a new row.
                ArgumentValue::Expression(e)
                    if let Some(default) = schema::attribute(field, "Default")
                        && let Ok(Ty::Optional(_)) =
                            self.graph.checked(&f.file, e.get_inner_expression().span()) =>
                {
                    let default = self.default_value(ty, default)?;
                    let default = self.constant(ty, default);
                    let optional = self.optional(ty);
                    let value = self.expected(f, e, optional)?;
                    self.present_or(f, value, Some(default))?
                }
                ArgumentValue::Expression(e) => self.expected(f, e, ty)?,
                ArgumentValue::True => {
                    self.literal(f, TypeDef::Bool, Literal::Bool { value: true })
                }
                ArgumentValue::String(s) => {
                    let text = crate::frontend::jsx_attribute(s);
                    if let TypeDef::Enum { cases } = &self.plan.types[ty.0 as usize] {
                        let tag = cases
                            .iter()
                            .find(|(_, n)| **n == text)
                            .map(|(&tag, _)| tag)
                            .ok_or_else(|| f.fail("unknown child enum literal"))?;
                        let constant = self.constant(ty, Literal::Enum { tag });
                        f.push(ty, Operation::Constant { constant }, Trace::new())
                    } else {
                        self.literal(f, TypeDef::String, Literal::String { value: text })
                    }
                }
            };
            let value = self.cast_value(f, value, ty, span)?;
            self.pass(f, input, &value)?;
            let capture = Capture::Column {
                field: p.column(value),
            };
            if bindings.insert(input, capture).is_some() {
                return Err(f.fail("duplicate child input"));
            }
        }
        let mode = if p.item {
            SubPlanMode::PerRow {
                query: QueryId(p.view.0),
            }
        } else {
            SubPlanMode::Once
        };
        // A once-only site's columns are in scope on its template, while
        // a per-row site's query supplies its binding scope directly.
        let defaults = if p.item {
            std::mem::take(&mut bindings)
        } else {
            Map::new()
        };
        self.pending.insert(
            sub_plan,
            PendingUse {
                site,
                target: app.target,
                bindings: defaults,
                mode,
                element: Some((f.file.clone(), span)),
                stored,
            },
        );
        p.nodes += 1;
        Ok(TemplateNode::Application { sub_plan, bindings })
    }

    /// The fields of a drawn pattern that its handlers cannot use yet (DATA-36).
    /// An omitted scalar belongs to the application site. A list still
    /// needs its own relation, including when its default is empty.
    fn stored_fields(
        &self,
        f: &Frame,
        app: &Application,
        args: &[(String, ArgumentValue<'a>)],
    ) -> Vec<StoredField> {
        let exports = &self.lock.exports.active;
        let mut found = vec![];
        let keeps_session = app.inputs.iter().any(|(name, field)| {
            schema::scope(field) == Ok(Scope::PerSession)
                && !args.iter().any(|(arg, _)| arg == name)
        });
        for name in &app.handler_fields {
            let Some(field) = app.inputs.get(name) else {
                continue;
            };
            let passed = args.iter().find(|(arg, _)| arg == name);
            if matches!(field.ty.present(), Ty::Instance(_))
                || passed.is_none()
                    && (schema::scope(field) == Ok(Scope::PerSession)
                        || !matches!(field.ty.present(), Ty::Array(..))
                            && (schema::attribute(field, "Default").is_some()
                                || matches!(field.ty, Ty::Optional(_))))
            {
                continue;
            }
            // A handler uses a list through its relation, and another field
            // through an input.
            let relation = match passed {
                Some((_, ArgumentValue::Expression(e))) => match self.binding(f, e) {
                    Some(Binding::Field(source)) if self.state[&source].field.is_none() => {
                        Some(self.state[&source].relation)
                    }
                    Some(Binding::Field(_))
                        if self.entry
                            && !keeps_session
                            && schema::scope(field) != Ok(Scope::PerSession)
                            && !matches!(field.ty.present(), Ty::Verb(_)) =>
                    {
                        continue;
                    }
                    _ => None,
                },
                Some(_) => None,
                None => {
                    let own = format!("{}.{name}", app.target);
                    let id = self.lock.relations.active.get(&own);
                    id.map(|&id| RelationId(id))
                }
            };
            let inputs = ["input", "state"].map(|kind| format!("{kind}:{}.{name}", app.target));
            found.push(StoredField {
                name: name.clone(),
                inputs: (inputs.iter())
                    .filter_map(|key| exports.get(key).map(|&id| InputId(id)))
                    .collect(),
                relation,
            });
        }
        found
    }

    /// Whether the expression always gives a list that the view makes. A stored
    /// list or the list of another instance can be one of several results, and
    /// then the answer is no.
    fn makes_list(&self, file: &str, list: &Expression<'a>) -> bool {
        match self.list_initializer(file, list) {
            Expression::ArrayExpression(_) => true,
            Expression::ConditionalExpression(c) => {
                self.makes_list(file, &c.consequent) && self.makes_list(file, &c.alternate)
            }
            Expression::CallExpression(call) => {
                let Ok(Ty::Method(receiver, name)) = self.graph.operation(file, call) else {
                    return false;
                };
                match &**receiver {
                    Ty::Array(..) => matches!(
                        name.as_str(),
                        "concat"
                            | "entries"
                            | "filter"
                            | "flat"
                            | "flatMap"
                            | "keys"
                            | "map"
                            | "slice"
                            | "toReversed"
                            | "toSorted"
                            | "toSpliced"
                            | "values"
                            | "with"
                    ),
                    Ty::String | Ty::Text | Ty::Literal(_) => {
                        matches!(name.as_str(), "matchAll" | "split")
                    }
                    Ty::Builtin(owner) => matches!(
                        (owner.as_str(), name.as_str()),
                        ("Array", "from")
                            | ("JSON", "parse")
                            | ("Object", "entries" | "keys" | "values")
                    ),
                    _ => false,
                }
            }
            _ => false,
        }
    }
}
