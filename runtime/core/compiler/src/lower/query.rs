//! Builds ordered collection stages and keeps row and membership influences separate.
use super::*;

/// What the slice bounds of one query read.
#[derive(Default)]
struct Bounded {
    parameters: Vec<Parameter>,
    inputs: Set<ViewInput>,
    trace: Trace,
}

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

    /// Whether a value of type `ty` can hold one of type `part`.
    fn holds(&self, ty: TypeId, part: TypeId) -> bool {
        let mut seen = Set::new();
        let mut pending = vec![ty];
        while let Some(ty) = pending.pop() {
            if ty == part {
                return true;
            }
            if !seen.insert(ty) {
                continue;
            }
            match &self.plan.types[ty.0 as usize] {
                TypeDef::Optional { value } => pending.push(*value),
                TypeDef::Array { element } => pending.push(*element),
                TypeDef::Record { fields } => pending.extend(fields.values().map(|f| f.ty)),
                TypeDef::Union { cases } => pending.extend(cases.values()),
                _ => {}
            }
        }
        false
    }

    /// The influence of each stored column on a result that is the whole row.
    pub(super) fn row_influences(&self, f: &Frame, relation: RelationId, span: Span) -> Trace {
        let rel = &self.plan.relations[&relation];
        let active = &self.lock.fields[&relation.0].active;
        let influence = |(name, id): (&String, &u32)| {
            let column = &rel.fields[&FieldId(*id)];
            self.influence(f, name, span, column.floor, column.write_ceiling.is_some())
        };
        active.iter().map(influence).collect()
    }

    /// Resolves the bounds of one `slice`. Returns `None` where the query
    /// cannot take one of them as an argument.
    fn slice_bounds(
        &mut self,
        frame: &Frame,
        slice: &'a CallExpression<'a>,
        bounded: &mut Bounded,
    ) -> Result<Option<(Vec<QueryArgument>, Vec<LabelExpr>)>> {
        let mut arguments = vec![];
        let mut labels = vec![];
        for argument in &slice.arguments {
            let bound = argument
                .as_expression()
                .ok_or_else(|| frame.fail("expected a slice bound"))?;
            let (expr, negative) = Self::bound_operand(bound);
            let id = ParameterId(bounded.parameters.len() as u32);
            if let Some(Binding::Field(name)) = self.binding(frame, expr) {
                let Some((input, relation, field)) = self
                    .state
                    .get(&name)
                    .and_then(|slot| Some((slot.input, slot.relation, slot.field?)))
                else {
                    return Ok(None);
                };
                let ty = self.plan.inputs[&input].ty;
                if self.plan.types[ty.0 as usize] != TypeDef::Number {
                    return Ok(None);
                }
                bounded.parameters.push(Parameter {
                    id,
                    ty,
                    source: ParameterSource::Input { input },
                });
                bounded.inputs.insert(ViewInput::Binding { input });
                let def = &self.plan.relations[&relation].fields[&field];
                let (floor, ceiling) = (def.floor, def.write_ceiling.is_some());
                let influence = self.influence(frame, &name, expr.span(), floor, ceiling);
                bounded.trace.insert(influence);
                arguments.push(if negative {
                    self.negative_bound(&frame.file, id)?
                } else {
                    QueryArgument::Parameter { id }
                });
                labels.push(LabelExpr::Param { parameter: id });
            } else if let Expression::NumericLiteral(n) = expr {
                let value = Number::new(if negative { -n.value } else { n.value });
                let ty = self.ty(TypeDef::Number);
                let id = self.constant(ty, Literal::Number { value });
                arguments.push(QueryArgument::Constant { id });
            } else {
                let candidate = frame.clone_with_budget(self.graph.budget)?;
                let view::ComputedBound::Query(argument, parameter, trace) =
                    self.computed_bound(candidate, bound, Some(id))?
                else {
                    return Ok(None);
                };
                if let Some(parameter) = parameter {
                    if let ParameterSource::Input { input } = parameter.source {
                        bounded.inputs.insert(ViewInput::Binding { input });
                    }
                    labels.push(LabelExpr::Param { parameter: id });
                    bounded.parameters.push(parameter);
                }
                bounded.trace.extend(trace);
                arguments.push(argument);
            }
        }
        Ok(Some((arguments, labels)))
    }

    /// Reports whether an expression sends a request or issues an event. Each
    /// stores its response in a relation named by its call site.
    pub(super) fn contains_request(&self, f: &Frame, e: &'a Expression<'a>) -> bool {
        let span = e.span();
        self.sites
            .range((f.file.clone(), span.start)..(f.file.clone(), span.end))
            .any(|(_, path)| self.lock.relations.active.contains_key(path))
    }

    /// Reports what a chain of collection stages reads from the enclosing
    /// frame. An input that is only a slice bound does not count, because
    /// every query takes one as an argument.
    pub(super) fn output_captures(&mut self, f: &Frame, e: &'a Expression<'a>) -> Result<Captures> {
        let mut captures = Captures::Nothing;
        let mut e = e.get_inner_expression();
        if let Expression::StaticMemberExpression(m) = e
            && m.property.name == "length"
        {
            e = m.object.get_inner_expression();
        }
        while let Expression::CallExpression(c) = e {
            let Ty::Method(_, method) = self.graph.operation(&f.file, c)? else {
                break;
            };
            if method == "slice" {
                for argument in &c.arguments {
                    let bound = self.frame_captures(f, &f.file, argument.span())?;
                    if bound == Captures::Computed {
                        captures = bound;
                    }
                }
            } else if let Ok((module, body)) = self.graph.resolved_callback(&f.file, c) {
                captures = captures.max(self.frame_captures(f, &module, body.span())?);
            }
            let Some(m) = c.callee.as_member_expression() else {
                break;
            };
            e = m.object().get_inner_expression();
        }
        Ok(captures)
    }

    /// Reports what the code at `span` and the helpers that it calls read
    /// from the enclosing frame. A constant scalar is copied into the code
    /// and needs no frame.
    fn frame_captures(&mut self, f: &Frame, file: &str, span: Span) -> Result<Captures> {
        let symbols = self.graph.callback_symbols(file, span)?;
        let helpers = symbols
            .iter()
            .filter_map(|key| Some((key.0.as_str(), self.graph.helper(key)?.span())));
        let mut captures = Captures::Nothing;
        for (file, span) in std::iter::once((file, span)).chain(helpers) {
            let calls = (file.to_owned(), span.start, 0)..(file.to_owned(), span.end, 0);
            for (call, callee, _) in self.graph.facts.calls.range(calls).map(|(_, call)| call) {
                let Ty::Author(name) = callee else { continue };
                captures = captures.max(match name.as_str() {
                    "members" | "myRole" => Captures::Inputs,
                    "isReady" | "isRefused" | "isSyncing" | "isUnavailable"
                        if file == f.file && self.tests_wish_or_member(f, call) =>
                    {
                        Captures::Computed
                    }
                    _ => Captures::Nothing,
                });
            }
        }
        Ok(symbols
            .iter()
            .filter(|key| {
                !self.graph.initializer(key).is_some_and(|init| {
                    matches!(
                        init,
                        Expression::NumericLiteral(_)
                            | Expression::BigIntLiteral(_)
                            | Expression::BooleanLiteral(_)
                            | Expression::StringLiteral(_)
                    )
                })
            })
            .filter_map(|key| f.env.get(key))
            .map(|binding| f.captures(binding))
            .fold(captures, Captures::max))
    }

    /// Whether an availability test names a wished input, or a member of an
    /// instance. Only the function evaluator receives what such a test reads.
    fn tests_wish_or_member(&self, f: &Frame, call: &'a CallExpression<'a>) -> bool {
        let mut argument = call.arguments.first().and_then(Argument::as_expression);
        let mut member = false;
        while let Some(e) = argument.map(Expression::get_inner_expression) {
            if let Some(Binding::Field(name)) = self.binding(f, e) {
                let input = self.state.get(&name).map(|slot| slot.input);
                return member || input.is_some_and(|id| self.plan.inputs[&id].wish.is_some());
            }
            argument = e.as_member_expression().map(|m| m.object());
            member = argument.is_some_and(|object| {
                matches!(
                    self.graph.checked(&f.file, object.span()),
                    Ok(Ty::Instance(_))
                )
            });
        }
        false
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
        // XSPACE-37. An upgrade refuses a new order for an output that another
        // instance reads. Installed plans calculate an ordered reduction beside
        // other work of the pattern body in one function, which has no order.
        let ordered = |(kind, _): &(&str, _)| matches!(*kind, "sort" | "slice" | "reverse");
        if !frame.block.instructions.is_empty() && stages.iter().any(ordered) {
            return Ok(false);
        }
        // Local arrays and computed sources use the function evaluator.
        let Some(Binding::Field(collection)) = self.binding(frame, source) else {
            return Ok(false);
        };
        let Some(slot) = self.state.get(&collection).filter(|s| s.field.is_none()) else {
            return Ok(false);
        };
        // Reading a field by reference costs a lookup in the store. A count
        // takes references all the same, because whole rows would reach the
        // memory limit of the query after a few thousand wide rows. A
        // comparator is part of the order that an upgrade must keep, and
        // installed plans compare whole rows.
        let mut by_reference = reduction && stages.iter().all(|(kind, _)| *kind != "sort");
        // A stage holds one expression over its row, or over two for an order.
        // The function evaluator takes a callback with an index, with an
        // optional parameter or with more than one statement.
        for (kind, c) in &stages {
            if matches!(*kind, "slice" | "reverse") {
                continue;
            }
            let Ok((module, body)) = self.graph.resolved_callback(&frame.file, c) else {
                return Ok(false);
            };
            let parameters = &body.params.items;
            let refuse = |message| self.graph.error(&module, c.span, "PLAN-61", message);
            if let Some(param) = parameters.iter().find(|p| p.initializer.is_some()) {
                return Err(self.graph.error(
                    &module,
                    param.span,
                    "PLAN-61",
                    "A function over stored rows gets a row for each parameter. Leave out \
                     the default or the `?`. A field can have a default, as in \
                     `({ size = 1 }) => …`.",
                ));
            }
            if *kind == "sort" && parameters.len() != 2 {
                return Err(refuse("use a comparator with two parameters"));
            }
            if parameters.iter().any(|p| p.optional)
                || parameters.len() > if *kind == "sort" { 2 } else { 1 }
                || body.body.statements.len() != 1
                || body.returned().is_none()
            {
                return Ok(false);
            }
            by_reference |= !self.graph.reads_only_fields(&module, &body);
        }
        // Each stage below sees only its row. The function evaluator gives a
        // callback the bindings of the pattern body.
        let relation = slot.relation;
        if self.output_captures(frame, expression)? != Captures::Nothing {
            return Ok(false);
        }
        if terminal == "count" {
            self.notice_total(frame, source, expression.span());
        }
        let mut frame = frame.clone_with_budget(self.graph.budget)?;
        // The function evaluator takes a bound that the query cannot, and it
        // needs a frame that no stage has used.
        let mut bounded = Bounded::default();
        let mut slices = vec![];
        for (_, c) in stages.iter().rev().filter(|(kind, _)| *kind == "slice") {
            let Some(bounds) = self.slice_bounds(&frame, c, &mut bounded)? else {
                return Ok(false);
            };
            slices.push(bounds);
        }
        let mut slices = slices.into_iter();
        let rel = &self.plan.relations[&relation];
        let (existence, dynamic) = (
            rel.policies.existence,
            rel.policies.declared_floor != rel.policies.write_ceiling,
        );
        let row_type = match rel.row_type {
            row_type if by_reference => self.ty(TypeDef::Reference {
                kind: RefKind::RowRef { row_type },
            }),
            row_type => row_type,
        };
        let query = QueryId(id);
        let mut nodes = vec![QueryNode {
            row_type,
            operator: Operator::Scan { relation },
        }];
        let mut edge = QueryEdge {
            node: NodeId(0),
            row_type,
        };
        let mut membership =
            Trace::from([self.influence(&frame, &collection, source.span(), existence, dynamic)]);
        membership.extend(bounded.trace);
        let mut fields = Map::new();
        let file = frame.file.clone();
        let parameters = bounded.parameters;
        let mut inputs = bounded.inputs;
        inputs.insert(ViewInput::Relation { relation });
        let mut bounds = Map::new();
        let mut id_for_stage = frame.id;
        let mut projected_value = None;
        for (kind, c) in stages.into_iter().rev() {
            self.graph.budget.charge(&file, 64 + membership.len())?;
            let node = NodeId(nodes.len() as u32);
            if matches!(kind, "slice" | "reverse") {
                let (arguments, labels) = match kind {
                    "slice" => slices.next().expect("one entry for each slice"),
                    _ => Default::default(),
                };
                let mut arguments = arguments.into_iter();
                bounds.insert(node, labels);
                let spec = if kind == "reverse" {
                    self.reverse_window()
                } else {
                    self.window(arguments.next(), arguments.next())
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
            // A callback may leave out a row that it does not use.
            let count = if kind == "sort" { 2 } else { 1 };
            let rows = Vec::from_iter((0..count).map(|_| stage.param(row_type)));
            for (p, row) in body.params.items.iter().zip(rows) {
                self.bind_value(&mut stage, &p.pattern, row)
                    .map_err(|error| self.locate(&module, p.span, error))?;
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
                // A reference to the row exports each of its columns.
                if !self.graph.reads_only_fields(&module, &body) && self.holds(value.ty, row_type) {
                    let whole = self.row_influences(&stage, relation, result.span());
                    value.trace.extend(whole);
                }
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
