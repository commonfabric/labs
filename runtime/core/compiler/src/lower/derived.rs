//! Lowers a repeatable request to a parameterized view, demand rule and stored
//! response. The effect, rule and relation share the locked relation number.

use super::*;
use effects::{RequestProjection, Response};

impl Lower<'_, '_> {
    pub(super) fn member_scan(
        &mut self,
        file: &str,
        element: TypeId,
        reference: Option<(QueryArgument, TypeId)>,
    ) -> Result<Operator> {
        let mut f = self.frame(file, true);
        let ty = self.ty(TypeDef::Array { element });
        let mut arguments = vec![];
        let mut args = vec![];
        if let Some((arg, target)) = reference {
            arguments.push(arg);
            args.push(f.param(target).id);
        }
        let value = f.push(
            ty,
            Operation::Library {
                op: LibraryOpId::SPACE_MEMBERS,
                arguments: args,
                regex: None,
            },
            Trace::new(),
        );
        f.block.exit = Exit::Return {
            value: Some(value.id),
        };
        let function = self.finish(f, ty, false)?;
        Ok(Operator::ApplyWithArguments {
            sources: vec![],
            function,
            arguments,
            site: SiteId([0; 32]),
        })
    }

    /// A member insertion passes the columns declared by the handler.
    pub(super) fn member_rule(&mut self, frame: &Frame, handler: HandlerId) -> Result<()> {
        let row_type = self.plan.handlers[&handler].argument_row_type;
        let id = u32::MAX - handler.0;
        let query = QueryId(id);
        if self.plan.rules.contains_key(&RuleId(id)) || self.plan.queries.contains_key(&query) {
            return Err(frame.fail("declare a member handler only once"));
        }
        let operator = self.member_scan(&frame.file, row_type, None)?;
        self.plan.queries.insert(
            query,
            QueryDef {
                nodes: vec![QueryNode { row_type, operator }],
                output: QueryEdge {
                    node: NodeId(0),
                    row_type,
                },
                parameters: vec![],
                guards: vec![],
                viewer_dependent: true,
                inputs: [ViewInput::Viewer].into(),
                identity: ElementIdentity::Input { from: NodeId(0) },
                row_set_mode: RowSetMode::Strict,
                evaluation: Evaluation::Recompute,
            },
        );
        self.plan.rules.insert(
            RuleId(id),
            RuleDef {
                query,
                handler,
                trigger: RuleTrigger::Change,
                principal: RulePrincipal::InstanceOwner,
                mode: RuleMode::EveryOccurrence,
                budget: RuleBudget {
                    fuel: 1_000_000,
                    effects: 0,
                    interval_seconds: 1,
                },
            },
        );
        Ok(())
    }

