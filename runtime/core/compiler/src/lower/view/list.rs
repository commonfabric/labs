//! Keeps a list's scan identity through filtering, sorting, windows, search
//! and the final projection of item holes and event arguments.
use super::*;

struct Pipeline {
    nodes: Vec<QueryNode>,
    inputs: Set<ViewInput>,
    parameters: Vec<Parameter>,
    scans: Map<RelationId, QueryEdge>,
    trace: Trace,
}

impl Pipeline {
    fn add(&mut self, row_type: TypeId, operator: Operator) -> QueryEdge {
        let node = NodeId(self.nodes.len() as u32);
        self.nodes.push(QueryNode { row_type, operator });
        QueryEdge { node, row_type }
    }

    fn scan(&mut self, relation: RelationId, ty: TypeId) -> QueryEdge {
        if let Some(edge) = self.scans.get(&relation) {
            return edge.clone();
        }
        self.inputs.insert(ViewInput::Relation { relation });
        let edge = self.add(ty, Operator::Scan { relation });
        self.scans.insert(relation, edge.clone());
        edge
    }

    fn parameter(&mut self, p: &Parameter) -> QueryArgument {
        if !self.parameters.contains(p) {
            self.parameters.push(p.clone());
        }
        QueryArgument::Parameter { id: p.id }
    }
}

impl Frame {
    /// Appends the item parameter before existing instructions and shifts
    /// their result slots. Nested blocks retain their own numbering.
    pub(super) fn item_parameter(&mut self, ty: TypeId) -> Result<Value> {
        let at = self.block.parameters.len();
        let shift = |v: &mut ValueId| {
            if v.0 as usize >= at {
                v.0 += 1
            }
        };
        for ins in &mut self.block.instructions {
            operands(&mut ins.operation, shift)?
        }
        for b in self.env.values_mut() {
            if let Binding::Local(v) = b {
                shift(&mut v.id)
            }
        }
        self.types.insert(at, ty);
        self.block.parameters.push(ty);
        Ok(Value {
            id: ValueId(at as u32),
            ty,
            trace: Trace::new(),
        })
    }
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

    fn list_argument(
        &mut self,
        pipe: &mut Pipeline,
        e: &'a Expression<'a>,
    ) -> Result<QueryArgument> {
        let (base, params) = self.projection.as_ref().unwrap();
        let name = match self.binding(base, e) {
            Some(Binding::Field(n)) => Some(n),
            Some(Binding::Local(v)) => base
                .slots
                .iter()
                .find(|(_, slot)| slot.id == v.id)
                .map(|(n, _)| n.clone()),
            _ => None,
        };
        if let Some(name) = name {
            let slot = &self.state[&name];
            let p = &params[base.slots[&name].id.0 as usize];
            pipe.inputs.insert(ViewInput::Binding { input: slot.input });
            let def = &self.plan.relations[&slot.relation].fields
                [&slot.field.ok_or_else(|| base.fail("expected a scalar"))?];
            pipe.trace.insert(self.influence(
                base,
                &name,
                e.span(),
                def.floor,
                def.write_ceiling.is_some(),
            ));
            return Ok(pipe.parameter(p));
        }
        if let Expression::NumericLiteral(n) = e.get_inner_expression() {
            let ty = self.ty(TypeDef::Number);
            return Ok(QueryArgument::Constant {
                id: self.constant(
                    ty,
                    Literal::Number {
                        value: Number::new(n.value),
                    },
                ),
            });
        }
        Err(base.fail("use an input or literal list argument"))
    }

