//! Captures child inputs from a template's checked projection.

use super::*;
use commonfabric_core_ir::plan::Binding as Capture;

enum ArgumentValue<'a> {
    Expression(&'a Expression<'a>),
    String(&'a StringLiteral<'a>),
    True,
}

impl<'a> Lower<'a, '_> {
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

    fn application(
        &mut self,
        f: &mut Frame,
        p: &mut Projection,
        span: Span,
        args: Vec<(String, ArgumentValue<'a>)>,
    ) -> Result<TemplateNode> {
        let app = self.applications.remove(&span.start).ok_or_else(|| {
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
            if app.handler_fields.contains(&name) {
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
                ArgumentValue::Expression(e) => self.expected(f, e, ty)?,
                ArgumentValue::True => {
                    self.literal(f, TypeDef::Bool, Literal::Bool { value: true })
                }
                ArgumentValue::String(s) => {
                    let text = crate::frontend::literal(s);
                    if let TypeDef::Enum { cases } = &self.plan.types[ty.0 as usize] {
                        let tag = cases
                            .iter()
                            .find(|(_, n)| n.index_key() == text.as_bytes())
                            .map(|(&tag, _)| tag)
                            .ok_or_else(|| f.fail("unknown child enum literal"))?;
                        let constant = self.constant(ty, Literal::Enum { tag });
                        f.push(ty, Operation::Constant { constant }, Trace::new())
                    } else {
                        self.literal(
                            f,
                            TypeDef::String,
                            Literal::String {
                                value: text.as_str().into(),
                            },
                        )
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
