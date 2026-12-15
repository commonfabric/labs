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
    // An inactive arm has no reference to pass to the child or handler.
    // Store None there and unwrap only at the active binding's use site.
    pub(super) fn resolve_captures(
        &mut self,
        file: &str,
        view: ViewId,
        row_type: TypeId,
        deferred: Map<FieldId, TypeId>,
    ) -> Result<()> {
        if deferred.is_empty() {
            return Ok(());
        }
        let mut functions = Map::new();
        for (field, ty) in deferred {
            let mut f = self.frame(file, true);
            let row = f.param(row_type);
            let optional = self.optional(ty);
            let value = f.push(
                optional,
                Operation::RowGet { row: row.id, field },
                Trace::new(),
            );
            let value = self.present(&mut f, value)?;
            f.block.exit = Exit::Return {
                value: Some(value.id),
            };
            functions.insert(field, self.finish(f, ty, false)?);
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
            self.arguments
                .entry(input)
                .or_default()
                .extend(value.trace.iter().chain(&f.branch).cloned());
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

    fn application(
        &mut self,
        f: &mut Frame,
        p: &mut Projection,
        span: Span,
        args: Vec<(String, ArgumentValue<'a>)>,
    ) -> Result<TemplateNode> {
        let app = self
            .applications
            .remove(&(f.file.clone(), span.start))
            .ok_or_else(|| {
                self.graph.error(
                    &f.file,
                    span,
                    "PLAN-4",
                    "use a statically resolved child pattern once per site",
                )
            })?;
        if !app.has_view {
            return Err(f.fail("a mounted child must export a view"));
        }
        let sub_plan = SubPlanUseId(self.lock.derived_sites.active[&app.site]);
        let site = self
            .lock
            .site_id(&app.site)
            .map_err(|_| f.fail("missing application site"))?;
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
                let state = h
                    .state
                    .iter()
                    .map(|(&id, &input)| (id, Capture::Input { input }))
                    .collect();
                bindings.insert(input, Capture::Verb { handler, state });
                continue;
            }
            if let Ty::Array(element, _) = &field.ty
                && element.fields().is_some()
            {
                let ArgumentValue::Expression(e) = arg else {
                    return Err(f.fail("pass a collection reference"));
                };
                let Some(Binding::Field(source)) = self.binding(f, e) else {
                    return Err(f.fail("pass a stored collection"));
                };
                let slot = &self.state[&source];
                let relation = slot.relation;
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
                let ArgumentValue::Expression(e) = arg else {
                    return Err(f.fail("pass a field for child handler state"));
                };
                let Some(Binding::Field(source)) = self.binding(f, e) else {
                    return Err(f.fail("pass a field for child handler state"));
                };
                let writable = self.state[&source]
                    .writable
                    .ok_or_else(|| f.fail("expected a writable parent field"))?;
                let state =
                    InputId(self.lock.exports.active[&format!("state:{}.{}", app.target, name)]);
                self.providers.forward(state, &self.state[&source])?;
                bindings.insert(state, Capture::Input { input: writable });
            }
            let ty = self.scalar(&field.ty)?;
            let value = match arg {
                ArgumentValue::Expression(e)
                    if matches!(field.ty, Ty::Instance(_))
                        && self.provider_call(f, e).is_some() =>
                {
                    let call = self.provider_call(f, e).unwrap();
                    let (v, outputs) = self.provider(f, call, ty)?;
                    for (label, value) in outputs {
                        let id = InputId(
                            self.lock.exports.active
                                [&format!("member:{}.{}.{}", app.target, name, label)],
                        );
                        self.arguments
                            .entry(id)
                            .or_default()
                            .extend(value.trace.iter().chain(&f.branch).cloned());
                        bindings.insert(
                            id,
                            Capture::Column {
                                field: p.column(value),
                            },
                        );
                    }
                    v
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
            let value = self.cast_value(f, value, ty)?;
            self.arguments
                .entry(input)
                .or_default()
                .extend(value.trace.iter().chain(&f.branch).cloned());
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
            },
        );
        p.nodes += 1;
        Ok(TemplateNode::Application { sub_plan, bindings })
    }
}