    fn list_source(
        &mut self,
        pipe: &mut Pipeline,
        e: &'a Expression<'a>,
        depth: usize,
    ) -> Result<QueryEdge> {
        let (base, _) = self.projection.as_ref().unwrap();
        if depth > 64 {
            return Err(base.fail("list pipeline too deep"));
        }
        let file = base.file.clone();
        if let Some(Binding::Field(name)) = self.binding(base, e) {
            let slot = &self.state[&name];
            let TypeDef::Array { element } = self.plan.types[base.slots[&name].ty.0 as usize]
            else {
                return Err(base.fail("expected collection"));
            };
            let rel = &self.plan.relations[&slot.relation];
            pipe.trace.insert(self.influence(
                base,
                &name,
                e.span(),
                rel.policies.existence,
                rel.policies.write_ceiling != rel.policies.declared_floor,
            ));
            return Ok(pipe.scan(slot.relation, element));
        }
        if let Expression::Identifier(id) = e.get_inner_expression()
            && let Some(key) = self.graph.symbol(&file, id)
            && let Some(init) = self.graph.initializer(&key)
        {
            return self.list_source(pipe, init, depth + 1);
        }
        let Expression::CallExpression(c) = e.get_inner_expression() else {
            return Err(base.fail("expected a list pipeline"));
        };
        let args = c
            .arguments
            .iter()
            .map(|a| {
                a.as_expression()
                    .ok_or_else(|| base.fail("expected arguments"))
            })
            .collect::<Result<Vec<_>>>()?;
        match self.graph.operation(&file, c)?.clone() {
            Ty::Method(_, name) => {
                let source = c
                    .callee
                    .as_member_expression()
                    .ok_or_else(|| base.fail("expected array method"))?
                    .object();
                let from = self.list_source(pipe, source, depth + 1)?;
                match name.as_str() {
                    "filter" | "map" => self.project(pipe, from, c, None),
                    "slice" => {
                        let mut bounds = args
                            .iter()
                            .map(|e| self.list_argument(pipe, e))
                            .collect::<Result<Vec<_>>>()?
                            .into_iter();
                        let spec = self.window(bounds.next(), bounds.next());
                        Ok(pipe.add(from.row_type, Operator::Window { from, spec }))
                    }
                    "toSorted" => {
                        let [comparator] = args.as_slice() else {
                            return Err(Error::error(
                                &file,
                                "PLAN-61",
                                "provide a sorting comparator",
                            ));
                        };
                        let (compare, trace) =
                            self.comparator(&file, comparator, from.row_type, None)?;
                        pipe.trace.extend(trace);
                        Ok(pipe.add(from.row_type, Operator::Sort { from, compare }))
                    }
                    _ => Err(Error::error(&file, "PLAN-61", "unsupported list stage")),
                }
            }
            Ty::Author(name) if name == "searchText" => {
                let from = self.list_source(pipe, args[0], depth + 1)?;
                let target = self.list_argument(pipe, args[1])?;
                let mut f = self.frame(&file, true);
                let rows = f.param(self.ty(TypeDef::Array {
                    element: from.row_type,
                }));
                let text = f.param(self.ty(TypeDef::String));
                let ranks = self.rank(&mut f, c, rows, text, true)?;
                pipe.trace.extend(ranks.trace);
                f.block.exit = Exit::Return {
                    value: Some(ranks.id),
                };
                let function = self.finish(f, ranks.ty, false)?;
                let ty = self.scalar(&self.graph.checked(&file, c.span)?.clone())?;
                let TypeDef::Array { element } = self.plan.types[ty.0 as usize] else {
                    return Err(Error::error(&file, "PLAN-61", "expected search hits"));
                };
                Ok(pipe.add(
                    element,
                    Operator::RecomputedSearch {
                        from,
                        target,
                        function,
                        direction: Direction::Descending,
                    },
                ))
            }
            _ => Err(base.fail("unsupported list source")),
        }
    }

