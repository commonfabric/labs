//! Builds ordered collection stages and keeps row and membership influences separate.
use super::*;

impl<'a> Lower<'a, '_> {
    pub(super) fn window(
        &mut self,
        offset: Option<QueryArgument>,
        end: Option<QueryArgument>,
    ) -> Window {
        let count = end.unwrap_or_else(|| {
            let ty = self.ty(TypeDef::Unit);
            QueryArgument::Constant {
                id: self.constant(ty, Literal::Unit),
            }
        });
        Window {
            order: [OrderColumn::InputOrder, OrderColumn::RowIdentity]
                .into_iter()
                .map(|column| OrderKey {
                    column,
                    direction: Direction::Ascending,
                })
                .collect(),
            anchor: WindowAnchor::Slice,
            direction: Direction::Ascending,
            offset,
            count,
        }
    }

    // Reverse both the upstream order and its identity tie-breaker. Each
    // window consumes the preceding stage, including any earlier slice.
    pub(super) fn reverse_window(&mut self) -> Window {
        let mut spec = self.window(None, None);
        for key in &mut spec.order {
            key.direction = Direction::Descending;
        }
        spec
    }

    // Keep signed bounds on the window so slicing retains the input keys.
    pub(super) fn negative_bound(&mut self, file: &str, id: ParameterId) -> Result<QueryArgument> {
        let ty = self.ty(TypeDef::Number);
        let mut f = self.frame(file, true);
        let param = f.param(ty);
        let value = f.push(
            ty,
            Operation::NumberNegate { value: param.id },
            Trace::new(),
        );
        f.block.exit = Exit::Return {
            value: Some(value.id),
        };
        let function = self.finish(f, ty, false)?;
        Ok(QueryArgument::ComputeWithParameter { id, function })
    }

    pub(super) fn bound_operand(e: &'a Expression<'a>) -> (&'a Expression<'a>, bool) {
        match e.get_inner_expression() {
            Expression::UnaryExpression(u) if u.operator.as_str() == "-" => {
                (u.argument.get_inner_expression(), true)
            }
            inner => (inner, false),
        }
    }

    /// Reports whether an expression sends a request or issues an event. Each
    /// stores its response in a relation named by its call site.
    pub(super) fn contains_request(&self, f: &Frame, e: &'a Expression<'a>) -> bool {
        let span = e.span();
        self.sites
            .range((f.file.clone(), span.start)..(f.file.clone(), span.end))
            .any(|(_, path)| self.lock.relations.active.contains_key(path))
    }

    /// Reports whether a callback in a chain of collection stages reads a
    /// binding of the enclosing frame. A constant scalar is copied into the
    /// callback and needs no frame.
    pub(super) fn output_captures(&mut self, f: &Frame, e: &'a Expression<'a>) -> Result<bool> {
        let mut e = e.get_inner_expression();
        if let Expression::StaticMemberExpression(m) = e
            && m.property.name == "length"
        {
            e = m.object.get_inner_expression();
        }
        while let Expression::CallExpression(c) = e {
            if !matches!(self.graph.operation(&f.file, c)?, Ty::Method(..)) {
                break;
            }
            if let Ok((module, body)) = self.graph.resolved_callback(&f.file, c) {
                let symbols = self.graph.callback_symbols(&module, body.span())?;
                if symbols.iter().any(|key| {
                    f.env.contains_key(key)
                        && !self.graph.initializer(key).is_some_and(|init| {
                            matches!(
                                init,
                                Expression::NumericLiteral(_)
                                    | Expression::BigIntLiteral(_)
                                    | Expression::BooleanLiteral(_)
                                    | Expression::StringLiteral(_)
                            )
                        })
                }) {
                    return Ok(true);
                }
            }
            let Some(m) = c.callee.as_member_expression() else {
                break;
            };
            e = m.object().get_inner_expression();
        }
        Ok(false)
    }

    pub(super) fn collection_output(
        &mut self,
        frame: &Frame,
        expression: &'a Expression<'a>,
        name: &str,
        view: ViewId,
        id: u32,
    ) -> Result<bool> {
        let mut stages = vec![];
        let (call, terminal, mut source) = match expression.get_inner_expression() {
            Expression::CallExpression(c) => {
                let Ty::Method(_, method) = self.graph.operation(&frame.file, c)? else {
                    return Err(frame.fail("expected a collection operation"));
                };
                let kind = match method.as_str() {
                    "map" => "map",
                    "some" => "some",
                    "every" => "every",
                    _ => return Err(frame.fail("unsupported reduction")),
                };
                stages.push((kind, c.as_ref()));
                (
                    c.as_ref(),
                    kind,
                    c.callee
                        .as_member_expression()
                        .ok_or_else(|| frame.fail("expected a collection method"))?
                        .object(),
                )
            }
            Expression::StaticMemberExpression(m) if m.property.name == "length" => {
                let Expression::CallExpression(c) = m.object.get_inner_expression() else {
                    return Err(frame.fail("expected a collection stage"));
                };
                (c.as_ref(), "count", &m.object)
            }
            _ => return Err(frame.fail("expected a collection output")),
        };
        let reduction = terminal != "map";
        while let Expression::CallExpression(c) = source.get_inner_expression() {
            let Ty::Method(_, method) = self.graph.operation(&frame.file, c)? else {
                break;
            };
            let kind = match method.as_str() {
                "filter" => "filter",
                "toSorted" => "sort",
                "toReversed" => "reverse",
                "slice" => "slice",
                _ => break,
            };
            stages.push((kind, c));
            source = c
                .callee
                .as_member_expression()
                .ok_or_else(|| frame.fail("expected a collection method"))?
                .object();
        }
        // Local arrays and computed sources use the function evaluator.
        let Some(Binding::Field(collection)) = self.binding(frame, source) else {
            return Ok(false);
        };
        let Some(slot) = self.state.get(&collection).filter(|s| s.field.is_none()) else {
            return Ok(false);
        };
        for (kind, c) in &stages {
            if matches!(*kind, "map" | "filter" | "every" | "some")
                && self
                    .graph
                    .resolved_callback(&frame.file, c)
                    .is_ok_and(|(_, b)| b.params.items.len() > 1)
            {
                if reduction {
                    return Ok(false);
                }
                return Err(self.graph.error(
                    &frame.file,
                    c.span,
                    "PLAN-61",
                    "a keyed query has no index. Use Array.from(rows) before the indexed map or filter",
                ));
            }
        }
        // Each stage below sees only its row. The function evaluator gives a
        // callback the bindings of the pattern body.
        let relation = slot.relation;
        if self.output_captures(frame, expression)? {
            return Ok(false);
        }
        if terminal == "count" {
            self.notice_total(frame, source, expression.span());
        }
        let mut frame = frame.clone_with_budget(self.graph.budget)?;
        let rel = &self.plan.relations[&relation];
        let row_type = rel.row_type;
        let query = QueryId(id);
        let mut nodes = vec![QueryNode {
            row_type,
            operator: Operator::Scan { relation },
        }];
        let mut edge = QueryEdge {
            node: NodeId(0),
            row_type,
        };
        let mut membership = Trace::from([self.influence(
            &frame,
            &collection,
            source.span(),
            rel.policies.existence,
            rel.policies.declared_floor != rel.policies.write_ceiling,
        )]);
        let mut fields = Map::new();
        let file = frame.file.clone();
        let mut parameters = Vec::new();
        let mut inputs = Set::from([ViewInput::Relation { relation }]);
        let mut bounds = Map::new();
        let mut id_for_stage = frame.id;
        let mut projected_value = None;
        for (kind, c) in stages.into_iter().rev() {
            self.graph.budget.charge(&file, 64 + membership.len())?;
            let node = NodeId(nodes.len() as u32);
            if matches!(kind, "slice" | "reverse") {
                let mut args = vec![];
                let mut labels = vec![];
                for arg in &c.arguments {
                    let expr = arg
                        .as_expression()
                        .ok_or_else(|| frame.fail("expected a slice bound"))?;
                    let bound = expr;
                    let (expr, negative) = Self::bound_operand(expr);
                    if let Some(Binding::Field(name)) = self.binding(&frame, expr) {
                        let slot = self
                            .state
                            .get(&name)
                            .ok_or_else(|| frame.fail("unknown slice bound"))?;
                        let input = slot.input;
                        let ty = self.plan.inputs[&input].ty;
                        if self.plan.types[ty.0 as usize] != TypeDef::Number {
                            return Err(frame.fail("use a numeric slice bound"));
                        }
                        let id = ParameterId(parameters.len() as u32);
                        parameters.push(Parameter {
                            id,
                            ty,
                            source: ParameterSource::Input { input },
                        });
                        inputs.insert(ViewInput::Binding { input });
                        let field = slot.field.ok_or_else(|| frame.fail("use a scalar bound"))?;
                        let def = &self.plan.relations[&slot.relation].fields[&field];
                        membership.insert(self.influence(
                            &frame,
                            &name,
                            expr.span(),
                            def.floor,
                            def.write_ceiling.is_some(),
                        ));
                        args.push(if negative {
                            self.negative_bound(&file, id)?
                        } else {
                            QueryArgument::Parameter { id }
                        });
                        labels.push(LabelExpr::Param { parameter: id });
                    } else if let Expression::NumericLiteral(n) = expr {
                        let number = if negative { -n.value } else { n.value };
                        let ty = self.ty(TypeDef::Number);
                        args.push(QueryArgument::Constant {
                            id: self.constant(
                                ty,
                                Literal::Number {
                                    value: Number::new(number),
                                },
                            ),
                        });
                    } else {
                        let id = ParameterId(parameters.len() as u32);
                        let candidate = frame.clone_with_budget(self.graph.budget)?;
                        let view::ComputedBound::Query(arg, param, trace) =
                            self.computed_bound(candidate, bound, Some(id))?
                        else {
                            return Ok(false);
                        };
                        if let Some(p) = param {
                            if let ParameterSource::Input { input } = p.source {
                                inputs.insert(ViewInput::Binding { input });
                            }
                            labels.push(LabelExpr::Param { parameter: id });
                            parameters.push(p);
                        }
                        membership.extend(trace);
                        args.push(arg);
                    }
                }
                let mut args = args.into_iter();
                bounds.insert(node, labels);
                let spec = if kind == "reverse" {
                    self.reverse_window()
                } else {
                    self.window(args.next(), args.next())
                };
                nodes.push(QueryNode {
                    row_type,
                    operator: Operator::Window { from: edge, spec },
                });
                edge = QueryEdge { node, row_type };
                continue;
            }
            let (module, body) = self.graph.resolved_callback(&file, c)?;
            let mut stage = Frame::empty(&module, id_for_stage, true);
            if body.params.items.len() != if kind == "sort" { 2 } else { 1 }
                || body.body.statements.len() != 1
            {
                return Err(self.graph.error(
                    &file,
                    c.span,
                    "PLAN-61",
                    "use a row expression with one parameter, or two for a comparator",
                ));
            }
            // The parameters come before what the defaults of their fields compute.
            let mut rows = vec![];
            for p in &body.params.items {
                if p.initializer.is_some() || p.optional {
                    return Err(self.graph.error(
                        &module,
                        p.span,
                        "PLAN-61",
                        "A function over stored rows gets a row for each parameter. Leave out \
                         the default or the `?`. A field can have a default, as in \
                         `({ size = 1 }) => …`.",
                    ));
                }
                rows.push(stage.param(row_type));
            }
            for (p, row) in body.params.items.iter().zip(rows) {
                self.bind_fields(&mut stage, &p.pattern, Binding::Row(relation, row.id))?;
            }
            let result = body
                .returned()
                .ok_or_else(|| stage.fail("return a scalar row projection"))?;
            if kind == "sort" {
                self.ordering = Some((module.clone(), result.get_inner_expression().span()));
            }
            let value = self.expr(&mut stage, result);
            self.ordering = None;
            let mut value = value?;
            if kind == "every" {
                value = stage.push(value.ty, Operation::Not { value: value.id }, value.trace);
            }
            if kind != "map" {
                membership.extend(value.trace);
                stage.block.exit = Exit::Return {
                    value: Some(value.id),
                };
                let function = self.finish(stage, value.ty, false)?;
                let operator = if kind == "sort" {
                    Operator::Sort {
                        from: edge,
                        compare: function,
                    }
                } else {
                    Operator::Filter {
                        from: edge,
                        predicate: function,
                    }
                };
                nodes.push(QueryNode { row_type, operator });
                edge = QueryEdge { node, row_type };
                id_for_stage = self.frame(&file, true).id;
            } else {
                frame = stage;
                projected_value = Some(value);
                break;
            }
        }
        let value = if let Some(value) = projected_value {
            value
        } else {
            frame = Frame::empty(&file, id_for_stage, true);
            let array_ty = self.ty(TypeDef::Array { element: row_type });
            let array = frame.param(array_ty);
            let int = self.ty(TypeDef::Int);
            let len = frame.push(int, Operation::ArrayLen { array: array.id }, Trace::new());
            let number = self.ty(TypeDef::Number);
            let count = frame.push(
                number,
                Operation::Convert {
                    from: NumericType::Int,
                    to: NumericType::Number,
                    value: len.id,
                    loss: ConversionLoss::Fault,
                },
                Trace::new(),
            );
            if terminal == "count" {
                count
            } else {
                let zero = self.constant(
                    number,
                    Literal::Number {
                        value: Number::new(0.),
                    },
                );
                let zero = frame.push(number, Operation::Constant { constant: zero }, Trace::new());
                self.binary(
                    &mut frame,
                    count,
                    if terminal == "some" { ">" } else { "===" },
                    zero,
                )?
            }
        };
        let field = FieldId(id);
        fields.insert(
            ExportFieldId(id),
            ExportField {
                name: export(name),
                field,
                ty: field_type(value.ty),
            },
        );
        let projected = self.ty(TypeDef::Row {
            fields: [(field, field_type(value.ty))].into(),
        });
        self.sinks.push(Sink {
            write: false,
            membership: false,
            observes_replaced: false,
            direct: None,
            destination: Trace::new(),
            site: frame.site(),
            name: format!("output {name}"),
            at: self.graph.error(&file, call.span, "D18", "query output"),
            value: value.trace,
            branch: membership,
            earlier: Rc::default(),
            ceiling: vec![],
            writers: None,
            dynamic: false,
        });
        let row = frame.push(
            projected,
            Operation::RecordNew {
                fields: vec![RecordEntry {
                    field: id,
                    value: value.id,
                }],
            },
            Trace::new(),
        );
        let operator = if reduction {
            let ty = self.ty(TypeDef::Array { element: projected });
            let result = frame.push(
                ty,
                Operation::ArrayNew {
                    elements: vec![row.id],
                },
                Trace::new(),
            );
            frame.block.exit = Exit::Return {
                value: Some(result.id),
            };
            Operator::Apply {
                sources: vec![edge],
                function: self.finish(frame, ty, false)?,
            }
        } else {
            frame.block.exit = Exit::Return {
                value: Some(row.id),
            };
            Operator::Map {
                from: edge,
                function: self.finish(frame, projected, false)?,
                sub_key: None,
            }
        };
        edge = QueryEdge {
            node: NodeId(nodes.len() as u32),
            row_type: projected,
        };
        nodes.push(QueryNode {
            row_type: projected,
            operator,
        });
        let mut membership = vec![LabelExpr::Existence { relation }];
        for (i, def) in nodes.iter().enumerate() {
            // References reached from a collection can read other relations.
            if let Operator::Filter {
                predicate: function,
                ..
            }
            | Operator::Sort {
                compare: function, ..
            }
            | Operator::Map { function, .. }
            | Operator::Apply { function, .. } = def.operator
            {
                let reads = &self.plan.functions[function.0 as usize].effects.reads;
                inputs.extend(
                    reads
                        .relations
                        .iter()
                        .map(|&relation| ViewInput::Relation { relation }),
                );
                inputs.extend(reads.fields.iter().map(|field| ViewInput::Relation {
                    relation: field.relation,
                }));
            }
            let node = NodeId(i as u32);
            let reads = |id: FunctionId| {
                self.plan.functions[id.0 as usize]
                    .effects
                    .reads
                    .fields
                    .iter()
                    .cloned()
                    .map(|field| LabelExpr::Field { field })
            };
            if let Operator::Filter { predicate, .. }
            | Operator::Sort {
                compare: predicate, ..
            } = def.operator
            {
                membership.extend(reads(predicate));
            }
            membership.extend(bounds.remove(&node).unwrap_or_default());
            if let TypeDef::Row { fields } = &self.plan.types[def.row_type.0 as usize] {
                for &field in fields.keys() {
                    let label = if matches!(def.operator, Operator::Apply { .. }) {
                        LabelExpr::Dynamic
                    } else if let Operator::Map { function, .. } = def.operator {
                        let terms = reads(function).collect::<Vec<_>>();
                        if terms.is_empty() {
                            LabelExpr::Dynamic
                        } else {
                            LabelExpr::Join { terms }
                        }
                    } else {
                        LabelExpr::Field {
                            field: FieldUse { relation, field },
                        }
                    };
                    self.plan
                        .labels
                        .insert(LabelTarget::OperatorColumn { query, node, field }, label);
                }
            }
            let label = if i == 0 {
                LabelExpr::Existence { relation }
            } else {
                LabelExpr::Join {
                    terms: membership.clone(),
                }
            };
            self.plan
                .labels
                .insert(LabelTarget::ElementExistence { query, node }, label.clone());
            self.plan
                .labels
                .insert(LabelTarget::ElementOrder { query, node }, label);
        }
        let row_type = edge.row_type;
        self.plan.queries.insert(
            query,
            QueryDef {
                parameters,
                nodes,
                output: edge,
                viewer_dependent: false,
                inputs: inputs.clone(),
                identity: if reduction {
                    ElementIdentity::Untraced
                } else {
                    ElementIdentity::Input { from: NodeId(0) }
                },
                row_set_mode: RowSetMode::Strict,
                evaluation: Evaluation::Recompute,
                guards: vec![],
            },
        );
        self.plan.views.insert(
            view,
            ViewDef {
                query,
                row_type,
                demand: Demand::Maintained,
                inputs,
                kept: None,
                template: None,
                label: LabelExpr::Dynamic,
            },
        );
        if !reduction {
            self.plan.interface.sequences.insert(view);
        }
        self.plan.interface.outputs.insert(
            view,
            ExportOutput {
                name: export(name),
                row_type,
                fields,
                label: LabelExpr::Dynamic,
            },
        );
        self.plan
            .interface
            .relation_work
            .insert(relation, work([relation].into()));
        self.notice(
            &file,
            call.span,
            "VIEW-11",
            "The query scans the collection.",
        );
        Ok(true)
    }
}
