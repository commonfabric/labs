//! Keeps a list's scan identity through filtering, sorting, windows, search
//! and the final projection of item holes and event arguments.
use super::*;
use crate::{
    frontend::member_of,
    lower::{search::Ranker, sites::path_in},
};
mod indexed;

pub(super) struct CollectionRows {
    owned: bool,
    search: bool,
    equality: bool,
}

#[derive(Clone, Default)]
struct Pipeline {
    unsafe_replay: Option<(Span, &'static str)>,
    skip: Option<NodeId>,
    nodes: Vec<QueryNode>,
    inputs: Set<ViewInput>,
    parameters: Vec<Parameter>,
    scans: Map<(RelationId, TypeId), QueryEdge>,
    // Only a strict JSX list can reuse an earlier stage as a captured array.
    aliases: Option<Map<Key, QueryEdge>>,
    trace: Trace,
    ready: Set<InputId>,
    wishes: Set<String>,
    guards: Vec<GuardedInput>,
    /// The inputs whose availability a stage tests. Rows reach the other stages
    /// although such an input has no value, so these get the reason as well.
    tested: Set<InputId>,
}

pub(super) struct PipelineOutput {
    pub nodes: Vec<QueryNode>,
    pub inputs: Set<ViewInput>,
    pub parameters: Vec<Parameter>,
    pub guards: Vec<GuardedInput>,
    pub edge: QueryEdge,
    pub value: Value,
    pub mapped: bool,
    pub window: Option<Window>,
    pub untraced: bool,
    pub collection_type: Option<TypeId>,
}

impl Pipeline {
    fn add(&mut self, row_type: TypeId, operator: Operator) -> QueryEdge {
        let node = NodeId(self.nodes.len() as u32);
        self.nodes.push(QueryNode { row_type, operator });
        QueryEdge { node, row_type }
    }

    /// Shares one scan of a relation between its readers. The scan that omits
    /// withheld rows stays apart, because a count in the list's callback needs
    /// every row.
    fn scan(&mut self, relation: RelationId, ty: TypeId) -> QueryEdge {
        if let Some(edge) = self.scans.get(&(relation, ty))
            && Some(edge.node) != self.skip
        {
            return edge.clone();
        }
        self.inputs.insert(ViewInput::Relation { relation });
        let edge = self.add(ty, Operator::Scan { relation });
        self.scans.insert((relation, ty), edge.clone());
        edge
    }

    fn parameter(&mut self, p: &Parameter) -> QueryArgument {
        if !self.parameters.contains(p) {
            self.parameters.push(p.clone());
        }
        QueryArgument::Parameter { id: p.id }
    }

    /// Adds inputs whose availability a new stage tests, and gives the reason of
    /// a missing one to the stages before it.
    fn test_inputs(&mut self, inputs: Vec<InputId>) {
        let known = self.tested.len();
        self.tested.extend(inputs);
        if self.tested.len() == known {
            return;
        }
        let missing = |id| {
            self.parameters.iter().any(|p| {
                p.id == id
                    && matches!(p.source, ParameterSource::Input { input }
                        if self.tested.contains(&input))
            })
        };
        for node in &mut self.nodes {
            if let Operator::Project {
                function,
                arguments,
                ..
            } = &mut node.operator
            {
                let shared = QueryArgument::shared_function(arguments);
                for argument in arguments {
                    if let QueryArgument::Parameter { id } = *argument
                        && missing(id)
                    {
                        let consumers = shared.into_iter().chain([*function]);
                        self.guards.extend(consumers.map(|consumer| GuardedInput {
                            parameter: id,
                            path: vec![],
                            consumer,
                        }));
                        *argument = QueryArgument::GuardedParameter {
                            id,
                            path: vec![],
                            available: false,
                        };
                    }
                }
            }
        }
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
                shift(&mut std::rc::Rc::make_mut(v).id);
            }
        }
        self.types.insert(at, ty);
        self.block.parameters.push(ty);
        Ok(Value {
            id: ValueId(at as u32),
            ty,
            trace: Trace::new(),
            allocations: Default::default(),
        })
    }
}

/// Whether `e` is `[]`.
fn empty(e: &Expression) -> bool {
    matches!(e.get_inner_expression(), Expression::ArrayExpression(a) if a.elements.is_empty())
}

/// The list that `e` gives where an instance is there, if it gives no rows
/// otherwise. A query reads no rows from the list of an absent instance, so the
/// test adds nothing: `s.topic && s.topic.items`, `s.topic?.items ?? []` or
/// `s.topic === undefined ? [] : s.topic.items`. `text` is the source.
fn list_if_present<'e, 'a>(e: &'e Expression<'a>, text: &str) -> Option<&'e Expression<'a>> {
    let written = |e: &Expression| {
        let span = e.get_inner_expression().span();
        text.get(span.start as usize..span.end as usize)
    };
    let absent = |e: &Expression| matches!(e.get_inner_expression(), Expression::Identifier(id) if id.name == "undefined");
    let (test, there, list) = match e.get_inner_expression() {
        Expression::LogicalExpression(either) if either.operator.as_str() == "&&" => {
            (&either.left, true, &either.right)
        }
        Expression::LogicalExpression(either) => {
            return empty(&either.right).then_some(&either.left);
        }
        Expression::ConditionalExpression(c) if empty(&c.alternate) => {
            (&c.test, true, &c.consequent)
        }
        Expression::ConditionalExpression(c) if empty(&c.consequent) => {
            (&c.test, false, &c.alternate)
        }
        _ => return None,
    };
    let (tested, present) = match test.get_inner_expression() {
        Expression::BinaryExpression(b) => {
            let present = match b.operator.as_str() {
                "!==" => true,
                "===" => false,
                _ => return None,
            };
            let sides = [(&b.left, &b.right), (&b.right, &b.left)];
            let (tested, _) = sides.into_iter().find(|(_, other)| absent(other))?;
            (tested, present)
        }
        _ => (test, true),
    };
    let (instance, _) = member_of(list)?;
    (present == there && written(tested) == written(instance)).then_some(list)
}

