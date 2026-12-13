//! Lowers a repeatable request to a parameterized view, demand rule and stored
//! response. The effect, rule and relation share the locked relation number.

use super::*;

impl Lower<'_, '_> {
    pub(super) fn derived_request(
        &mut self,
        frame: &Frame,
        span: Span,
        sink: &str,
        payload: &Value,
        interval: i64,
    ) -> Result<()> {
        let Some(path) = self.sites.get(&(frame.file.clone(), span.start)) else {
            return Err(self.graph.error(
                &frame.file,
                span,
                "EFFECT-21",
                "Declare the request in the derived pattern body",
            ));
        };
        let id = self.lock.relations.active[path];
        let effect = EffectId(id);
        if self.plan.effects.contains_key(&effect) {
            return Ok(());
        }
        let site = self
            .lock
            .site_id(path)
            .map_err(|_| frame.fail("missing request site"))?;
        let handler = HandlerId(self.lock.handlers.active[path]);
        let receiver = HandlerId(self.lock.handlers.active[&format!("{path}/receive")]);
        let view = ViewId(self.lock.views.active[path]);
        let query = QueryId(view.0);
        let bytes = self.ty(TypeDef::Bytes);
        let int = self.ty(TypeDef::Int);
        let file = &frame.file;

        // The rule template computes SHA-256 after resolving the sink binding.
        // Its digest is a caller parameter alongside the evaluated payload.
        let types = [payload.ty, bytes, int];
        let row_type = self.ty(TypeDef::Row {
            fields: types
                .iter()
                .enumerate()
                .map(|(i, &ty)| (FieldId(i as u32), field_type(ty)))
                .collect(),
        });
        let mut request = self.frame(file, true);
        let values = types.map(|ty| request.param(ty));
        let row = self.value_record(&mut request, row_type, &values);
        request.block.exit = Exit::Return {
            value: Some(row.id),
        };
        let request = self.finish(request, row_type, false)?;

        let mut projection = self.frame(file, true);
        let arguments = types.map(|ty| projection.param(ty).id);
        let row = projection.push(
            row_type,
            Operation::Call {
                function: request,
                arguments: arguments.into(),
            },
            Trace::new(),
        );
        let array = self.ty(TypeDef::Array { element: row_type });
        let rows = projection.push(
            array,
            Operation::ArrayNew {
                elements: vec![row.id],
            },
            Trace::new(),
        );
        projection.block.exit = Exit::Return {
            value: Some(rows.id),
        };
        let function = self.finish(projection, array, false)?;
        let freshness = self.constant(int, Literal::Int { value: interval });
        let operator = Operator::ApplyWithArguments {
            sources: vec![],
            function,
            site,
            arguments: vec![
                QueryArgument::Parameter { id: ParameterId(0) },
                QueryArgument::Parameter { id: ParameterId(1) },
                QueryArgument::Constant { id: freshness },
            ],
        };
        self.plan.queries.insert(
            query,
            QueryDef {
                parameters: types[..2]
                    .iter()
                    .enumerate()
                    .map(|(i, &ty)| Parameter {
                        id: ParameterId(i as u32),
                        ty,
                        source: ParameterSource::Caller,
                    })
                    .collect(),
                nodes: vec![QueryNode { row_type, operator }],
                output: QueryEdge {
                    node: NodeId(0),
                    row_type,
                },
                viewer_dependent: false,
                inputs: Default::default(),
                identity: ElementIdentity::Untraced,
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
                demand: Demand::Cold,
                inputs: [ViewInput::Relation {
                    relation: RelationId(id),
                }]
                .into(),
                kept: None,
                template: None,
                label: LabelExpr::Dynamic,
            },
        );
        let response = self.response_relation(RelationId(id), bytes, int);
        let mut receive = self.frame(file, false);
        let settled = receive.param(response);
        self.sinks.push(Sink {
            site: receive.site(),
            name: format!("response from {sink}"),
            at: self.graph.error(file, span, "D18", "response"),
            value: Trace::from([self.influence(&receive, sink, span, None, true)]),
            branch: Trace::new(),
            destination: Trace::new(),
            ceiling: vec![],
            dynamic: true,
        });
        let published = receive.push(
            response,
            Operation::Copy { value: settled.id },
            Trace::new(),
        );
        receive.block.exit = Exit::Return {
            value: Some(published.id),
        };
        self.internal_handler(receiver, receive, response, response)?;
        self.plan.effects.insert(
            effect,
            EffectDef {
                sink: Text::from(sink),
                request,
                response,
                repeatable: true,
                receiver,
                request_label: LabelExpr::Dynamic,
            },
        );
        self.plan
            .labels
            .insert(LabelTarget::EffectRequest { effect }, LabelExpr::Dynamic);

        let mut dispatch = self.frame(file, false);
        let argument = dispatch.param(row_type);
        dispatch.branch = frame.branch.clone();
        let destination = self.influence(&dispatch, sink, span, None, true);
        let flow = self.sink(
            &dispatch,
            span,
            sink,
            payload.trace.clone(),
            &RelationPolicies::default(),
            None,
        );
        flow.name = format!("request to {sink}");
        flow.dynamic = true;
        flow.destination.insert(destination);
        dispatch.effect(Operation::Enqueue {
            effect,
            request: argument.id,
        });
        let unit = self.ty(TypeDef::Unit);
        self.internal_handler(handler, dispatch, row_type, unit)?;
        self.plan.rules.insert(
            RuleId(id),
            RuleDef {
                query,
                trigger: RuleTrigger::Demand { view },
                handler,
                principal: RulePrincipal::InstalledBy,
                mode: RuleMode::LatestState,
                budget: RuleBudget {
                    fuel: 1_000_000,
                    effects: 64,
                    interval_seconds: 1,
                },
            },
        );
        Ok(())
    }

    fn internal_handler(
        &mut self,
        id: HandlerId,
        frame: Frame,
        argument_row_type: TypeId,
        result: TypeId,
    ) -> Result<()> {
        let function = self.finish(frame, result, true)?;
        self.plan.handlers.insert(
            id,
            HandlerDef {
                function,
                argument_row_type,
                result,
                state: Default::default(),
                exported_verb: None,
                bound: false,
                effects: self.plan.functions[function.0 as usize].effects.clone(),
            },
        );
        Ok(())
    }

    // Internal slots follow the executor's response layout. The first five
    // columns are the composite key used to mint the row identity.
    fn response_relation(&mut self, relation: RelationId, bytes: TypeId, int: TypeId) -> TypeId {
        let fields: PlanTable<_, _> = [
            bytes, bytes, bytes, int, int, bytes, int, bytes, int, int, bytes,
        ]
        .into_iter()
        .enumerate()
        .map(|(i, ty)| {
            (
                FieldId(i as u32),
                FieldDef {
                    ty: FieldType {
                        optional: i >= 9,
                        ..field_type(ty)
                    },
                    nested_path: None,
                    storage: StorageClass::Column,
                    default: None,
                    floor: None,
                    write_ceiling: None,
                },
            )
        })
        .collect();
        let row_type = self.ty(TypeDef::Row {
            fields: fields.iter().map(|(&k, v)| (k, v.ty.clone())).collect(),
        });
        self.plan.relations.insert(
            relation,
            RelationDef {
                row_type,
                kind: RowKind::Record,
                scope: Scope::PerSpace,
                fields,
                owner_column: None,
                policies: Default::default(),
                allow_skip: false,
                indexes: Default::default(),
                source: RelationSource::Stored,
            },
        );
        row_type
    }
}
