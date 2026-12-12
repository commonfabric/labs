//! Preserves input row identity through scalar maps and optional filters.
use super::*;

impl<'a> Lower<'a, '_> {
    pub(super) fn mapped(
        &mut self,
        mut frame: Frame,
        call: &'a CallExpression<'a>,
        name: &str,
        view: ViewId,
        id: u32,
    ) -> Result<()> {
        let receiver = call
            .callee
            .as_member_expression()
            .ok_or_else(|| frame.fail("use collection.map"))?
            .object();
        let (source, filter) = if let Expression::CallExpression(c) =
            receiver.get_inner_expression()
            && matches!(self.graph.operation(&frame.file,c)?,Ty::Method(_,method) if method=="filter")
        {
            (
                c.callee
                    .as_member_expression()
                    .ok_or_else(|| frame.fail("use collection.filter"))?
                    .object(),
                Some(c.as_ref()),
            )
        } else {
            (receiver, None)
        };
        let Some(Binding::Field(collection)) = self.binding(&frame, source) else {
            return Err(frame.fail("map a bound collection"));
        };
        let relation = self
            .state
            .get(&collection)
            .filter(|s| s.field.is_none())
            .ok_or_else(|| frame.fail("expected a collection"))?
            .relation;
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
        frame = Frame::empty(&file, frame.id, true);
        for (index, c) in filter.into_iter().chain([call]).enumerate() {
            let is_filter = filter.is_some() && index == 0;
            let body = self.graph.callback(&file, c)?;
            let [p] = body.params.items.as_slice() else {
                return Err(frame.fail("use one row parameter"));
            };
            if p.initializer.is_some() || body.body.statements.len() != 1 {
                return Err(frame.fail("return a single row expression"));
            }
            frame.param(row_type);
            frame.bind(&p.pattern, Binding::Row(relation))?;
            let result = body
                .returned()
                .ok_or_else(|| frame.fail("return a scalar row projection"))?;
            let value = self.expr(&mut frame, result)?;
            let node = NodeId(nodes.len() as u32);
            if is_filter {
                membership.extend(value.trace);
                frame.block.exit = Exit::Return {
                    value: Some(value.id),
                };
                let predicate = self.finish(frame, value.ty, false)?;
                nodes.push(QueryNode {
                    row_type,
                    operator: Operator::Filter {
                        from: edge,
                        predicate,
                    },
                });
                edge = QueryEdge { node, row_type };
                frame = self.frame(&file, true);
            } else {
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
                    site: frame.site(),
                    name: format!("output {name}"),
                    at: self.graph.error(&file, c.span, "D18", "query output"),
                    value: value.trace,
                    branch: membership,
                    ceiling: vec![],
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
                frame.block.exit = Exit::Return {
                    value: Some(row.id),
                };
                let function = self.finish(frame, projected, false)?;
                nodes.push(QueryNode {
                    row_type: projected,
                    operator: Operator::Map {
                        from: edge,
                        function,
                        sub_key: None,
                    },
                });
                edge = QueryEdge {
                    node,
                    row_type: projected,
                };
                break;
            }
        }
        let mut membership = vec![LabelExpr::Existence { relation }];
        for (i, def) in nodes.iter().enumerate() {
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
            if let Operator::Filter { predicate, .. } = def.operator {
                membership.extend(reads(predicate));
            }
            if let TypeDef::Row { fields } = &self.plan.types[def.row_type.0 as usize] {
                for &field in fields.keys() {
                    let label = if let Operator::Map { function, .. } = def.operator {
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
        let inputs = Set::from([ViewInput::Relation { relation }]);
        let row_type = edge.row_type;
        self.plan.queries.insert(
            query,
            QueryDef {
                parameters: vec![],
                nodes,
                output: edge,
                viewer_dependent: false,
                inputs: inputs.clone(),
                identity: ElementIdentity::Input { from: NodeId(0) },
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
            "The mapped output scans the collection.",
        );
        Ok(())
    }
}