impl<'a> Lower<'a, '_> {
    pub(in crate::lower) fn presence_query(
        &mut self,
        query: QueryId,
        field: FieldUse,
        element: TypeId,
    ) {
        let mut pipe = Pipeline::default();
        pipe.inputs.insert(ViewInput::Relation {
            relation: field.relation,
        });
        let output = pipe.add(element, Operator::Present { field });
        self.pipeline_labels(query, &mut pipe);
        self.plan.queries.insert(
            query,
            QueryDef {
                parameters: vec![],
                nodes: pipe.nodes,
                output,
                viewer_dependent: false,
                inputs: pipe.inputs,
                identity: ElementIdentity::Input { from: NodeId(0) },
                row_set_mode: RowSetMode::Strict,
                evaluation: Evaluation::Recompute,
                guards: vec![],
            },
        );
    }

    pub(in crate::lower) fn private_scan(
        &mut self,
        relation: RelationId,
        element: TypeId,
    ) -> QueryId {
        let query = QueryId(relation.0);
        if !self.plan.queries.contains_key(&query) {
            let mut pipe = Pipeline::default();
            let output = pipe.scan(relation, element);
            self.pipeline_labels(query, &mut pipe);
            self.plan.queries.insert(
                query,
                QueryDef {
                    parameters: vec![],
                    nodes: pipe.nodes,
                    output,
                    viewer_dependent: false,
                    inputs: pipe.inputs,
                    identity: ElementIdentity::Input { from: NodeId(0) },
                    row_set_mode: RowSetMode::Strict,
                    evaluation: Evaluation::Recompute,
                    guards: vec![],
                },
            );
            self.plan
                .interface
                .relation_work
                .insert(relation, work([relation].into()));
        }
        query
    }

    fn list_argument(
        &mut self,
        pipe: &mut Pipeline,
        e: &'a Expression<'a>,
    ) -> Result<QueryArgument> {
        let ProjectionSnapshot { base, params, .. } = self.projection.as_ref().unwrap();
        let (e, negative) = Self::bound_operand(e);
        if !negative
            && let Some(Binding::Local(value)) = self.binding(base, e)
            && let Some(param) = params.get(value.id.0 as usize)
            && param.source == ParameterSource::Caller
        {
            return Ok(pipe.parameter(param));
        }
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
            let arg = pipe.parameter(p);
            if negative {
                return self.negative_bound(&base.file.clone(), p.id);
            }
            return Ok(arg);
        }
        let literal = match e.get_inner_expression() {
            Expression::Identifier(id) => self
                .graph
                .target(&base.file, id)
                .and_then(|key| self.graph.initializer(&key)),
            expr => Some(expr),
        };
        if let Some(Expression::StringLiteral(text)) = literal {
            let ty = self.ty(TypeDef::String);
            return Ok(QueryArgument::Constant {
                id: self.constant(
                    ty,
                    Literal::String {
                        value: crate::frontend::literal(text),
                    },
                ),
            });
        }
        if let Some(Expression::NumericLiteral(n)) = literal {
            let ty = self.ty(TypeDef::Number);
            return Ok(QueryArgument::Constant {
                id: self.constant(
                    ty,
                    Literal::Number {
                        value: Number::new(if negative { -n.value } else { n.value }),
                    },
                ),
            });
        }
        Err(self.graph.error(
            &base.file,
            e.span(),
            "PLAN-61",
            "use an input or literal list argument",
        ))
    }

    fn slice_argument(
        &mut self,
        pipe: &mut Pipeline,
        bound: &'a Expression<'a>,
    ) -> Result<Option<QueryArgument>> {
        if let Ok(argument) = self.list_argument(pipe, bound) {
            return Ok(Some(argument));
        }
        let base = &self.projection.as_ref().unwrap().base;
        let candidate = base.clone_with_budget(self.graph.budget)?;
        match self.computed_bound(candidate, bound, None)? {
            ComputedBound::Snapshot(reason) => {
                pipe.unsafe_replay = Some((bound.span(), reason));
                Ok(None)
            }
            ComputedBound::Query(argument, param, trace) => {
                if let Some(p) = param {
                    if let ParameterSource::Input { input } = p.source {
                        pipe.inputs.insert(ViewInput::Binding { input });
                    }
                    pipe.parameter(&p);
                }
                pipe.trace.extend(trace);
                Ok(Some(argument))
            }
        }
    }

    fn pipeline_labels(&mut self, query: QueryId, pipe: &mut Pipeline) -> Option<InstructionSite> {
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
                Operator::ApplyWithArguments { function, .. }
                | Operator::Project { function, .. }
                | Operator::Map { function, .. }
                | Operator::IndexedSearch { function, .. }
                | Operator::RecomputedSearch { function, .. } => function,
                Operator::FirstRows { key, .. } => key,
                Operator::Sort { compare, .. } => compare,
                _ => continue,
            };
            if let Operator::Project { arguments, .. } = &n.operator
                && let Some(function) = QueryArgument::shared_function(arguments)
            {
                let reads = &self.plan.functions[function.0 as usize].effects.reads;
                for nested in &reads.queries {
                    pipe.inputs
                        .extend(self.plan.queries[nested].inputs.iter().cloned());
                }
                pipe.inputs.extend(
                    reads
                        .relations
                        .iter()
                        .map(|&relation| ViewInput::Relation { relation }),
                );
            }
            let fun = &self.plan.functions[function.0 as usize];
            for nested in &fun.effects.reads.queries {
                pipe.inputs
                    .extend(self.plan.queries[nested].inputs.iter().cloned());
            }
            pipe.inputs.extend(
                fun.effects
                    .reads
                    .relations
                    .iter()
                    .map(|&relation| ViewInput::Relation { relation }),
            );
            for nested in &fun.effects.reads.queries {
                pipe.inputs
                    .extend(self.plan.queries[nested].inputs.iter().cloned());
            }
            last = fun
                .body
                .instructions
                .len()
                .checked_sub(1)
                .map(|i| InstructionSite {
                    function,
                    block_path: vec![],
                    instruction: i as u32,
                });
        }
        last
    }

    /// Recognizes a direct stored key by its callback binding. Computed keys
    /// and non-input targets keep the general ranker.
    fn vector_window(
        &mut self,
        pipe: &mut Pipeline,
        e: &'a Expression<'a>,
    ) -> Result<Option<QueryEdge>> {
        let Some(ProjectionSnapshot { base, .. }) = self.projection.as_ref() else {
            return Ok(None);
        };
        let Expression::CallExpression(slice) = e.get_inner_expression() else {
            return Ok(None);
        };
        if !matches!(self.graph.operation(&base.file,slice)?, Ty::Method(_,n) if n=="slice")
            || slice.arguments.len() != 2
        {
            return Ok(None);
        }
        let Some(Expression::CallExpression(search)) = slice
            .callee
            .as_member_expression()
            .map(|m| m.object().get_inner_expression())
        else {
            return Ok(None);
        };
        if !matches!(self.graph.operation(&base.file,search)?,Ty::Author(n) if n=="nearest") {
            return Ok(None);
        }
        let arg = |i: usize| {
            search
                .arguments
                .get(i)?
                .as_expression()
                .map(Expression::get_inner_expression)
        };
        let (Some(rows), Some(key), Some(target)) = (arg(0), arg(1), arg(2)) else {
            return Ok(None);
        };
        let Some(Expression::StaticMemberExpression(key)) = self.direct_key(&base.file, key) else {
            return Ok(None);
        };
        let Some(Binding::Field(name)) = self.binding(base, rows) else {
            return Ok(None);
        };
        let slot = &self.state[&name];
        let relation = slot.relation;
        let rel = &self.plan.relations[&relation];
        let row_type = rel.row_type;
        let Some(&column) = self.lock.fields[&relation.0]
            .active
            .get(key.property.name.as_str())
        else {
            return Ok(None);
        };
        let field = FieldId(column);
        let def = &rel.fields[&field];
        let Some(Binding::Field(goal)) = self.binding(base, target) else {
            return Ok(None);
        };
        let vector = base.slots[&goal].ty;
        if slot.field.is_some()
            || def.ty.optional
            || def.ty.ty != vector
            || !matches!(
                self.plan.types[vector.0 as usize],
                TypeDef::Vector {
                    source: VectorSource::Numbers
                }
            )
        {
            return Ok(None);
        }
        let metric = self.vector_metric(base, search)?;
        let Some(path) = self.sites.get(&(base.file.clone(), search.span.start)) else {
            return Ok(None);
        };
        let index = SearchIndexId(self.lock.derived_sites.active[path]);
        let site = self
            .lock
            .site_id(path)
            .map_err(|_| base.fail("missing vector index site"))?;
        pipe.trace.insert(self.influence(
            base,
            &name,
            rows.span(),
            rel.policies.existence,
            rel.policies.write_ceiling != rel.policies.declared_floor,
        ));
        pipe.trace.insert(self.influence(
            base,
            key.property.name.as_str(),
            key.span,
            def.floor,
            def.write_ceiling.is_some(),
        ));
        let file = base.file.clone();
        let mut bounds = Vec::new();
        for a in &slice.arguments {
            let Some(bound) = a.as_expression() else {
                return Ok(None);
            };
            let Ok(argument) = self.list_argument(pipe, bound) else {
                return Ok(None);
            };
            bounds.push(argument);
        }
        let target = self.list_argument(pipe, target)?;
        self.plan
            .relations
            .get_mut(&relation)
            .unwrap()
            .indexes
            .insert(
                index,
                IndexDef::Vector {
                    site,
                    key: field,
                    metric: metric.clone(),
                    filter: None,
                },
            );
        let from = pipe.scan(relation, row_type);
        let from = pipe.add(
            row_type,
            Operator::Nearest {
                from,
                index,
                target: target.clone(),
            },
        );
        let mut bounds = bounds.into_iter();
        let spec = self.window(bounds.next(), bounds.next());
        let from = pipe.add(row_type, Operator::Window { from, spec });

        let (hit, function) = self.project_hit(&file, row_type, field, vector, metric)?;
        Ok(Some(pipe.add(
            hit,
            Operator::Project {
                from,
                sources: vec![],
                arguments: vec![target],
                function,
                filter: false,
                first: false,
            },
        )))
    }

    // Nearest retains row identity and distance order. Only the selected
    // rows need an authored hit record and its numeric distance.
    fn project_hit(
        &mut self,
        file: &str,
        row_type: TypeId,
        field: FieldId,
        vector: TypeId,
        metric: Metric,
    ) -> Result<(TypeId, FunctionId)> {
        let number = self.ty(TypeDef::Number);
        let hit = self.record_type(
            vec!["distance".into(), "row".into()],
            [(0, field_type(number)), (1, field_type(row_type))].into(),
        );
        let mut f = self.frame(file, true);
        let goal = f.param(vector);
        let row = f.param(row_type);
        let key = f.push(
            vector,
            Operation::RowGet { row: row.id, field },
            Trace::new(),
        );
        let distance = f.push(
            number,
            Operation::Distance {
                left: key.id,
                right: goal.id,
                metric,
            },
            Trace::new(),
        );
        let result = self.value_record(&mut f, hit, &[distance, row]);
        f.block.exit = Exit::Return {
            value: Some(result.id),
        };
        Ok((hit, self.finish(f, hit, false)?))
    }

    // A row projection supplies a single item to an inline callback.
    // Named callbacks and callbacks that need an index or array run on the snapshot.
    pub(in crate::lower) fn row_callback(call: &'a CallExpression<'a>) -> Option<Body<'a>> {
        let [arg] = call.arguments.as_slice() else {
            return None;
        };
        let Expression::ArrowFunctionExpression(cb) = arg.as_expression()?.get_inner_expression()
        else {
            return None;
        };
        let body = Body::arrow(cb);
        if body.params.items.len() > 1
            || body.params.rest.is_some()
            || body
                .params
                .items
                .iter()
                .any(|p| p.initializer.is_some() || p.optional)
        {
            return None;
        }
        body.returned()?;
        Some(body)
    }

    fn takes_one_row(call: &'a CallExpression<'a>) -> bool {
        Self::row_callback(call).is_some_and(|body| body.params.items.len() == 1)
    }

    // Array snapshots and indexed callbacks keep their array semantics.
    // Only an expression rooted in keyed inputs can become a union query.
    fn keyed_source(
        &mut self,
        f: &Frame,
        e: &'a Expression<'a>,
        depth: usize,
    ) -> Result<Option<bool>> {
        if depth > 64 {
            return Err(f.fail("list pipeline too deep"));
        }
        self.graph.budget.charge(&f.file, 64)?;
        if let Some(Binding::Field(name)) = self.binding(f, e) {
            return Ok(self
                .state
                .get(&name)
                .filter(|s| s.field.is_none())
                .map(|_| false));
        }
        let mut inputs = Vec::new();
        let union = match e.get_inner_expression() {
            Expression::Identifier(id) => {
                let Some(init) = self
                    .graph
                    .symbol(&f.file, id)
                    .and_then(|key| self.graph.initializer(&key))
                else {
                    return Ok(None);
                };
                return self.keyed_source(f, init, depth + 1);
            }
            Expression::ArrayExpression(a) => {
                for el in &a.elements {
                    let ArrayExpressionElement::SpreadElement(s) = el else {
                        return Ok(None);
                    };
                    inputs.push(&s.argument);
                }
                !inputs.is_empty()
            }
            Expression::CallExpression(c) => {
                let method = match self.graph.operation(&f.file, c)? {
                    Ty::Author(name) if name == "members" || name == "present" => {
                        return Ok(Some(true));
                    }
                    Ty::Method(_, method) => method,
                    _ => return Ok(None),
                };
                let Some(m) = c.callee.as_member_expression() else {
                    return Ok(None);
                };
                inputs.push(m.object());
                match method.as_str() {
                    "concat" => {
                        for arg in &c.arguments {
                            let Some(arg) = arg.as_expression() else {
                                return Ok(None);
                            };
                            inputs.push(arg);
                        }
                        true
                    }
                    "filter" | "map" => {
                        if !Self::takes_one_row(c) {
                            return Ok(None);
                        }
                        false
                    }
                    "slice" | "toSorted" | "toReversed" => false,
                    _ => return Ok(None),
                }
            }
            _ => return Ok(None),
        };
        let mut found = union;
        for input in inputs {
            let Some(nested) = self.keyed_source(f, input, depth + 1)? else {
                return Ok(None);
            };
            found |= nested;
        }
        Ok(Some(found))
    }

    fn pipeline_arguments(
        &self,
        pipe: &mut Pipeline,
        f: &Frame,
        params: &[Parameter],
        live: &Map<ValueId, ValueId>,
        guards: &Set<ValueId>,
        mut sources: Vec<QueryEdge>,
    ) -> Result<(Vec<QueryEdge>, Vec<QueryArgument>)> {
        let prefix = sources.len() as u32;
        prune(&mut sources, live);
        let mut arguments = vec![];
        let types = &self.projection.as_ref().unwrap().base.types;
        let is_wrapper = |param: &Parameter| {
            let ty = types[param.id.0 as usize];
            matches!(self.plan.types[ty.0 as usize], TypeDef::Available { .. })
        };
        let is_live = |param: &&Parameter| live.contains_key(&ValueId(prefix + param.id.0));
        // The inputs whose availability the callback itself tests. It then handles
        // that the value is missing.
        let mut tested = vec![];
        for param in params.iter().filter(is_live) {
            if let ParameterSource::Input { input } = param.source
                && is_wrapper(param)
                && !guards.contains(&ValueId(param.id.0))
            {
                tested.push(input);
            }
        }
        pipe.test_inputs(tested);
        for param in params.iter().filter(is_live) {
            let wrapper = is_wrapper(param);
            let mut guarded = guards.contains(&ValueId(param.id.0));
            if let ParameterSource::Input { input } = param.source
                && pipe.tested.contains(&input)
            {
                pipe.inputs.insert(ViewInput::Binding { input });
                guarded = true;
            }
            if guarded {
                pipe.parameter(param);
                pipe.guards.push(GuardedInput {
                    parameter: param.id,
                    path: vec![],
                    consumer: f.id,
                });
                arguments.push(QueryArgument::GuardedParameter {
                    id: param.id,
                    path: vec![],
                    available: wrapper,
                });
                continue;
            }
            match param.source {
                ParameterSource::Input { input } => {
                    // The rows of a wished list are not stored in this instance.
                    if let Some(slot) = self.state.values().find(|s| s.input == input)
                        && slot.field.is_none()
                        && self.plan.inputs[&input].wish.is_none()
                    {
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
                ParameterSource::TimeBucket { seconds } => {
                    pipe.inputs.insert(ViewInput::TimeBucket { seconds });
                }
                ParameterSource::Caller => {}
                _ => return Err(f.fail("unsupported list parameter")),
            }
            arguments.push(pipe.parameter(param));
        }
        Ok((sources, arguments))
    }

    fn list_alias(&self, file: &str, e: &'a Expression<'a>) -> Option<(Key, &'a Expression<'a>)> {
        let Expression::Identifier(id) = e.get_inner_expression() else {
            return None;
        };
        let key = self.graph.symbol(file, id)?;
        let init = self.graph.initializer(&key)?;
        Some((key, init))
    }

    pub(super) fn list_initializer(
        &self,
        file: &str,
        mut e: &'a Expression<'a>,
    ) -> &'a Expression<'a> {
        for _ in 0..64 {
            let Some((_, init)) = self.list_alias(file, e) else {
                break;
            };
            e = init;
        }
        e.get_inner_expression()
    }

    /// The field of the state that `e` stands for, as `s.mine`, or a constant with
    /// this value.
    fn state_field(&self, f: &Frame, e: &'a Expression<'a>) -> Option<String> {
        let source = self.list_initializer(&f.file, e);
        for e in [e, source] {
            if let Some(Binding::Field(name)) = self.binding(f, e) {
                return Some(name);
            }
        }
        // `const { mine } = s` copies the value of the field.
        let Expression::Identifier(id) = source else {
            return None;
        };
        let (file, symbol) = self.graph.symbol(&f.file, id)?;
        let from = self.graph.sources[file.as_str()].taken.get(&symbol);
        let from = from.filter(|v| !v.each && v.kind == VariableDeclarationKind::Const)?;
        let whole = matches!(self.binding(f, from.value), Some(Binding::State));
        let path = whole.then(|| path_in(from.pattern, symbol))??;
        Some(path.strip_prefix('.')?.to_owned())
    }

    // Evaluate a captured array and its lookup tables once. Sorting and slicing
    // consume the resulting records as query rows, outside the function.
    fn guarded_source(
        &mut self,
        pipe: &mut Pipeline,
        source: &'a Expression<'a>,
        guard: &'a Expression<'a>,
        path: &str,
    ) -> Result<QueryEdge> {
        let ProjectionSnapshot { base, params, .. } = self.projection.as_ref().unwrap();
        self.graph.budget.charge(
            &base.file,
            64 * (base.types.len() + base.env.len() + base.block.instructions.len()),
        )?;
        let mut f = base.clone_with_budget(self.graph.budget)?;
        let params = params.clone();
        self.fork_projection(&mut f);
        let start = f.callback_start();
        let test = self.expr(&mut f, guard)?;
        let test = self.truthy(&mut f, test)?;
        let mut yes = self.branch_frame(&f, 0)?;
        let mut no = self.branch_frame(&f, 1)?;
        let value = self.expr(&mut yes, source)?;
        // The bound runs separately and cannot observe writes by the guard or source.
        if yes.wrote_capture(start, self.graph.budget)? {
            pipe.unsafe_replay = Some((source.span(), COLLECTION_MUTATION));
        }
        let TypeDef::Array { element } = self.plan.types[value.ty.0 as usize] else {
            return Err(f.fail("expected an array"));
        };
        pipe.trace.extend(test.trace);
        pipe.trace.extend(value.trace);
        let empty = no.push(
            value.ty,
            Operation::ArrayNew { elements: vec![] },
            Trace::new(),
        );
        let result = f.push(
            value.ty,
            Operation::If {
                condition: test.id,
                yes: Box::new(yes.arm(value.ty, Some(value.id))),
                no: Box::new(no.arm(value.ty, Some(empty.id))),
            },
            Trace::new(),
        );
        f.block.exit = Exit::Return {
            value: Some(result.id),
        };
        let live = compact_block(&self.plan.functions, &mut f.block, None)?;
        let (sources, arguments) =
            self.pipeline_arguments(pipe, &f, &params, &live, &Set::new(), vec![])?;
        let site = self
            .lock
            .site_id(&format!("{path}/apply"))
            .map_err(|_| f.fail("missing projection site"))?;
        let function = self.finish(f, value.ty, false)?;
        Ok(pipe.add(
            element,
            Operator::ApplyWithArguments {
                sources,
                arguments,
                function,
                site,
            },
        ))
    }

    // Only a prefix of a keyed collection exports one record per element.
    // Array snapshots and indexed callbacks retain their array semantics.
    fn output_window(
        &mut self,
        pipe: &mut Pipeline,
        f: &Frame,
        e: &'a Expression<'a>,
        path: &str,
    ) -> Result<Option<(QueryEdge, Window)>> {
        let mut expr = e.get_inner_expression();
        let mut guard = None;
        if let Expression::ConditionalExpression(c) = expr
            && matches!(c.alternate.get_inner_expression(),Expression::ArrayExpression(a) if a.elements.is_empty())
        {
            guard = Some(&c.test);
            expr = self.replay_initializer(pipe, &c.consequent)?;
        }
        let Expression::CallExpression(slice) = expr else {
            return Ok(None);
        };
        if !matches!(self.graph.operation(&f.file,slice)?,Ty::Method(_,n) if n=="slice")
            || !matches!(slice.arguments.as_slice(),[Argument::NumericLiteral(n),_] if n.value==0.)
            || self.keyed_source(f, expr, 0)? != Some(false)
        {
            return Ok(None);
        }
        let Some(end) = slice.arguments[1].as_expression() else {
            return Ok(None);
        };
        let Some(member) = slice.callee.as_member_expression() else {
            return Ok(None);
        };
        let mut source = member.object();
        let mut compare = None;
        if let Expression::CallExpression(sort) = self.list_initializer(&f.file, source)
            && matches!(self.graph.operation(&f.file,sort)?,Ty::Method(_,n) if n=="toSorted")
        {
            let [arg] = sort.arguments.as_slice() else {
                return Ok(None);
            };
            let Some(arg) = arg.as_expression() else {
                return Ok(None);
            };
            self.replay_initializer(pipe, source)?;
            compare = Some(arg);
            let Some(member) = sort.callee.as_member_expression() else {
                return Ok(None);
            };
            source = member.object();
        }
        let mut edge = if let Some(guard) = guard {
            self.guarded_source(pipe, source, guard, path)?
        } else {
            self.list_source(pipe, source, source.span(), 0)?
        };
        // Use the same named record layout for a bare row and a mapped record.
        edge = self.materialize_record(pipe, &f.file, edge, source.span())?;
        // A query evaluates its window even when the guarded source is empty.
        // Keep computed bounds inside the ordinary conditional expression.
        let count = if guard.is_some() {
            let Ok(argument) = self.list_argument(pipe, end) else {
                return Ok(None);
            };
            Some(argument)
        } else {
            self.slice_argument(pipe, end)?
        };
        let mut spec = self.window(None, count);
        if let Some(compare) = compare {
            let (compare, trace) = self.comparator(&f.file, compare, edge.row_type, None)?;
            pipe.trace.extend(trace);
            // Reuse the verifier's exact subtraction check. A computed comparator
            // can observe more than a single field and must remain a Sort.
            if let Some((field, direction)) =
                commonfabric_core_verify::numeric_window_sort(&self.plan, compare, &spec)
                && self.names.contains_key(&edge.row_type)
                && matches!(&self.plan.types[edge.row_type.0 as usize], TypeDef::Record{fields} if fields.get(&field.0).is_some_and(|t|!t.optional))
            {
                spec.order.insert(
                    0,
                    OrderKey {
                        column: OrderColumn::Field { field },
                        direction,
                    },
                );
            } else {
                edge = pipe.add(
                    edge.row_type,
                    Operator::Sort {
                        from: edge,
                        compare,
                    },
                );
            }
        }
        Ok(Some((edge, spec)))
    }

    /// Keep a mapped search or equality in the query pipeline. The source
    /// can seek the caller's key before projecting or sorting the matches.
    pub(super) fn caller_collection(
        &mut self,
        f: &Frame,
        e: &'a Expression<'a>,
        params: &[Parameter],
    ) -> Result<bool> {
        let Expression::CallExpression(map) = e.get_inner_expression() else {
            return Ok(false);
        };
        if !matches!(self.graph.operation(&f.file,map)?,Ty::Method(_,name) if name=="map") {
            return Ok(self.collection_rows(f, e, false)?.is_some());
        }
        let Some(member) = map.callee.as_member_expression() else {
            return Ok(false);
        };
        let source = member.object();
        let Some(rows) = self.collection_rows(f, source, false)? else {
            return Ok(false);
        };
        if !rows.search {
            if !rows.equality || !Self::takes_one_row(map) {
                return Ok(false);
            }
            let mut stage = source;
            while let Expression::CallExpression(call) = stage.get_inner_expression() {
                if matches!(self.graph.operation(&f.file,call)?,Ty::Method(_,name) if name=="filter" || name=="map")
                    && !Self::takes_one_row(call)
                {
                    return Ok(false);
                }
                let Some(member) = call.callee.as_member_expression() else {
                    return Ok(false);
                };
                stage = member.object();
            }
            return Ok(true);
        }
        // Computed search text and indexed callbacks require the scalar evaluator.
        let mut stage = map.as_ref();
        loop {
            match self.graph.operation(&f.file, stage)? {
                Ty::Author(name) if name == "searchText" => {
                    let Some(text) = stage.arguments.get(1).and_then(Argument::as_expression)
                    else {
                        return Ok(false);
                    };
                    return Ok(
                        matches!(self.binding(f,text),Some(Binding::Local(v)) if params.get(v.id.0 as usize).is_some_and(|p|p.source==ParameterSource::Caller)),
                    );
                }
                Ty::Method(_, name) if name == "filter" || name == "map" => {
                    if !Self::takes_one_row(stage) {
                        return Ok(false);
                    }
                }
                Ty::Method(_, name)
                    if name == "slice"
                        && stage
                            .arguments
                            .iter()
                            .all(|a| matches!(a, Argument::NumericLiteral(_))) => {}
                _ => return Ok(false),
            }
            let Some(member) = stage.callee.as_member_expression() else {
                return Ok(false);
            };
            let Expression::CallExpression(previous) = member.object().get_inner_expression()
            else {
                return Ok(false);
            };
            stage = previous;
        }
    }

    /// Recognizes stages that preserve the rows of a stored collection. The
    /// collection itself counts only when `bare` is set.
    pub(super) fn collection_rows(
        &mut self,
        f: &Frame,
        mut e: &'a Expression<'a>,
        bare: bool,
    ) -> Result<Option<CollectionRows>> {
        let mut staged = bare;
        let mut equality = false;
        let mut search = false;
        while let Expression::CallExpression(call) = e.get_inner_expression() {
            if matches!(self.graph.operation(&f.file,call)?,Ty::Author(n) if n=="searchText") {
                let Some(target) = call.arguments.get(1).and_then(Argument::as_expression) else {
                    return Ok(None);
                };
                if !matches!(target.get_inner_expression(), Expression::StringLiteral(_))
                    && !matches!(
                        self.binding(f, target),
                        Some(Binding::Field(_) | Binding::Local(_))
                    )
                    && !matches!(
                        self.list_initializer(&f.file, target),
                        Expression::StringLiteral(_)
                    )
                {
                    return Ok(None);
                }
                e = self.searched_collection(
                    &f.file,
                    call.arguments[0]
                        .as_expression()
                        .ok_or_else(|| f.fail("expected collection"))?,
                );
                staged = true;
                search = true;
                break;
            }
            let Ty::Method(_, method) = self.graph.operation(&f.file, call)? else {
                return Ok(None);
            };
            match method.as_str() {
                "filter" => {
                    let Some(body) = Self::row_callback(call) else {
                        return Ok(None);
                    };
                    // Preserve the field IDs until verification can prove
                    // the exact comparison from the lowered function.
                    equality = body.params.items.first().is_some_and(|item| {
                        let BindingPattern::BindingIdentifier(param) = &item.pattern else {
                            return false;
                        };
                        let Some(Expression::BinaryExpression(test)) =
                            body.returned().map(Expression::get_inner_expression)
                        else {
                            return false;
                        };
                        test.operator.as_str() == "==="
                            && [&test.left, &test.right].iter().any(|side| {
                                matches!(
                                    side.get_inner_expression(),
                                    Expression::StaticMemberExpression(member)
                                        if matches!(
                                            member.object.get_inner_expression(),
                                            Expression::Identifier(id) if id.name == param.name
                                        )
                                )
                            })
                            && [&test.left, &test.right].iter().all(|side| {
                                !matches!(
                                    side.get_inner_expression(),
                                    Expression::CallExpression(_)
                                )
                            })
                    });
                }
                "toSorted" | "slice" | "toReversed" => {}
                _ => return Ok(None),
            }
            let Some(member) = call.callee.as_member_expression() else {
                return Ok(None);
            };
            staged = true;
            e = member.object();
        }
        let Some(Binding::Field(name)) = self.binding(f, e) else {
            return Ok(None);
        };
        let Some(slot) = self.state.get(&name) else {
            return Ok(None);
        };
        let input = &self.plan.inputs[&slot.input];
        Ok((staged && slot.field.is_none()).then_some(CollectionRows {
            owned: input.default.is_some(),
            search,
            equality,
        }))
    }

    /// Assigns the longest keys first so an equality can share an ordered
    /// prefix regardless of the order of the exports (PLAN-101).
    pub(in crate::lower) fn declare_window_indexes(&mut self) {
        let mut reads = self
            .plan
            .queries
            .keys()
            .filter_map(|&id| {
                commonfabric_core_verify::row_lookup(&self.plan, id).map(|read| (id, read))
            })
            .collect::<Vec<_>>();
        reads.sort_by_key(|(_, read)| std::cmp::Reverse(read.keys().len()));
        for (id, read) in reads {
            let relation = read.relation;
            let def = &self.plan.relations[&relation];
            let Some(declared) = read.declares_read(&self.plan, id) else {
                continue;
            };
            let existing = def.indexes.iter().find_map(|(&id, index)| {
                matches!(index,IndexDef::Ordered{keys} if read.accepts(def,keys)).then_some(id)
            });
            let index = existing.unwrap_or_else(|| {
                let keys = read.keys();
                let indexes = &mut self.plan.relations.get_mut(&relation).unwrap().indexes;
                // Keep the field and direction as the ID of a single sort.
                let mut number = read.sort.as_ref().map_or(0, |(field, direction)| {
                    field.0
                        ^ if *direction == Direction::Descending {
                            1 << 31
                        } else {
                            0
                        }
                });
                for test in &read.filter.tests {
                    number = number.rotate_left(13)
                        ^ test.field.0.wrapping_mul(0x9e3779b1)
                        ^ keys.len() as u32;
                }
                while indexes.contains_key(&SearchIndexId(number)) {
                    number = number.wrapping_add(1);
                }
                let index = SearchIndexId(number);
                indexes.insert(index, IndexDef::Ordered { keys });
                index
            });
            if !declared {
                continue;
            }
            self.plan
                .interface
                .index_reads
                .insert(id, IndexRead { relation, index });
        }
    }

    /// Fuses a distinct projection and a first-row aggregate only when
    /// both callbacks name the same stored field and the same collection.
    fn grouped_source(
        &mut self,
        pipe: &mut Pipeline,
        f: &Frame,
        e: &'a Expression<'a>,
        path: &str,
    ) -> Result<Option<QueryEdge>> {
        let file = f.file.as_str();
        let method = |e: &'a Expression<'a>, name: &str| {
            let Expression::CallExpression(c) = self.list_initializer(file, e) else {
                return None;
            };
            if !matches!(self.graph.operation(file,c).ok()?,Ty::Method(_,m) if m==name) {
                return None;
            }
            Some((c.callee.as_member_expression()?.object(), c.as_ref()))
        };
        let slice = method(e, "slice");
        let outer = method(slice.map_or(e, |p| p.0), "toSorted");
        let groups = outer.map_or_else(|| slice.map_or(e, |p| p.0), |p| p.0);
        let map = method(groups, "map");
        let Expression::ArrayExpression(array) =
            self.list_initializer(file, map.map_or(groups, |p| p.0))
        else {
            return Ok(None);
        };
        let [ArrayExpressionElement::SpreadElement(spread)] = array.elements.as_slice() else {
            return Ok(None);
        };
        let Expression::NewExpression(set) = spread.argument.get_inner_expression() else {
            return Ok(None);
        };
        if !matches!(set.callee.get_inner_expression(),Expression::Identifier(id) if id.name=="Set")
            || set.arguments.len() != 1
        {
            return Ok(None);
        }
        let Some((source, projection)) = set.arguments[0]
            .as_expression()
            .and_then(|a| method(a, "map"))
        else {
            return Ok(None);
        };
        let source = self.list_initializer(file, source);
        let Some(Binding::Field(name)) = self.binding(f, source) else {
            return Ok(None);
        };
        let Some(slot) = self.state.get(&name) else {
            return Ok(None);
        };
        if slot.field.is_some() {
            return Ok(None);
        }
        let relation = slot.relation;
        let callback = |call: &'a CallExpression<'a>| {
            let body = self.graph.callback(file, call).ok()?;
            let [param] = body.params.items.as_slice() else {
                return None;
            };
            if body.body.statements.len() != 1 {
                return None;
            }
            Some((
                param.pattern.get_binding_identifier()?.symbol_id.get()?,
                body.returned()?.get_inner_expression(),
            ))
        };
        let symbol = |e: &Expression| {
            let Expression::Identifier(id) = e.get_inner_expression() else {
                return None;
            };
            self.graph.sources[file].refs.get(&id.span.start).copied()
        };
        let Some((item, Expression::StaticMemberExpression(field))) = callback(projection) else {
            return Ok(None);
        };
        if symbol(&field.object) != Some(item) {
            return Ok(None);
        }
        let Some(&number) = self.lock.fields[&relation.0]
            .active
            .get(field.property.name.as_str())
        else {
            return Ok(None);
        };
        let column = FieldId(number);
        let definition = &self.plan.relations[&relation].fields[&column];
        if definition.ty.optional
            || !matches!(
                self.plan.types[definition.ty.ty.0 as usize],
                TypeDef::String
                    | TypeDef::Number
                    | TypeDef::Int
                    | TypeDef::Bool
                    | TypeDef::Enum { .. }
            )
        {
            return Ok(None);
        }
        let inner = if let Some((_, call)) = map {
            let Some((group, Expression::ComputedMemberExpression(first))) = callback(call) else {
                return Ok(None);
            };
            if !matches!(first.expression.get_inner_expression(),Expression::NumericLiteral(n) if n.value==0.)
            {
                return Ok(None);
            }
            let Some((filtered, sort)) = method(&first.object, "toSorted") else {
                return Ok(None);
            };
            let Some((rows, filter)) = method(filtered, "filter") else {
                return Ok(None);
            };
            if !matches!(self.binding(f,self.list_initializer(file,rows)),Some(Binding::Field(other)) if other==name)
            {
                return Ok(None);
            }
            let Some((row, Expression::BinaryExpression(eq))) = callback(filter) else {
                return Ok(None);
            };
            let matches = |a: &Expression, b: &Expression| {
                symbol(b) == Some(group)
                    && matches!(a.get_inner_expression(),Expression::StaticMemberExpression(m) if symbol(&m.object)==Some(row)&&m.property.name==field.property.name)
            };
            if eq.operator.as_str() != "==="
                || !(matches(&eq.left, &eq.right) || matches(&eq.right, &eq.left))
            {
                return Ok(None);
            }
            Some(sort)
        } else {
            None
        };
        // A sort with no comparator orders the values as an array.
        if outer.is_some_and(|(_, sort)| sort.arguments.is_empty())
            || inner.is_some_and(|sort| sort.arguments.is_empty())
        {
            return Ok(None);
        }
        let from = self.list_source(pipe, source, source.span(), 0)?;
        let projected = self.project(pipe, from.clone(), projection, None)?;
        let Some(QueryNode {
            operator: Operator::Map { function: key, .. },
            ..
        }) = pipe.nodes.pop()
        else {
            return Err(f.fail("expected a stored group field"));
        };
        let site = self
            .lock
            .site_id(&format!("{path}/apply"))
            .map_err(|_| f.fail("missing group site"))?;
        let mut comparator = |this: &mut Self, c: &'a CallExpression<'a>, ty| {
            let [arg] = c.arguments.as_slice() else {
                return Err(f.fail("expected comparator"));
            };
            let (compare, trace) = this.comparator(
                file,
                arg.as_expression()
                    .ok_or_else(|| f.fail("expected comparator"))?,
                ty,
                None,
            )?;
            pipe.trace.extend(trace);
            Ok(compare)
        };
        let compare = inner
            .map(|sort| comparator(self, sort, from.row_type))
            .transpose()?;
        let ty = if compare.is_some() {
            from.row_type
        } else {
            projected.row_type
        };
        let order = outer
            .map(|(_, sort)| comparator(self, sort, ty))
            .transpose()?;
        let asc = |column| OrderKey {
            column,
            direction: Direction::Ascending,
        };
        // FirstRows evaluates any valid comparator. Only a single stored
        // numeric rank can also be served by the ordered indexes.
        let suffix = match compare {
            None => Some(vec![
                asc(OrderColumn::InputOrder),
                asc(OrderColumn::RowIdentity),
            ]),
            Some(id) => commonfabric_core_verify::row_field_sort(&self.plan, id)
                .filter(|(r, field, _)| *r == relation && *field != column)
                .map(|(_, field, direction)| {
                    let sorted = commonfabric_core_verify::sorted_window_key(field, direction);
                    self.ordered_index(relation, sorted.clone());
                    sorted
                }),
        };
        if let Some(suffix) = suffix {
            let mut keys = vec![asc(OrderColumn::Field { field: column })];
            keys.extend(suffix);
            self.ordered_index(relation, keys);
        }
        let mut edge = pipe.add(
            ty,
            Operator::FirstRows {
                from,
                key,
                compare,
                site,
            },
        );
        if let Some(compare) = order {
            edge = pipe.add(
                ty,
                Operator::Sort {
                    from: edge,
                    compare,
                },
            );
        }
        if let Some((_, slice)) = slice {
            let mut args = slice
                .arguments
                .iter()
                .map(|a| {
                    self.slice_argument(
                        pipe,
                        a.as_expression()
                            .ok_or_else(|| f.fail("expected a bound"))?,
                    )
                })
                .collect::<Result<Vec<_>>>()?
                .into_iter();
            let spec = self.window(args.next().flatten(), args.next().flatten());
            edge = pipe.add(ty, Operator::Window { from: edge, spec });
        }
        Ok(Some(edge))
    }

    pub(super) fn pipeline_output(
        &mut self,
        f: &mut Frame,
        e: &'a Expression<'a>,
        query: QueryId,
        path: &str,
    ) -> Result<Option<PipelineOutput>> {
        if self.projection.is_none() {
            return Ok(None);
        }
        if !ProjectionEffects::new(&self.plan.functions).can_replace_frame(f) {
            return Ok(None);
        }
        let mut pipe = Pipeline::default();
        let e = self.replay_initializer(&mut pipe, e)?;
        let (window, map, count) = match e.get_inner_expression() {
            Expression::StaticMemberExpression(m) if m.property.name == "length" => {
                (&m.object, None, true)
            }
            Expression::CallExpression(c) if matches!(self.graph.operation(&f.file,c)?,Ty::Method(_,n) if n=="map") =>
            {
                let Some(m) = c.callee.as_member_expression() else {
                    return Ok(None);
                };
                (m.object(), Some(c.as_ref()), false)
            }
            _ => (e, None, false),
        };
        let window = self.replay_initializer(&mut pipe, window)?;
        if pipe.unsafe_replay.is_some() {
            return Ok(None);
        }
        let grouped = self.grouped_source(&mut pipe, f, e, path)?;
        let (grouped, map) = if grouped.is_none() && map.is_some() {
            (self.grouped_source(&mut pipe, f, window, path)?, map)
        } else {
            (grouped, None)
        };
        if let Some(c) = map
            && !Self::takes_one_row(c)
        {
            return Ok(None);
        }
        let mut mapped = map.is_some();
        let mut tail = None;
        let mut collection_type = None;
        // A local collection retains its stored field IDs through the sort.
        // A supplied collection can require the provider's record layout.
        // A query reads the bindings its callbacks capture as parameters. A
        // count has no row to export.
        let captures = !count
            && f.block.instructions.is_empty()
            && (self.contains_request(f, e) || self.output_captures(f, e)?);
        let collection = self
            .collection_rows(f, window, captures && map.is_some())?
            .filter(|source| {
                captures
                    || (!count || source.search)
                        && (map.is_none() || source.equality || source.search)
            });
        let local = collection
            .as_ref()
            .is_some_and(|source| source.owned || source.equality);
        let mut edge = if let Some(edge) = grouped {
            mapped = true;
            if map.is_none()
                && let TypeDef::Reference {
                    kind: RefKind::RowRef { row_type },
                } = self.plan.types[edge.row_type.0 as usize]
            {
                collection_type = Some(row_type);
            }
            edge
        } else if !local && let Some((edge, spec)) = self.output_window(&mut pipe, f, e, path)? {
            mapped = true;
            tail = Some(spec);
            edge
        } else if let Some(edge) = self.vector_window(&mut pipe, window)? {
            edge
        } else if self.keyed_source(f, window, 0)? == Some(true) {
            // A bare union exports one value per row just like an identity map.
            mapped = !count;
            self.list_source(&mut pipe, window, window.span(), 0)?
        } else if collection.is_some() {
            // A bare sort or filter exports the stored columns (PLAN-102).
            // A map that returns a reference still exports that one value.
            mapped = !count;
            let edge = self.list_source(&mut pipe, window, window.span(), 0)?;
            if map.is_none()
                && let TypeDef::Reference {
                    kind: RefKind::RowRef { row_type },
                } = self.plan.types[edge.row_type.0 as usize]
            {
                collection_type = Some(row_type);
            }

            edge
        } else {
            return Ok(None);
        };
        let hit = edge.row_type;
        if let Some(map) = map {
            edge = self.project(&mut pipe, edge, map, None)?;
        }
        if pipe.unsafe_replay.is_some() {
            return Ok(None);
        }
        // Returning the materialized row exposes its columns in addition to
        // the key used to rank it. Scalar projections track their own reads.
        if !count && tail.is_none() {
            for &(relation, row) in pipe.scans.keys() {
                if edge.row_type == hit || edge.row_type == row {
                    let rel = &self.plan.relations[&relation];
                    for (name, id) in &self.lock.fields[&relation.0].active {
                        let column = &rel.fields[&FieldId(*id)];
                        pipe.trace.insert(self.influence(
                            f,
                            name,
                            e.span(),
                            column.floor,
                            column.write_ceiling.is_some(),
                        ));
                    }
                }
            }
        }
        self.pipeline_labels(query, &mut pipe);
        if count {
            self.notice_total(f, window, e.span());
        }
        *f = Frame::empty(&f.file, f.id, true);
        let ty = if mapped {
            edge.row_type
        } else {
            self.ty(TypeDef::Array {
                element: edge.row_type,
            })
        };
        let mut value = f.param(ty);
        if count {
            value = self.array_length(f, value);
        }
        value.trace = pipe.trace;
        let untraced = pipe
            .nodes
            .iter()
            .any(|n| matches!(n.operator, Operator::ApplyWithArguments { .. }));
        Ok(Some(PipelineOutput {
            window: tail,
            untraced,
            nodes: pipe.nodes,
            inputs: pipe.inputs,
            parameters: pipe.parameters,
            guards: pipe.guards,
            edge,
            value,
            mapped,
            collection_type,
        }))
    }

    // The member projection has one output row per handle in source order.
    // Pair them before filtering so a view and its verbs share the same receiver.
    fn members(
        &mut self,
        pipe: &mut Pipeline,
        file: &str,
        input: InputId,
        interface: InterfaceId,
        project: bool,
    ) -> Result<QueryEdge> {
        let instance = self.ty(TypeDef::Reference {
            kind: RefKind::Instance { interface },
        });
        pipe.inputs.insert(ViewInput::Binding { input });
        let from = pipe.add(
            instance,
            Operator::Input {
                input,
                arguments: Map::new(),
            },
        );
        let outputs = self.plan.interface.requires[&interface].outputs.clone();
        if !project || outputs.is_empty() {
            return Ok(from);
        }
        pipe.inputs.insert(ViewInput::Members {
            collection: CollectionSource::Binding { input },
            interface,
        });
        let row = self.ty(TypeDef::Row {
            fields: outputs
                .iter()
                .map(|(id, f)| (FieldId(id.0), f.ty.clone()))
                .collect(),
        });
        let projected = pipe.add(
            row,
            Operator::Members {
                from: from.clone(),
                interface,
            },
        );
        let mut names = vec![String::new()];
        let mut fields = Map::from([(0, field_type(instance))]);
        for field in outputs.values() {
            names.push(
                String::from_utf16(&field.name.current.to_utf16())
                    .map_err(|_| Error::error(file, "PLAN-14", "invalid output name"))?,
            );
            fields.insert(fields.len() as u32, field.ty.clone());
        }
        let pair = TypeId(self.plan.types.len() as u32);
        self.plan.types.push(TypeDef::Record { fields });
        self.names.insert(pair, names);
        self.member_records.insert(pair);
        let mut f = self.frame(file, true);
        let handles = f.param(self.ty(TypeDef::Array { element: instance }));
        let rows = f.param(self.ty(TypeDef::Array { element: row }));
        let ty = self.ty(TypeDef::Array { element: pair });
        let result = f.push(ty, Operation::ArrayNew { elements: vec![] }, Trace::new());
        let result = self
            .iterate_indexed(
                &mut f,
                handles,
                Some(result.clone()),
                |this, inner, item, index| {
                    let value = inner.push(
                        row,
                        Operation::ArrayGet {
                            array: rows.id,
                            index,
                            out_of_range: OutOfRange::Fault,
                        },
                        Trace::new(),
                    );
                    let mut values = vec![item];
                    for (id, field) in &outputs {
                        values.push(inner.push(
                            field.ty.ty,
                            Operation::RowGet {
                                row: value.id,
                                field: FieldId(id.0),
                            },
                            Trace::new(),
                        ));
                    }
                    let record = this.value_record(inner, pair, &values);
                    inner.push(
                        this.ty(TypeDef::Int),
                        Operation::ArrayPush {
                            array: result.id,
                            value: record.id,
                        },
                        Trace::new(),
                    );
                    Ok(Trace::new())
                },
            )?
            .unwrap();
        f.block.exit = Exit::Return {
            value: Some(result.id),
        };
        let function = self.finish(f, ty, false)?;
        Ok(pipe.add(
            pair,
            Operator::Apply {
                sources: vec![from, projected],
                function,
            },
        ))
    }

    /// Evaluates a member snapshot inside the branch that consumes it. Its
    /// rows carry the original handle alongside the projected output fields.
    pub(in crate::lower) fn member_query(
        &mut self,
        file: &str,
        query: QueryId,
        input: InputId,
        interface: InterfaceId,
        project: bool,
    ) -> Result<TypeId> {
        if let Some(def) = self.plan.queries.get(&query) {
            return Ok(def.output.row_type);
        }
        let mut pipe = Pipeline::default();
        let mut output = self.members(&mut pipe, file, input, interface, project)?;
        let element = output.row_type;
        let def = &self.plan.inputs[&input];
        if def.wish.is_some() {
            let ty = def.ty;
            let id = ParameterId(0);
            pipe.parameters.push(Parameter {
                id,
                source: ParameterSource::Input { input },
                ty,
            });
            let mut f = self.frame(file, true);
            let wrapper = f.param(self.ty(TypeDef::Available { value: ty }));
            let row = f.param(element);
            self.require_ready(&mut f, wrapper.id)?;
            f.block.exit = Exit::Return {
                value: Some(row.id),
            };
            let function = self.finish(f, element, false)?;
            pipe.guards.push(GuardedInput {
                parameter: id,
                path: vec![],
                consumer: function,
            });
            output = pipe.add(
                element,
                Operator::Project {
                    from: output,
                    sources: vec![],
                    arguments: vec![QueryArgument::GuardedParameter {
                        id,
                        path: vec![],
                        available: true,
                    }],
                    function,
                    filter: false,
                    first: false,
                },
            );
        }
        self.pipeline_labels(query, &mut pipe);
        self.plan.queries.insert(
            query,
            QueryDef {
                parameters: pipe.parameters,
                nodes: pipe.nodes,
                output,
                viewer_dependent: false,
                inputs: pipe.inputs,
                identity: if project {
                    ElementIdentity::Untraced
                } else {
                    ElementIdentity::Input { from: NodeId(0) }
                },
                row_set_mode: RowSetMode::Strict,
                evaluation: Evaluation::Recompute,
                guards: pipe.guards,
            },
        );
        Ok(element)
    }

    /// Propagates a changed binding instead of returning a stale list row.
    fn require_ready(&mut self, f: &mut Frame, wrapper: ValueId) -> Result<()> {
        let missing = self.wish_guard(f, wrapper, "isUnavailable")?;
        let mut unavailable = self.branch_frame(f, 0)?;
        unavailable.block.exit = Exit::InvalidValue;
        let available = self.branch_frame(f, 1)?;
        f.effect(Operation::If {
            condition: missing.id,
            yes: Box::new(unavailable.into_arm()),
            no: Box::new(available.into_arm()),
        });
        Ok(())
    }

    // Different stored relations have distinct reference types, even
    // when declared with the same fields. Resolve each in its own relation
    // and map the columns to one record layout, retaining the query key.
    fn materialize_record(
        &mut self,
        pipe: &mut Pipeline,
        file: &str,
        edge: QueryEdge,
        span: Span,
    ) -> Result<QueryEdge> {
        if !matches!(
            self.plan.types[edge.row_type.0 as usize],
            TypeDef::Reference {
                kind: RefKind::RowRef { .. }
            }
        ) {
            return Ok(edge);
        }
        let relation = self
            .relation(edge.row_type)
            .map_err(|error| self.locate(file, span, error))?;
        let names: Vec<_> = self.lock.fields[&relation.0]
            .active
            .keys()
            .cloned()
            .collect();
        self.graph.budget.charge(file, 64 * names.len())?;
        let mut f = self.frame(file, true);
        let row = f.param(edge.row_type);
        let values = names
            .iter()
            .map(|name| self.member(&mut f, row.clone(), name, span))
            .collect::<Result<Vec<_>>>()?;
        let fields = values
            .iter()
            .enumerate()
            .map(|(i, v)| (i as u32, self.sparse_field(v.ty)))
            .collect();
        let ty = self.record_type(names, fields);
        let record = self.value_record(&mut f, ty, &values);
        pipe.trace.extend(record.trace);
        f.block.exit = Exit::Return {
            value: Some(record.id),
        };
        let function = self.finish(f, ty, false)?;
        Ok(pipe.add(
            ty,
            Operator::Map {
                from: edge,
                function,
                sub_key: None,
            },
        ))
    }

    fn union(
        &mut self,
        pipe: &mut Pipeline,
        file: &str,
        mut edges: Vec<QueryEdge>,
        span: Span,
    ) -> Result<QueryEdge> {
        if edges
            .windows(2)
            .any(|pair| pair[0].row_type != pair[1].row_type)
        {
            for edge in &mut edges {
                *edge = self.materialize_record(pipe, file, edge.clone(), span)?;
            }
        }
        let Some(first) = edges.first() else {
            return Err(self.plan_error(file, span, "expected a list source"));
        };
        let ty = first.row_type;
        let mut sources = vec![];
        for edge in edges {
            if edge.row_type != ty {
                return Err(self.plan_error(file, span, "use lists with the same row type"));
            }
            if Some(edge.node) != pipe.skip
                && let Operator::Union { sources: nested } =
                    &pipe.nodes[edge.node.0 as usize].operator
            {
                self.graph.budget.charge(file, nested.len())?;
                sources.extend_from_slice(nested);
            } else {
                sources.push(edge);
            }
        }
        Ok(pipe.add(ty, Operator::Union { sources }))
    }

    /// Checks each alias at its own evaluation point, including aliases
    /// that window recognition unwraps before constructing the list source.
    fn replay_initializer(
        &mut self,
        pipe: &mut Pipeline,
        mut e: &'a Expression<'a>,
    ) -> Result<&'a Expression<'a>> {
        let base = &self.projection.as_ref().unwrap().base;
        for _ in 0..64 {
            let Some((key, init)) = self.list_alias(&base.file, e) else {
                break;
            };
            self.graph.budget.charge(&base.file, 64)?;
            if !base.replay_safe(&mut self.graph, &key, init.span())? {
                pipe.unsafe_replay = Some((init.span(), COLLECTION_MUTATION));
            }
            e = init;
        }
        Ok(e.get_inner_expression())
    }

    fn check_list_replay(&self, file: &str, pipe: &Pipeline) -> Result<()> {
        if let Some((span, reason)) = pipe.unsafe_replay {
            return Err(self.plan_error(file, span, reason));
        }
        Ok(())
    }

    /// Reports what the verifier would refuse in a listing, at the list's site.
    fn check_skip(&self, file: &str, site: Span, pipe: &Pipeline) -> Result<()> {
        if pipe.nodes.iter().any(|node| {
            !matches!(
                node.operator,
                Operator::Scan { .. }
                    | Operator::Window { .. }
                    | Operator::Project { .. }
                    | Operator::Map { .. }
                    | Operator::Filter { .. }
                    | Operator::Sort { .. }
            )
        }) {
            return Err(self.plan_error(
                file,
                site,
                "combine listWithSkip only with filter, toSorted, toReversed, slice and map",
            ));
        }
        for input in &pipe.inputs {
            if let ViewInput::Relation { relation }
            | ViewInput::ThroughField {
                target: relation, ..
            }
            | ViewInput::BindingRelation { relation, .. } = input
                && !self.plan.relations[relation].allow_skip
                && self.plan.response_field(RuleId(relation.0)).is_none()
            {
                let name = self
                    .lock
                    .relations
                    .active
                    .iter()
                    .find(|(_, id)| **id == relation.0)
                    .and_then(|(path, _)| path.rsplit(['.', '/']).next())
                    .unwrap_or("the collection");
                return Err(self.plan_error(
                    file,
                    site,
                    format!(
                        "a list with listWithSkip needs `AllowListingSkip<T>` on every \
                         collection that it reads: declare `{name}` with it"
                    ),
                ));
            }
        }
        Ok(())
    }

    /// What to write instead of listing `e` in this place, if `e` is a list of an
    /// instance. `None` for an instance that a call gives, such as a part, because
    /// a page cannot pass that to a pattern.
    fn list_of_instance(&self, file: &str, e: &'a Expression<'a>) -> Option<String> {
        let (object, list) = member_of(e)?;
        let instance = object.get_inner_expression().span();
        let checked = self.graph.checked(file, instance).ok()?.present();
        let Ty::Instance(_) = &checked else {
            return None;
        };
        let named = std::iter::successors(Some(object), |e| Some(member_of(e)?.0)).last()?;
        if !matches!(named.get_inner_expression(), Expression::Identifier(_))
            || matches!(
                self.list_initializer(file, object),
                Expression::CallExpression(_)
            )
        {
            return None;
        }
        let source = self.graph.sources[file].program.source_text;
        let instance = source.get(instance.start as usize..instance.end as usize)?;
        let guard = match checked.fields()?.get(list)?.ty {
            Ty::Optional(_) | Ty::Nullable(_) => format!("topic.{list} && "),
            _ => String::new(),
        };
        Some(format!(
            "A page cannot list `{list}` of the instance `{instance}` in this place. Put the list \
             into a pattern that takes the instance as its argument, as in \
             `<Items topic={{{instance}}} />` with `const Items = pattern(({{ topic }}: \
             PatternState<{{ topic: Topic }}>) => ({{ [UI]: <ul>{{{guard}topic.{list}.map(…)}}</ul> \
             }}))`. If the instance can be absent, write `{instance} && ` before `<Items`"
        ))
    }

    // Keep the query site through aliases. A constant can be declared far
    // from the map that needs row identity.
    fn list_source(
        &mut self,
        pipe: &mut Pipeline,
        e: &'a Expression<'a>,
        site: Span,
        depth: usize,
    ) -> Result<QueryEdge> {
        let base = &self.projection.as_ref().unwrap().base;
        self.graph.budget.charge(&base.file, 64)?;
        let alias = pipe
            .aliases
            .as_ref()
            .and_then(|_| self.list_alias(&base.file, e));
        let e = self.replay_initializer(pipe, e)?;
        let edge = self.list_stage(pipe, e, site, depth)?;
        if let Some((key, _)) = alias
            && let Some(aliases) = &mut pipe.aliases
            && let TypeDef::Record { fields } = &self.plan.types[edge.row_type.0 as usize]
        {
            // A row reference or a mutable collection carries more than its fields.
            self.graph.budget.charge(&key.0, fields.len())?;
            if fields.values().all(|field| {
                !field.optional
                    && field.requires_integrity.is_none()
                    && matches!(
                        self.plan.types[field.ty.0 as usize],
                        TypeDef::String
                            | TypeDef::Bool
                            | TypeDef::Number
                            | TypeDef::Int
                            | TypeDef::Enum { .. }
                    )
            }) {
                aliases.insert(key, edge.clone());
            }
        }
        Ok(edge)
    }

    fn list_wish(
        &self,
        pipe: &mut Pipeline,
        file: &str,
        site: Span,
        name: &str,
        input: InputId,
    ) -> Result<()> {
        if self.plan.inputs[&input].wish.is_some() {
            if !pipe.ready.contains(&input) {
                return Err(self.plan_error(
                    file,
                    site,
                    "handle refusal before reading a wished collection",
                ));
            }
            pipe.wishes.insert(name.to_owned());
        }
        Ok(())
    }

    fn list_stage(
        &mut self,
        pipe: &mut Pipeline,
        e: &'a Expression<'a>,
        site: Span,
        depth: usize,
    ) -> Result<QueryEdge> {
        if let Some(edge) = self.vector_window(pipe, e)? {
            return Ok(edge);
        }
        let base = &self.projection.as_ref().unwrap().base;
        let file = base.file.clone();
        if depth > 64 {
            return Err(self.plan_error(&file, site, "list pipeline too deep"));
        }
        let text = self.graph.sources[file.as_str()].program.source_text;
        if let Some(list) = list_if_present(e, text) {
            return self.list_source(pipe, list, site, depth + 1);
        }
        // A direct array member already has a named binding. Feed it to
        // the keyed list so its provider occurrences survive reordering.
        if let Some((object, list)) = member_of(e)
            && let Some(name) = self.state_field(base, object)
            && let field = (name.clone(), list.to_owned())
            && let Some(&input) = self
                .projections
                .get(&field)
                .or_else(|| self.optional_lists.get(&field))
        {
            let ty = self.plan.inputs[&input].ty;
            let ty = match self.plan.types[ty.0 as usize] {
                TypeDef::Optional { value } => value,
                _ => ty,
            };
            let TypeDef::Array { element } = self.plan.types[ty.0 as usize] else {
                return Err(self.plan_error(&file, site, "expected an array member"));
            };
            let slot = &self.state[&name];
            self.list_wish(pipe, &file, site, &name, slot.input)?;
            let rel = &self.plan.relations[&slot.relation];
            pipe.trace
                .insert(self.influence(base, &name, e.span(), rel.policies.existence, true));
            pipe.inputs.insert(ViewInput::Binding { input: slot.input });
            pipe.inputs.insert(ViewInput::Binding { input });
            return Ok(pipe.add(
                element,
                Operator::Input {
                    input,
                    arguments: Map::new(),
                },
            ));
        }
        if let Some(Binding::Field(name)) = self.binding(base, e) {
            let slot = &self.state[&name];
            self.list_wish(pipe, &file, site, &name, slot.input)?;
            if let TypeDef::Reference {
                kind: RefKind::Members { interface },
            } = self.plan.types[base.slots[&name].ty.0 as usize]
            {
                let def = &self.plan.relations[&slot.relation].fields[&slot.field.unwrap()];
                pipe.trace
                    .insert(self.influence(base, &name, e.span(), def.floor, true));
                return self.members(pipe, &file, slot.input, interface, true);
            }
            // The view shows the list only where a guard found it.
            let ty = base.slots[&name].ty;
            let ty = match self.plan.types[ty.0 as usize] {
                TypeDef::Optional { value } => value,
                _ => ty,
            };
            let TypeDef::Array { element } = self.plan.types[ty.0 as usize] else {
                return Err(self.plan_error(&file, site, "expected collection"));
            };
            let rel = &self.plan.relations[&slot.relation];
            pipe.trace.insert(self.influence(
                base,
                &name,
                e.span(),
                rel.policies.existence,
                rel.policies.write_ceiling != rel.policies.declared_floor,
            ));
            if slot.field.is_some() {
                let input = slot.input;
                pipe.inputs.insert(ViewInput::Binding { input });
                return Ok(pipe.add(
                    element,
                    Operator::Input {
                        input,
                        arguments: Map::new(),
                    },
                ));
            }
            return Ok(pipe.scan(slot.relation, element));
        }
        if let Expression::ArrayExpression(a) = e.get_inner_expression() {
            pipe.aliases = None;
            let mut sources = Vec::new();
            for item in &a.elements {
                let ArrayExpressionElement::SpreadElement(spread) = item else {
                    return Err(self.plan_error(
                        &file,
                        site,
                        "A keyed JSX list needs row identity. Array literal elements have none. \
                         Map a stored collection or a query over one, or map a fixed literal \
                         directly without filtering or sorting it.",
                    ));
                };
                sources.push(self.list_source(pipe, &spread.argument, site, depth + 1)?);
            }
            return self.union(pipe, &file, sources, e.span());
        }
        let Expression::CallExpression(c) = e.get_inner_expression() else {
            if let Some(message) = self.list_of_instance(&file, e) {
                return Err(self.plan_error(&file, e.span(), message));
            }
            return Err(self.plan_error(&file, site, "expected a list pipeline"));
        };
        let args = c
            .arguments
            .iter()
            .map(|a| {
                a.as_expression()
                    .ok_or_else(|| self.plan_error(&file, site, "expected arguments"))
            })
            .collect::<Result<Vec<_>>>()?;
        let operation = self.graph.operation(&file, c)?.clone();
        // A later window can let an earlier stage exceed the array limit.
        // Check the consuming stages before descending into their sources.
        if !matches!(&operation, Ty::Method(_, name) if matches!(name.as_str(), "filter" | "map" | "toSorted"))
        {
            pipe.aliases = None;
        }
        match operation {
            Ty::Method(_, name) => {
                if name == "from" {
                    let from = self.list_source(pipe, args[0], site, depth + 1)?;
                    return if args.len() == 1 {
                        Ok(from)
                    } else {
                        self.project(pipe, from, c, None)
                    };
                }
                let source = c
                    .callee
                    .as_member_expression()
                    .ok_or_else(|| self.plan_error(&file, site, "expected array method"))?
                    .object();
                let from = self.list_source(pipe, source, site, depth + 1)?;
                match name.as_str() {
                    "concat" => {
                        let mut sources = vec![from];
                        for arg in args {
                            sources.push(self.list_source(pipe, arg, site, depth + 1)?);
                        }
                        self.union(pipe, &file, sources, e.span())
                    }
                    "values" => Ok(from),
                    "entries" => Err(self.plan_error(
                        &file,
                        site,
                        "a keyed list has no index; use entries on an array snapshot outside JSX",
                    )),
                    "flat"
                        if !matches!(
                            self.plan.types[from.row_type.0 as usize],
                            TypeDef::Array { .. }
                        ) =>
                    {
                        Ok(from)
                    }
                    "flatMap" | "flat" => Err(self.plan_error(
                        &file,
                        site,
                        "use a one-to-one map for a keyed list; flatten values outside JSX",
                    )),
                    "filter" | "map" => self.project(pipe, from, c, None),
                    "toReversed" => {
                        let spec = self.reverse_window();
                        Ok(pipe.add(from.row_type, Operator::Window { from, spec }))
                    }
                    "slice" => {
                        let mut bounds = args
                            .iter()
                            .map(|e| self.slice_argument(pipe, e))
                            .collect::<Result<Vec<_>>>()?
                            .into_iter();
                        let spec = self.window(bounds.next().flatten(), bounds.next().flatten());
                        Ok(pipe.add(from.row_type, Operator::Window { from, spec }))
                    }
                    "toSorted" => {
                        let [comparator] = args.as_slice() else {
                            return Err(self.plan_error(
                                &file,
                                site,
                                "provide a sorting comparator",
                            ));
                        };
                        let (compare, trace) =
                            self.comparator(&file, comparator, from.row_type, None)?;
                        pipe.trace.extend(trace);
                        Ok(pipe.add(from.row_type, Operator::Sort { from, compare }))
                    }
                    _ => Err(self.plan_error(&file, site, "unsupported list stage")),
                }
            }
            Ty::Author(name) if name == "present" => {
                let (field, _, trace) = self.presence_field(base, args[0])?;
                pipe.trace.extend(trace);
                pipe.inputs.insert(ViewInput::Relation {
                    relation: field.relation,
                });
                let element = self.presence_type(&field);
                Ok(pipe.add(element, Operator::Present { field }))
            }
            Ty::Author(name) if name == "members" => {
                pipe.inputs.insert(ViewInput::Viewer);
                pipe.trace
                    .insert(self.influence(base, "members", c.span, None, true));
                let reference = if let Some(e) = args.first() {
                    let arg = self.list_argument(pipe, e)?;
                    let QueryArgument::Parameter { id } = arg else {
                        return Err(self.graph.error(
                            &file,
                            site,
                            "LANG-129",
                            "expected a reference",
                        ));
                    };
                    let ty = pipe.parameters.iter().find(|p| p.id == id).unwrap().ty;
                    Some((arg, ty))
                } else {
                    None
                };
                let element = self.space_member_type();
                let operator = self.member_scan(&file, element, reference)?;
                Ok(pipe.add(element, operator))
            }
            Ty::Author(name) if name == "listWithSkip" => {
                let edge = self.list_source(pipe, args[0], site, depth + 1)?;
                if pipe.skip.replace(edge.node).is_some() {
                    return Err(self.plan_error(&file, site, "request skip once per listing"));
                }
                if !matches!(
                    self.plan.types[edge.row_type.0 as usize],
                    TypeDef::Reference {
                        kind: RefKind::RowRef { .. }
                    }
                ) {
                    return Err(self.plan_error(&file, site, "pass stored rows to listWithSkip"));
                }
                Ok(edge)
            }
            Ty::Author(name) if name == "searchText" => {
                let path = self.sites.get(&(file.clone(), c.span.start)).cloned();
                let call = path
                    .map(|path| {
                        let id = self.lock.site_id(&path).map_err(|_| {
                            self.graph
                                .error(&file, site, "PLAN-12", "missing text search site")
                        })?;
                        Ok((id, SearchIndexId(self.lock.derived_sites.active[&path])))
                    })
                    .transpose()?;
                let mut reason = None;
                if let Some((id, index)) = call
                    && !self.searches_columns(&file, c, args[0])
                {
                    match self.indexed_search(pipe, c, index, id)? {
                        Ok((edge, relation)) => {
                            self.search_cost(&file, c.span, id, [relation].into(), Ok(()));
                            return Ok(edge);
                        }
                        Err(why) => reason = Some(why),
                    }
                }
                let from = self.list_source(pipe, args[0], site, depth + 1)?;
                let target = self.list_argument(pipe, args[1])?;
                let mut f = self.frame(&file, true);
                let rows = f.param(self.ty(TypeDef::Array {
                    element: from.row_type,
                }));
                let text = f.param(self.ty(TypeDef::String));
                let (ranks, element) = self.rank(&mut f, c, rows, text, Ranker::Query)?;
                pipe.trace.extend(ranks.trace);
                f.block.exit = Exit::Return {
                    value: Some(ranks.id),
                };
                let function = self.finish(f, ranks.ty, false)?;
                if let Some((id, index)) = call {
                    let relations = match pipe.nodes[from.node.0 as usize].operator {
                        Operator::Scan { relation } => [relation].into(),
                        _ => pipe.scans.keys().map(|(r, _)| *r).collect::<PlanKeys<_>>(),
                    };
                    let read = match reason {
                        Some(reason) => Err(reason),
                        None => self.index_columns(pipe, &from, function, id, index),
                    };
                    self.search_cost(&file, c.span, id, relations, read);
                }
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
            _ => Err(self.plan_error(&file, site, "unsupported list source")),
        }
    }

    // An immutable local used as both the list source and a lookup in its
    // callback already has its ordered rows in this query. Supply those rows
    // to Project instead of rebuilding the local once per item.
    fn captured_lists(
        &mut self,
        pipe: &Pipeline,
        f: &mut Frame,
        callback: Span,
        start: usize,
    ) -> Result<Vec<QueryEdge>> {
        let Some(aliases) = &pipe.aliases else {
            return Ok(vec![]);
        };
        if aliases.is_empty()
            || pipe.skip.is_some()
            || f.has_writes()
            || pipe.unsafe_replay.is_some()
            || !pipe.guards.is_empty()
            || !pipe.wishes.is_empty()
        {
            return Ok(vec![]);
        }
        // Resolve only direct references to a constant in this callback. Its
        // frame value still carries the trace used for flow analysis.
        let mut captured = Map::new();
        for (_, &symbol) in self.graph.sources[f.file.as_str()]
            .refs
            .range(callback.start..callback.end)
        {
            self.graph.budget.charge(&f.file, f.file.len() + 1)?;
            let key = (f.file.clone(), symbol);
            if let Some(edge) = aliases.get(&key)
                && let Some(Binding::Local(v)) = f.env.get(&key)
                && matches!(self.plan.types[v.ty.0 as usize], TypeDef::Array {element} if element == edge.row_type)
            {
                captured.insert(v.id, (v.ty, edge.clone()));
            }
        }
        if captured.is_empty() {
            return Ok(vec![]);
        }
        self.graph.budget.charge(
            &f.file,
            64 * (captured.len() + f.block.instructions.len() + pipe.nodes.len()),
        )?;
        if pipe.nodes.iter().any(|n| {
            !matches!(
                n.operator,
                Operator::Scan { .. }
                    | Operator::Map { .. }
                    | Operator::Project { .. }
                    | Operator::Sort { .. }
            )
        }) {
            return Ok(vec![]);
        }
        // Project receives source arrays before its scalar arguments and item.
        // Redirect only callback reads. The original initializer can still be
        // needed by an earlier instruction in the same frame.
        let prefix = captured.len() as u32;
        let slots = captured
            .keys()
            .enumerate()
            .map(|(i, id)| (*id, ValueId(i as u32)))
            .collect::<Map<_, _>>();
        f.block
            .parameters
            .splice(..0, captured.values().map(|(ty, _)| *ty));
        let rewrite =
            |id: &mut ValueId| *id = slots.get(id).copied().unwrap_or(ValueId(id.0 + prefix));
        for (i, ins) in f.block.instructions.iter_mut().enumerate() {
            operands(&mut ins.operation, |id| {
                if i < start {
                    id.0 += prefix;
                } else {
                    rewrite(id)
                }
            })?;
        }
        if let Exit::Return { value: Some(id) } = &mut f.block.exit {
            rewrite(id)
        }
        Ok(captured.into_values().map(|(_, edge)| edge).collect())
    }

    fn project(
        &mut self,
        pipe: &mut Pipeline,
        from: QueryEdge,
        c: &'a CallExpression<'a>,
        item: Option<(ViewId, TemplateId)>,
    ) -> Result<QueryEdge> {
        let ProjectionSnapshot { base, params, .. } = self.projection.as_ref().unwrap();
        self.graph
            .budget
            .charge(&base.file, 64 * (base.types.len() + base.env.len()))?;
        let mut f = base.clone_with_budget(self.graph.budget)?;
        let params = params.clone();
        self.fork_projection(&mut f);
        let row = f.item_parameter(from.row_type)?;
        if matches!(
            self.plan.types[row.ty.0 as usize],
            TypeDef::Reference {
                kind: RefKind::RowRef { .. }
            }
        ) {
            f.slots.insert("$issueOwner".into(), row.clone());
        }
        let arg = c
            .arguments
            .last()
            .and_then(Argument::as_expression)
            .ok_or_else(|| f.fail("missing callback"))?;
        let filter = matches!(self.graph.operation(&f.file,c)?,Ty::Method(_,n) if n=="filter");
        if let Expression::ArrowFunctionExpression(cb) = arg.get_inner_expression()
            && cb.params.items.len() > 1
        {
            return Err(self.graph.error(
                &f.file,
                cb.span,
                "PLAN-61",
                "a keyed JSX list has no index. Use a row field for display order or compute positions outside JSX",
            ));
        }
        // The list is an independent query. Recheck the parent's guard before
        // projecting a row in case the binding has become unavailable.
        let mut guards = Set::new();
        if item.is_some() {
            for name in &pipe.wishes {
                let wrapper = f.slots[&format!("?{name}")].id;
                self.require_ready(&mut f, wrapper)?;
                guards.insert(wrapper);
            }
        }
        let callback = f.block.instructions.len();
        let start = f.callback_start();
        let mut public = Set::new();
        let value = if let Some((view, template)) = item {
            let body = self.graph.callback(&f.file, c)?;
            let [param] = body.params.items.as_slice() else {
                return Err(self.plan_error(&f.file, body.params.span, "use one item parameter"));
            };
            self.graph.budget.charge(&f.file, pipe.trace.len())?;
            let outer = self.item.replace(ListItem {
                function: f.id,
                row: row.id,
                reads: Trace::new(),
                membership: pipe.trace.clone(),
            });
            self.bind_value(&mut f, &param.pattern, row.clone())?;
            for st in &body.body.statements[..body.body.statements.len() - 1] {
                self.statement(&mut f, st)?
            }
            let mut projection = Projection::new(view);
            projection.item = true;
            f.branch.extend(pipe.trace.iter().cloned());
            self.around.push(pipe.trace.clone());
            let root = self.template_root(&mut f, &mut projection, body.returned())?;
            self.around.pop();
            self.install_template(Some(&f), template, root, &mut projection)?;
            public = self.public_columns(&mut projection);
            self.record_late(&f, &mut projection, &public)?;
            self.record_public(&f.file, &mut projection)?;
            self.item = outer;
            let fields = projection
                .values
                .iter()
                .map(|(id, v)| {
                    (
                        *id,
                        self.projection_field(v.ty, projection.deferred.contains_key(id)),
                    )
                })
                .collect();
            let ty = self.ty(TypeDef::Row { fields });
            self.resolve_captures(&f.file, view, ty, projection.deferred)?;
            let vs = projection
                .values
                .into_iter()
                .map(|(_, v)| v)
                .collect::<Vec<_>>();
            self.value_record(&mut f, ty, &vs)
        } else {
            self.callback_value(&mut f, arg, row.clone())?
        };
        let wrote_capture = f.wrote_capture(start, self.graph.budget)?;
        if wrote_capture {
            pipe.unsafe_replay = Some((arg.span(), COLLECTION_MUTATION));
        }
        pipe.trace.extend(value.trace);
        f.block.exit = Exit::Return {
            value: Some(value.id),
        };
        let captures = self.captured_lists(pipe, &mut f, arg.span(), callback)?;
        let item_slot = ValueId(row.id.0 + captures.len() as u32);
        let (live, callback) =
            compact_callback(&self.plan.functions, &mut f.block, item_slot, callback)?;
        let (sources, mut arguments) =
            self.pipeline_arguments(pipe, &f, &params, &live, &guards, captures)?;
        if !wrote_capture
            && let Some(function) =
                self.share_row_work(&mut f, arg.span(), callback, &mut arguments, &public)?
        {
            // The shared function receives the same guarded inputs.
            for argument in &arguments {
                if let QueryArgument::GuardedParameter { id, path, .. } = argument {
                    pipe.guards.push(GuardedInput {
                        parameter: *id,
                        path: path.clone(),
                        consumer: function,
                    });
                }
            }
        }
        self.compute_first(&mut f, &public)?;
        let file = f.file.clone();
        let function = self
            .finish(f, value.ty, false)
            .map_err(|error| self.locate(&file, arg.span(), error))?;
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

    /// Tells the author that the server computes these rows because they read
    /// stored values, and that it finds a list of the tab empty (CLIENT-142).
    fn notice_tab_list(&mut self, file: &str, span: Span, inputs: &Set<ViewInput>) {
        let of_tab =
            |relation: &RelationId| self.plan.relations[relation].scope == Scope::PerSession;
        let read = |slot: &Slot| {
            let relation = slot.relation;
            slot.field.is_none() && inputs.contains(&ViewInput::Relation { relation })
        };
        let Some(name) = (self.state.iter())
            .find(|(_, slot)| of_tab(&slot.relation) && read(slot))
            .map(|(name, _)| name.clone())
        else {
            return;
        };
        let stored = inputs.iter().any(|input| match input {
            ViewInput::Relation { relation }
            | ViewInput::ThroughField {
                target: relation, ..
            }
            | ViewInput::BindingRelation { relation, .. } => !of_tab(relation),
            // An engine can bind a stored field in the browser. A server
            // that computes the list without that binding finds no tab rows.
            ViewInput::Binding { input } => {
                (self.state.values()).any(|slot| slot.input == *input && !of_tab(&slot.relation))
            }
            _ => false,
        });
        if stored {
            self.notice(file, span, TAB_LIST, &empty_tab_list(&name));
        }
    }

    pub(super) fn list(
        &mut self,
        f: &mut Frame,
        p: &mut Projection,
        c: &'a CallExpression<'a>,
    ) -> Result<TemplateNode> {
        let path = self.lists[&(f.file.clone(), c.span.start)].clone();
        let source = c
            .callee
            .as_member_expression()
            .ok_or_else(|| f.fail("expected a mapped list"))?
            .object();
        if matches!(
            self.list_initializer(&f.file, source),
            Expression::ConditionalExpression(_)
        ) {
            let mut pipe = Pipeline::default();
            let choice = self.replay_initializer(&mut pipe, source)?;
            self.check_list_replay(&f.file, &pipe)?;
            return self.list_arm(f, p, c, choice, &path);
        }
        self.list_arm(f, p, c, source, &path)
    }

    // Each branch owns a separate list query. Mounting the chosen template
    // demands only its comparator, including for strict reads of labeled keys.
    fn list_arm(
        &mut self,
        f: &mut Frame,
        p: &mut Projection,
        c: &'a CallExpression<'a>,
        source: &'a Expression<'a>,
        path: &str,
    ) -> Result<TemplateNode> {
        if let Expression::ConditionalExpression(branch) = source.get_inner_expression() {
            let ids = [0, 1]
                .map(|i| TemplateId(self.lock.templates.active[&format!("{path}/{i}/region")]));
            return self.branch_template(
                f,
                p,
                (&branch.test, false),
                ids,
                |this, inner, arm, i, _| {
                    this.list_arm(
                        inner,
                        arm,
                        c,
                        [&branch.alternate, &branch.consequent][i],
                        &format!("{path}/{i}"),
                    )
                },
            );
        }
        let view = ViewId(self.lock.views.active[path]);
        let template = TemplateId(self.lock.templates.active[path]);
        let brought = p.gate.is_some() && p.nodes == 0;
        p.nodes += 1;
        // A literal tuple has a fixed child count and captures the enclosing
        // item. Each child still computes its own event and attribute values.
        if let Some(count) = self.graph.static_length(&f.file, source)? {
            let body = self.graph.callback(&f.file, c)?;
            let values = self.expr(f, source)?;
            let TypeDef::Array { element } = self.plan.types[values.ty.0 as usize] else {
                return Err(f.fail("expected an array"));
            };
            let mut children = vec![];
            for i in 0..count {
                self.positions.push(i);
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
                let position = self.index_number(f, index.id, values.trace.clone());
                self.bind_callback(f, body, &[v, position])?;
                for st in &body.body.statements[..body.body.statements.len() - 1] {
                    self.statement(f, st)?
                }
                children.push(self.template_root(f, p, body.returned())?);
                self.positions.pop();
            }
            return Ok(TemplateNode::Fragment { children });
        }
        // A separate query starts at the projection snapshot, before the
        // enclosing JSX expressions and guards have run.
        if f.wrote_capture(self.projection.as_ref().unwrap().start, self.graph.budget)? {
            return Err(self.plan_error(&f.file, c.span, COLLECTION_MUTATION));
        }
        let mut pipe = Pipeline {
            aliases: Some(Map::new()),
            ready: f.ready.clone(),
            ..Default::default()
        };
        let from = self.list_source(&mut pipe, source, c.span, 0)?;
        let output = self.project(&mut pipe, from, c, Some((view, template)))?;
        self.check_list_replay(&f.file, &pipe)?;
        let query = QueryId(view.0);
        let last = self.pipeline_labels(query, &mut pipe);
        if let Some(source) = pipe.skip {
            self.check_skip(&f.file, c.span, &pipe)?;
            self.plan.interface.listing_reads.insert(query, source);
        }
        self.sinks.push(Sink {
            write: false,
            membership: false,
            observes_replaced: false,
            direct: None,
            destination: Trace::new(),
            site: last.ok_or_else(|| f.fail("missing list projection"))?,
            at: self.graph.error(&f.file, c.span, "D18", "list"),
            name: format!("list {}", view.0),
            value: pipe.trace,
            branch: f.branch.clone(),
            earlier: f.earlier.clone(),
            ceiling: vec![],
            writers: None,
            dynamic: true,
        });
        let from = pipe
            .nodes
            .iter()
            .rposition(|node| matches!(node.operator, Operator::Union { .. }))
            .unwrap_or(0);
        let key = ElementIdentity::Input {
            from: NodeId(from as u32),
        };
        let inputs = pipe.inputs;
        self.notice_tab_list(&f.file, c.span, &inputs);
        self.plan.views.insert(
            view,
            ViewDef {
                query,
                row_type: output.row_type,
                demand: Demand::Maintained,
                inputs: inputs.clone(),
                // A list embeds the item template in TemplateNode::List.
                // Only the entry view is independently mountable.
                template: None,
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
                row_set_mode: if pipe.skip.is_some() {
                    RowSetMode::Skip
                } else {
                    RowSetMode::Strict
                },
                evaluation: Evaluation::Recompute,
                guards: pipe.guards,
            },
        );
        let list = TemplateNode::List {
            view,
            window: self.window(None, None),
            item: template,
            key,
        };
        if brought || !hands_out_inside(&self.plan.templates, template) {
            return Ok(list);
        }
        // The node of the list moves into the new template.
        p.nodes -= 1;
        self.alone(f, p, |_, _, own| {
            own.nodes += 1;
            Ok(list)
        })
    }
}