    fn project(
        &mut self,
        pipe: &mut Pipeline,
        from: QueryEdge,
        c: &'a CallExpression<'a>,
        item: Option<(ViewId, TemplateId)>,
    ) -> Result<QueryEdge> {
        let (base, params) = self.projection.as_ref().unwrap();
        self.graph
            .budget
            .charge(&base.file, 64 * (base.types.len() + base.env.len()))?;
        let mut f = base.clone();
        let params = params.clone();
        self.fork_projection(&mut f);
        let row = f.item_parameter(from.row_type)?;
        let arg = c
            .arguments
            .first()
            .and_then(Argument::as_expression)
            .ok_or_else(|| f.fail("missing callback"))?;
        let filter = matches!(self.graph.operation(&f.file,c)?,Ty::Method(_,n) if n=="filter");
        let value = if let Some((view, template)) = item {
            let body = self.graph.callback(&f.file, c)?;
            let [param] = body.params.items.as_slice() else {
                return Err(f.fail("use one item parameter"));
            };
            self.bind_value(&mut f, &param.pattern, row.clone())?;
            for st in &body.body.statements[..body.body.statements.len() - 1] {
                self.statement(&mut f, st)?
            }
            let mut projection = Projection::new(view);
            projection.item = true;
            f.branch.extend(pipe.trace.iter().cloned());
            let root = self.template_root(&mut f, &mut projection, body.returned())?;
            self.install_template(template, root, &mut projection);
            let fields = projection
                .values
                .iter()
                .map(|(id, v)| (*id, field_type(v.ty)))
                .collect();
            let ty = self.ty(TypeDef::Row { fields });
            let vs = projection
                .values
                .into_iter()
                .map(|(_, v)| v)
                .collect::<Vec<_>>();
            self.value_record(&mut f, ty, &vs)
        } else {
            self.callback_value(&mut f, arg, row.clone())?
        };
        pipe.trace.extend(value.trace);
        f.block.exit = Exit::Return {
            value: Some(value.id),
        };
        let live = compact_block(&mut f.block, Some(row.id))?;
        let mut sources = vec![];
        let mut arguments = vec![];
        for param in &params {
            if !live.contains_key(&ValueId(param.id.0)) {
                continue;
            }
            match param.source {
                ParameterSource::Input { input } => {
                    let slot = self.state.values().find(|s| s.input == input).unwrap();
                    if slot.field.is_none() {
                        let TypeDef::Array { element } = self.plan.types[param.ty.0 as usize]
                        else {
                            unreachable!()
                        };
                        sources.push(pipe.scan(slot.relation, element));
                        continue;
                    }
                    pipe.inputs.insert(ViewInput::Binding { input });
                }
                ParameterSource::Viewer => {
                    pipe.inputs.insert(ViewInput::Viewer);
                }
                ParameterSource::CurrentDate => {
                    pipe.inputs.insert(ViewInput::CurrentDate);
                }
                _ => return Err(f.fail("unsupported list parameter")),
            }
            arguments.push(pipe.parameter(param));
        }
        let function = self.finish(f, value.ty, false)?;
        let ty = if filter { from.row_type } else { value.ty };
        if item.is_none() && sources.is_empty() && arguments.is_empty() && !filter {
            return Ok(pipe.add(
                ty,
                Operator::Map {
                    from,
                    function,
                    sub_key: None,
                },
            ));
        }
        Ok(pipe.add(
            ty,
            Operator::Project {
                from,
                sources,
                arguments,
                function,
                filter,
                first: false,
            },
        ))
    }