    pub(super) fn derived_request(
        &mut self,
        frame: &Frame,
        span: Span,
        sink: &str,
        payload: &Value,
        interval: i64,
        response: Response,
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
        let dialog = matches!(response, Response::Dialog { .. });
        let embedding = matches!(response, Response::Embedding);
        let query = QueryId(view.0);
        let bytes = self.ty(TypeDef::Bytes);
        let int = self.ty(TypeDef::Int);
        let file = &frame.file;

        // The rule template computes SHA-256 after resolving the sink binding.
        // Its digest is a caller parameter alongside the evaluated payload.
        let types = if embedding {
            vec![payload.ty, bytes, int]
        } else {
            vec![payload.ty, int]
        };
        let row_type = self.ty(TypeDef::Row {
            fields: types
                .iter()
                .enumerate()
                .map(|(i, &ty)| (FieldId(i as u32), field_type(ty)))
                .collect(),
        });
        let mut request = self.frame(file, true);
        let values = types
            .iter()
            .map(|&ty| request.param(ty))
            .collect::<Vec<_>>();
        let row = self.value_record(&mut request, row_type, &values);
        request.block.exit = Exit::Return {
            value: Some(row.id),
        };
        let request = self.finish(request, row_type, false)?;

        let mut projection = self.frame(file, true);
        let RequestProjection {
            values: arguments,
            mut nodes,
            sources,
            parameters,
            inputs,
        } = if embedding {
            RequestProjection {
                values: types.iter().map(|&ty| projection.param(ty).id).collect(),
                nodes: vec![],
                sources: vec![],
                parameters: types[..2]
                    .iter()
                    .enumerate()
                    .map(|(i, &ty)| Parameter {
                        id: ParameterId(i as u32),
                        ty,
                        source: ParameterSource::Caller,
                    })
                    .collect(),
                inputs: Set::new(),
            }
        } else {
            self.request_projection(frame, payload, &mut projection, int)?
        };
        // Compaction retains the payload and its guards, including reads
        // through helpers that the source checker cannot see.
        if parameters.iter().any(|p| {
            matches!(p.source, ParameterSource::Input { input }
            if self.plan.inputs[&input].scope == Some(Scope::PerSession))
        }) {
            return Err(self.graph.error(
                file,
                span,
                "CLIENT-56",
                crate::Diagnostic::SESSION_REQUEST,
            ));
        }
        let row = projection.push(
            row_type,
            Operation::Call {
                function: request,
                arguments,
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
        let mut args = parameters
            .iter()
            .map(|p| QueryArgument::Parameter { id: p.id })
            .collect::<Vec<_>>();
        args.push(QueryArgument::Constant { id: freshness });
        let node = NodeId(nodes.len() as u32);
        nodes.push(QueryNode {
            row_type,
            operator: Operator::ApplyWithArguments {
                sources,
                function,
                site,
                arguments: args,
            },
        });
        self.plan.queries.insert(
            query,
            QueryDef {
                parameters,
                nodes,
                output: QueryEdge { node, row_type },
                viewer_dependent: inputs.contains(&ViewInput::Viewer),
                inputs: inputs.clone(),
                identity: ElementIdentity::Untraced,
                row_set_mode: RowSetMode::Strict,
                evaluation: Evaluation::Recompute,
                guards: vec![],
            },
        );
        let mut inputs = inputs;
        if let Response::Dialog { input, .. } = response {
            inputs.insert(ViewInput::Binding { input });
        }
        inputs.insert(ViewInput::Relation {
            relation: RelationId(id),
        });
        self.plan.views.insert(
            view,
            ViewDef {
                query,
                row_type,
                demand: Demand::Cold,
                inputs,
                kept: None,
                template: None,
                label: LabelExpr::Dynamic,
            },
        );
        let (output, max) = match response {
            Response::Embedding => (None, 64),
            Response::Dialog { input, max } => (Some(self.plan.inputs[&input].ty), max),
            Response::Typed { output, max } => (Some(output), max),
        };
        let response = self.response_relation(RelationId(id), bytes, int, output, dialog);
        let mut receive = self.frame(file, false);
        let settled = receive.param(response);
        self.sinks.push(Sink {
            write: false,
            membership: false,
            observes_replaced: false,
            direct: None,
            site: receive.site(),
            name: format!("response from {sink}"),
            at: self.graph.error(file, span, "D18", "response"),
            value: Trace::from([self.influence(&receive, sink, span, None, true)]),
            branch: Trace::new(),
            earlier: Rc::default(),
            destination: Trace::new(),
            ceiling: vec![],
            writers: None,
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
                repeatable: !dialog,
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
        )?;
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
                trigger: if dialog {
                    RuleTrigger::Change
                } else {
                    RuleTrigger::Demand { view }
                },
                handler,
                principal: RulePrincipal::InstalledBy,
                mode: RuleMode::LatestState,
                budget: RuleBudget {
                    fuel: 1_000_000,
                    effects: max,
                    interval_seconds: 1,
                },
            },
        );
        Ok(())
    }

    pub(super) fn internal_handler(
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
    pub(super) fn response_relation(
        &mut self,
        relation: RelationId,
        bytes: TypeId,
        int: TypeId,
        output: Option<TypeId>,
        dialog: bool,
    ) -> TypeId {
        let mut fields: PlanTable<_, _> = if dialog {
            vec![
                int, int, int, bytes, int, bytes, bytes, bytes, bytes, int, int, bytes,
            ]
        } else {
            vec![
                bytes, bytes, bytes, int, int, bytes, int, bytes, int, int, bytes,
            ]
        }
        .into_iter()
        .enumerate()
        .map(|(i, ty)| {
            (
                FieldId(i as u32),
                FieldDef {
                    ty: FieldType {
                        optional: i >= if dialog { 5 } else { 9 },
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
        if let Some(ty) = output {
            fields.insert(
                FieldId(fields.len() as u32),
                FieldDef {
                    ty: FieldType {
                        optional: true,
                        ..field_type(ty)
                    },
                    nested_path: None,
                    storage: StorageClass::Column,
                    default: None,
                    floor: None,
                    write_ceiling: None,
                },
            );
        }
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