    pub(super) fn list(
        &mut self,
        f: &mut Frame,
        p: &mut Projection,
        c: &'a CallExpression<'a>,
    ) -> Result<TemplateNode> {
        let path = &self.lists[&(f.file.clone(), c.span.start)];
        let view = ViewId(self.lock.views.active[path]);
        let template = TemplateId(self.lock.templates.active[path]);
        let source = c
            .callee
            .as_member_expression()
            .ok_or_else(|| f.fail("expected a mapped list"))?
            .object();
        p.nodes += 1;
        // A literal tuple has a fixed child count and captures the enclosing
        // item. Each child still computes its own event and attribute values.
        if let Expression::Identifier(id) = source
            && let Some(key) = self.graph.symbol(&f.file, id)
            && let Some(Expression::ArrayExpression(a)) = self.graph.initializer(&key)
        {
            let body = self.graph.callback(&f.file, c)?;
            let [param] = body.params.items.as_slice() else {
                return Err(f.fail("expected one callback parameter"));
            };
            let values = self.expr(f, source)?;
            let TypeDef::Array { element } = self.plan.types[values.ty.0 as usize] else {
                return Err(f.fail("expected an array"));
            };
            let mut children = vec![];
            for i in 0..a.elements.len() {
                let index = self.literal(f, TypeDef::Int, Literal::Int { value: i as i64 });
                let v = f.push(
                    element,
                    Operation::ArrayGet {
                        array: values.id,
                        index: index.id,
                        out_of_range: OutOfRange::Fault,
                    },
                    values.trace.clone(),
                );
                self.bind_value(f, &param.pattern, v)?;
                for st in &body.body.statements[..body.body.statements.len() - 1] {
                    self.statement(f, st)?
                }
                children.push(self.template_root(f, p, body.returned())?);
            }
            return Ok(TemplateNode::Fragment { children });
        }
        let mut pipe = Pipeline {
            nodes: vec![],
            inputs: Set::new(),
            parameters: vec![],
            scans: Map::new(),
            trace: Trace::new(),
        };
        let from = self.list_source(&mut pipe, source, 0)?;
        let output = self.project(&mut pipe, from, c, Some((view, template)))?;
        let query = QueryId(view.0);
        let mut last = None;
        for (i, n) in pipe.nodes.iter().enumerate() {
            let node = NodeId(i as u32);
            if let TypeDef::Row { fields } = &self.plan.types[n.row_type.0 as usize] {
                for &field in fields.keys() {
                    self.plan.labels.insert(
                        LabelTarget::OperatorColumn { query, node, field },
                        LabelExpr::Dynamic,
                    );
                }
            }
            self.plan.labels.insert(
                LabelTarget::ElementExistence { query, node },
                LabelExpr::Dynamic,
            );
            self.plan.labels.insert(
                LabelTarget::ElementOrder { query, node },
                LabelExpr::Dynamic,
            );
            let function = match n.operator {
                Operator::Project { function, .. }
                | Operator::Map { function, .. }
                | Operator::RecomputedSearch { function, .. } => function,
                Operator::Sort { compare, .. } => compare,
                _ => continue,
            };
            let fun = &self.plan.functions[function.0 as usize];
            pipe.inputs.extend(
                fun.effects
                    .reads
                    .relations
                    .iter()
                    .map(|&relation| ViewInput::Relation { relation }),
            );
            last = Some(InstructionSite {
                function,
                block_path: vec![],
                instruction: (fun.body.instructions.len() - 1) as u32,
            });
        }
        self.sinks.push(Sink {
            destination: Trace::new(),
            site: last.unwrap(),
            at: self.graph.error(&f.file, c.span, "D18", "list"),
            name: format!("list {}", view.0),
            value: pipe.trace,
            branch: f.branch.clone(),
            ceiling: vec![],
            dynamic: true,
        });
        let key = ElementIdentity::Input { from: NodeId(0) };
        let inputs = pipe.inputs;
        self.plan.views.insert(
            view,
            ViewDef {
                query,
                row_type: output.row_type,
                demand: Demand::Maintained,
                inputs: inputs.clone(),
                template: Some(template),
                kept: None,
                label: LabelExpr::Dynamic,
            },
        );
        self.plan.queries.insert(
            query,
            QueryDef {
                parameters: pipe.parameters,
                nodes: pipe.nodes,
                output,
                viewer_dependent: inputs.contains(&ViewInput::Viewer),
                inputs,
                identity: key.clone(),
                row_set_mode: RowSetMode::Strict,
                evaluation: Evaluation::Recompute,
                guards: vec![],
            },
        );
        Ok(TemplateNode::List {
            view,
            window: self.window(None, None),
            item: template,
            key,
        })
    }
}
