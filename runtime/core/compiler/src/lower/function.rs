//! Typed value slots are local to a block. Branches receive explicit
//! arguments and calls receive captured values before authored arguments.
use super::*;

#[derive(Clone)]
pub(super) struct Value {
    pub id: ValueId,
    pub ty: TypeId,
    pub trace: Trace,
}

#[derive(Clone)]
pub(super) enum Binding {
    State,
    Field(String),
    Row(RelationId),
    Column(RelationId, String),
    Event,
    EventField(String),
    Local(Value),
    Verb(HandlerId),
}

#[derive(Clone)]
pub(super) struct Frame {
    pub file: String,
    pub id: FunctionId,
    pub env: Map<Key, Binding>,
    pub slots: Map<String, Value>,
    pub event: Option<Value>,
    pub events: Map<String, (FieldId, TypeId)>,
    pub types: Vec<TypeId>,
    pub block: Block,
    pub path: Vec<u32>,
    pub calls: Vec<String>,
    pub branch: Trace,
    pub pure: bool,
}

impl Frame {
    pub fn empty(file: &str, id: FunctionId, pure: bool) -> Self {
        let block = Block {
            parameters: vec![],
            result: None,
            instructions: vec![],
            exit: Exit::Return { value: None },
        };
        Self {
            file: file.into(),
            id,
            block,
            pure,
            env: Map::new(),
            slots: Map::new(),
            event: None,
            events: Map::new(),
            types: vec![],
            path: vec![],
            calls: vec![],
            branch: Trace::new(),
        }
    }

    pub fn param(&mut self, ty: TypeId) -> Value {
        let id = ValueId(self.types.len() as u32);
        self.types.push(ty);
        self.block.parameters.push(ty);
        Value {
            id,
            ty,
            trace: Trace::new(),
        }
    }

    pub fn push(&mut self, ty: TypeId, operation: Operation, trace: Trace) -> Value {
        let id = ValueId(self.types.len() as u32);
        self.types.push(ty);
        self.block.instructions.push(Instruction {
            operation,
            result: Some(ty),
        });
        Value { id, ty, trace }
    }

    pub fn site(&self) -> InstructionSite {
        InstructionSite {
            function: self.id,
            block_path: self.path.clone(),
            instruction: self.block.instructions.len() as u32,
        }
    }

    fn effect(&mut self, operation: Operation) {
        self.block.instructions.push(Instruction {
            operation,
            result: None,
        });
    }

    pub fn bind(&mut self, p: &BindingPattern, b: Binding) -> Result<()> {
        match p {
            BindingPattern::BindingIdentifier(id) => {
                let s = id
                    .symbol_id
                    .get()
                    .ok_or_else(|| self.fail("missing lexical binding"))?;
                self.env.insert((self.file.clone(), s), b);
            }
            BindingPattern::ObjectPattern(o) if o.rest.is_none() => {
                for prop in &o.properties {
                    let name = prop
                        .key
                        .static_name()
                        .filter(|_| !prop.computed)
                        .ok_or_else(|| self.fail("use a named binding"))?
                        .into_owned();
                    let field = match &b {
                        Binding::State => Binding::Field(name),
                        Binding::Event => Binding::EventField(name),
                        _ => return Err(self.fail("destructure the event or state parameter")),
                    };
                    self.bind(&prop.value, field)?;
                }
            }
            _ => return Err(self.fail("use a fixed binding")),
        }
        Ok(())
    }

    pub fn fail(&self, msg: &str) -> Error {
        Error::error(&self.file, "PLAN-61", msg)
    }
}

impl<'a> Lower<'a, '_> {
    pub(super) fn frame(&mut self, file: &str, pure: bool) -> Frame {
        let id = FunctionId(self.plan.functions.len() as u32);
        let frame = Frame::empty(file, id, pure);
        self.plan
            .functions
            .push(commonfabric_core_ir::plan::Function {
                signature: TypeId(0),
                body: frame.block.clone(),
                kind: FunctionKind::Pure,
                locals: vec![],
                effects: Default::default(),
                calls: Default::default(),
                result_label: LabelExpr::Dynamic,
            });
        frame
    }

    pub(super) fn finish(
        &mut self,
        frame: Frame,
        result: TypeId,
        handler: bool,
    ) -> Result<FunctionId> {
        let signature = self.ty(TypeDef::Signature {
            parameters: frame.block.parameters.clone(),
            result,
        });
        let (effects, calls) = flow::derive(&self.plan, &frame.block)?;
        let writes = !effects.writes_through_parameters.is_empty()
            || !effects.creates.is_empty()
            || !effects.context.is_empty();
        if frame.pure && writes {
            return Err(frame.fail("write in pure function"));
        }
        let id = frame.id;
        let f = &mut self.plan.functions[id.0 as usize];
        f.signature = signature;
        f.body = frame.block;
        f.calls = calls;
        f.effects = effects;
        if handler || writes || (!frame.pure && !f.effects.reads.relations.is_empty()) {
            f.kind = FunctionKind::Handler
        }
        f.result_label = flow::result(&f.body, &f.effects);
        self.plan.labels.insert(
            LabelTarget::FunctionResult { function: id },
            f.result_label.clone(),
        );
        Ok(id)
    }

    pub(super) fn handler(
        &mut self,
        file: &str,
        id: HandlerId,
        body: Body<'a>,
        args: &[Ty],
    ) -> Result<()> {
        let mut f = self.frame(file, false);
        let event = match &args[0] {
            Ty::Void | Ty::Undefined => Map::new(),
            t => t
                .fields()
                .cloned()
                .ok_or_else(|| f.fail("use a record or void event"))?,
        };
        let mut fields = Map::new();
        for (i, (name, field)) in event.iter().enumerate() {
            if !field.attributes.is_empty() {
                return Err(self.graph.error(
                    file,
                    body.params.span,
                    "PLAN-50",
                    "unsupported event policy",
                ));
            }
            let ty = self.scalar(&field.ty)?;
            fields.insert(FieldId(i as u32), field_type(ty));
            f.events.insert(name.clone(), (FieldId(i as u32), ty));
        }
        self.events.insert(
            id,
            f.events
                .iter()
                .map(|(n, (id, _))| (n.clone(), *id))
                .collect(),
        );
        let argument_row_type = self.ty(TypeDef::Row { fields });
        f.event = Some(f.param(argument_row_type));
        let mut state = Map::new();
        for (i, p) in body.params.items.iter().enumerate() {
            if p.initializer.is_some() || p.optional {
                return Err(f.fail("use fixed handler parameters"));
            }
            match i {
                0 => f.bind(&p.pattern, Binding::Event)?,
                1 => {
                    for name in args[1]
                        .fields()
                        .ok_or_else(|| f.fail("expected handler state"))?
                        .keys()
                    {
                        let slot = self
                            .state
                            .get(name)
                            .ok_or_else(|| f.fail("unknown handler state field"))?;
                        if let Some(input) = slot.writable {
                            let v = f.param(self.plan.inputs[&input].ty);
                            state.insert(ParameterId(v.id.0), input);
                            f.slots.insert(name.clone(), v);
                        }
                    }
                    f.bind(&p.pattern, Binding::State)?;
                    self.snapshot(&mut f, p.span)?;
                }
                _ => return Err(f.fail("unsupported handler context")),
            }
        }
        if self.body(&mut f, body)?.is_some() {
            return Err(f.fail("handler must return void"));
        }
        let result = self.ty(TypeDef::Unit);
        let function = self.finish(f, result, true)?;
        let effects = self.plan.functions[function.0 as usize].effects.clone();
        self.plan.handlers.insert(
            id,
            HandlerDef {
                function,
                argument_row_type,
                state,
                result,
                exported_verb: None,
                effects,
            },
        );
        Ok(())
    }

    pub(super) fn binding(&self, f: &Frame, e: &Expression) -> Option<Binding> {
        match e.get_inner_expression() {
            Expression::Identifier(id) => f.env.get(&self.graph.symbol(&f.file, id)?).cloned(),
            Expression::StaticMemberExpression(m) => match self.binding(f, &m.object)? {
                Binding::State => Some(Binding::Field(m.property.name.to_string())),
                Binding::Event => Some(Binding::EventField(m.property.name.to_string())),
                Binding::Row(rel) => Some(Binding::Column(rel, m.property.name.to_string())),
                _ => None,
            },
            _ => None,
        }
    }

    pub(super) fn influence(
        &self,
        f: &Frame,
        name: &str,
        span: Span,
        policy: Option<PolicyId>,
        dynamic: bool,
    ) -> Influence {
        Influence {
            file: f.file.clone(),
            start: span.start,
            length: span.end - span.start,
            function: f.id.0,
            read: name.into(),
            location: flow::location(&self.graph.error(&f.file, span, "D18", "read")),
            calls: f.calls.clone(),
            policy: policy.map(|id| id.0),
            dynamic,
        }
    }

    fn snapshot(&mut self, f: &mut Frame, span: Span) -> Result<()> {
        let fields = f
            .env
            .iter()
            .filter_map(|(key, b)| {
                if let Binding::Field(name) = b
                    && let Some(slot) = self.state.get(name)
                    && !slot.explicit_ref
                    && slot.field.is_some()
                {
                    return Some((key.clone(), name.clone()));
                }
                None
            })
            .collect::<Vec<_>>();
        for (key, name) in fields {
            let value = self.read(f, &name, span)?;
            f.env.insert(key, Binding::Local(value));
        }
        Ok(())
    }

    fn read(&mut self, f: &mut Frame, name: &str, span: Span) -> Result<Value> {
        let slot = self
            .state
            .get(name)
            .ok_or_else(|| f.fail("unknown state field"))?;
        let rel = &self.plan.relations[&slot.relation];
        let Some(field) = slot.field else {
            let trace: Trace = [self.influence(
                f,
                name,
                span,
                rel.policies.existence,
                rel.policies.write_ceiling != rel.policies.declared_floor,
            )]
            .into();
            if f.pure {
                let v = f
                    .slots
                    .get(name)
                    .ok_or_else(|| f.fail("missing collection binding"))?;
                return Ok(Value { trace, ..v.clone() });
            }
            f.branch.extend(trace.iter().cloned());
            let relation = slot.relation;
            let row_type = rel.row_type;
            let element = self.ty(TypeDef::Reference {
                kind: RefKind::RowRef { row_type },
            });
            let array = self.ty(TypeDef::Array { element });
            return Ok(f.push(array, Operation::RowScan { relation }, trace));
        };
        let def = &rel.fields[&field];
        let trace: Trace = [self.influence(
            f,
            name,
            span,
            def.floor,
            def.write_ceiling.is_some() && def.write_ceiling != def.floor,
        )]
        .into();
        let v = f
            .slots
            .get(name)
            .ok_or_else(|| f.fail("unbound state field"))?;
        if f.pure {
            return Ok(Value { trace, ..v.clone() });
        }
        f.branch.extend(trace.iter().cloned());
        Ok(f.push(def.ty.ty, Operation::FieldGet { reference: v.id }, trace))
    }

    // A writable binding identifies a field, but the label of an event,
    // an indirect destination, or a path-dependent read needs the runtime.
    fn read_label(&self, trace: &Trace) -> LabelExpr {
        if trace.is_empty() || trace.iter().any(|i| i.dynamic) {
            return LabelExpr::Dynamic;
        }
        let mut terms = vec![];
        for name in trace.iter().map(|i| &i.read).collect::<Set<_>>() {
            let Some(slot) = self.state.get(name) else {
                return LabelExpr::Dynamic;
            };
            let relation = slot.relation;
            terms.push(match slot.field {
                Some(field) => LabelExpr::Field {
                    field: FieldUse { relation, field },
                },
                None => LabelExpr::Existence { relation },
            });
        }
        LabelExpr::Join { terms }
    }

    fn sink(
        &mut self,
        f: &Frame,
        span: Span,
        name: &str,
        value: Trace,
        policies: &RelationPolicies,
        def: Option<&FieldDef>,
    ) {
        let site = f.site();
        let ceiling = [
            policies.declared_floor,
            policies.write_ceiling,
            def.and_then(|d| d.floor),
            def.and_then(|d| d.write_ceiling),
        ]
        .into_iter()
        .flatten()
        .collect();
        self.plan.labels.insert(
            LabelTarget::SinkValue { site: site.clone() },
            self.read_label(&value),
        );
        self.plan.labels.insert(
            LabelTarget::SinkBranch { site: site.clone() },
            self.read_label(&f.branch),
        );
        self.plan.labels.insert(
            LabelTarget::SinkDestination { site: site.clone() },
            LabelExpr::Dynamic,
        );
        self.sinks.push(Sink {
            site: site.clone(),
            at: self.graph.error(&f.file, span, "D18", "unknown policy"),
            name: format!("write to {name}"),
            value,
            branch: f.branch.clone(),
            ceiling,
            dynamic: policies.authorized_writers.is_some(),
        });
    }

    fn write(&mut self, f: &mut Frame, name: &str, span: Span, value: Value) -> Result<()> {
        let reference = f
            .slots
            .get(name)
            .filter(|_| !f.pure)
            .ok_or_else(|| {
                self.graph
                    .error(&f.file, span, "PLAN-37", "write outside handler")
            })?
            .id;
        let slot = &self.state[name];
        let rel = &self.plan.relations[&slot.relation];
        let def = rel.fields[&slot.field.ok_or_else(|| f.fail("use a singleton field"))?].clone();
        self.sink(
            f,
            span,
            name,
            value.trace,
            &rel.policies.clone(),
            Some(&def),
        );
        f.effect(Operation::FieldSet {
            reference,
            value: value.id,
        });
        Ok(())
    }

    fn literal(&mut self, f: &mut Frame, t: TypeDef, v: Literal) -> Value {
        let ty = self.ty(t);
        let constant = self.constant(ty, v);
        f.push(ty, Operation::Constant { constant }, Trace::new())
    }

    pub(super) fn expr(&mut self, f: &mut Frame, e: &'a Expression<'a>) -> Result<Value> {
        self.graph.budget.charge(&f.file, 32)?;
        let e = e.get_inner_expression();
        let s = e.span();
        if let Some(b) = self.binding(f, e) {
            return match b {
                Binding::Field(name) => self.read(f, &name, s),
                Binding::Local(v) => Ok(v),
                Binding::Column(relation, name) => {
                    let field = FieldId(
                        *self.lock.fields[&relation.0]
                            .active
                            .get(&name)
                            .ok_or_else(|| f.fail("unknown row column"))?,
                    );
                    let def = &self.plan.relations[&relation].fields[&field];
                    let trace =
                        [self.influence(f, &name, s, def.floor, def.write_ceiling.is_some())]
                            .into();
                    Ok(f.push(
                        def.ty.ty,
                        Operation::RowGet {
                            row: ValueId(0),
                            field,
                        },
                        trace,
                    ))
                }
                Binding::EventField(name) => {
                    let (field, ty) = *f
                        .events
                        .get(&name)
                        .ok_or_else(|| f.fail("unknown event field"))?;
                    let row = f.event.as_ref().ok_or_else(|| f.fail("missing event"))?.id;
                    Ok(f.push(
                        ty,
                        Operation::RowGet { row, field },
                        [self.influence(f, &name, s, None, true)].into(),
                    ))
                }
                _ => Err(f.fail("read a named scalar field")),
            };
        }
        match e {
            Expression::NumericLiteral(n) => Ok(self.literal(
                f,
                TypeDef::Number,
                Literal::Number {
                    value: Number::new(n.value),
                },
            )),
            Expression::BooleanLiteral(b) => {
                Ok(self.literal(f, TypeDef::Bool, Literal::Bool { value: b.value }))
            }
            Expression::StringLiteral(l) => Ok(self.literal(
                f,
                TypeDef::String,
                Literal::String {
                    value: crate::frontend::literal(l).as_str().into(),
                },
            )),
            Expression::UnaryExpression(u) => {
                let v = self.expr(f, &u.argument)?;
                let operation = match u.operator.as_str() {
                    "!" if self.plan.types[v.ty.0 as usize] == TypeDef::Bool => {
                        Operation::Not { value: v.id }
                    }
                    "-" if self.plan.types[v.ty.0 as usize] == TypeDef::Number => {
                        Operation::NumberNegate { value: v.id }
                    }
                    _ => return Err(f.fail("unsupported unary operation")),
                };
                Ok(f.push(v.ty, operation, v.trace))
            }
            Expression::BinaryExpression(b) => {
                let left = self.expr(f, &b.left)?;
                let right = self.expr(f, &b.right)?;
                self.binary(f, left, b.operator.as_str(), right)
            }
            Expression::StaticMemberExpression(m) if m.property.name == "length" => {
                let v = self.expr(f, &m.object)?;
                let int = self.ty(TypeDef::Int);
                let len = f.push(int, Operation::ArrayLen { array: v.id }, v.trace);
                let number = self.ty(TypeDef::Number);
                Ok(f.push(
                    number,
                    Operation::Convert {
                        from: NumericType::Int,
                        to: NumericType::Number,
                        value: len.id,
                        loss: ConversionLoss::Fault,
                    },
                    len.trace,
                ))
            }
            Expression::CallExpression(c) => {
                if let Ty::Method(_, n) = self.graph.operation(&f.file, c)?
                    && n == "get"
                    && let Some(m) = c.callee.as_member_expression()
                    && let Some(Binding::Field(name)) = self.binding(f, m.object())
                {
                    return self.read(f, &name, s);
                }
                self.call(f, c)?
                    .ok_or_else(|| f.fail("expected a value from helper"))
            }
            Expression::Identifier(id) => {
                if let Some(key) = self.graph.target(&f.file, id)
                    && let Some(init) = self.graph.initializer(&key)
                    && matches!(
                        init,
                        Expression::NumericLiteral(_)
                            | Expression::BooleanLiteral(_)
                            | Expression::StringLiteral(_)
                    )
                {
                    return self.expr(f, init);
                }
                Err(self
                    .graph
                    .error(&f.file, s, "PLAN-35", "use a constant scalar capture"))
            }
            _ => Err(self.graph.error(
                &f.file,
                s,
                "PLAN-61",
                "unsupported expression, use a scalar or a resolved helper",
            )),
        }
    }

    fn binary(&mut self, f: &mut Frame, a: Value, op: &str, b: Value) -> Result<Value> {
        let (left, right) = (a.id, b.id);
        let mut trace = a.trace;
        trace.extend(b.trace);
        let arithmetic = match op {
            "+" => Some(Arithmetic::Add),
            "-" => Some(Arithmetic::Subtract),
            "*" => Some(Arithmetic::Multiply),
            "/" => Some(Arithmetic::Divide),
            "%" => Some(Arithmetic::Remainder),
            _ => None,
        };
        if a.ty != b.ty {
            return Err(f.fail("mixed numeric operands"));
        }
        if let Some(op) = arithmetic {
            if self.plan.types[a.ty.0 as usize] != TypeDef::Number {
                return Err(f.fail("use number arithmetic"));
            }
            return Ok(f.push(a.ty, Operation::NumberArithmetic { op, left, right }, trace));
        }
        let op = match op {
            "===" => Comparison::Equal,
            "!==" => Comparison::NotEqual,
            "<" => Comparison::Less,
            ">" => Comparison::Greater,
            "<=" => Comparison::LessEqual,
            ">=" => Comparison::GreaterEqual,
            _ => return Err(f.fail("unsupported comparison")),
        };
        let ty = self.ty(TypeDef::Bool);
        match self.plan.types[a.ty.0 as usize] {
            TypeDef::Bool if matches!(op, Comparison::Equal | Comparison::NotEqual) => {
                let eq = f.push(ty, Operation::BoolEq { left, right }, trace);
                if op == Comparison::NotEqual {
                    Ok(f.push(ty, Operation::Not { value: eq.id }, eq.trace))
                } else {
                    Ok(eq)
                }
            }
            TypeDef::Number => Ok(f.push(ty, Operation::NumberCompare { op, left, right }, trace)),
            _ => Err(f.fail("use a numeric or boolean comparison")),
        }
    }

    fn call(&mut self, f: &mut Frame, c: &'a CallExpression<'a>) -> Result<Option<Value>> {
        let fail = || {
            self.graph
                .error(&f.file, c.span, "PLAN-4", "call a resolved helper")
        };
        let Expression::Identifier(id) = c.callee.get_inner_expression() else {
            return Err(fail());
        };
        let key = self.graph.target(&f.file, id).ok_or_else(fail)?;
        let body = self.graph.helper(&key).ok_or_else(fail)?;
        if self.active.len() >= 48 || !self.active.insert(key.clone()) {
            return Err(self.graph.error(
                &f.file,
                c.span,
                "PLAN-35",
                "use a bounded, acyclic helper graph",
            ));
        }
        let loc = flow::location(&self.graph.error(&f.file, c.span, "PLAN-35", "call"));
        let mut inner = self.frame(&key.0, f.pure);
        inner.branch = f.branch.clone();
        inner.calls = f.calls.clone();
        inner.calls.push(loc);
        let mut arguments = vec![];
        let mut values = vec![];
        for arg in &c.arguments {
            let arg = arg
                .as_expression()
                .ok_or_else(|| f.fail("use positional arguments"))?;
            match self.binding(f, arg) {
                Some(Binding::State) => values.push(Binding::State),
                Some(Binding::Field(n)) if matches!(self.graph.operation(&f.file,c)?,Ty::Function(ps,_,_) if matches!(ps.get(values.len()),Some(Ty::Writable(_)))) => {
                    values.push(Binding::Field(n))
                }
                _ => values.push(Binding::Local(self.expr(f, arg)?)),
            }
        }
        let captures = self.graph.captures(&key, body)?;
        let mut capture = |inner: &mut Frame, v: &Value| {
            let mut param = inner.param(v.ty);
            arguments.push(v.id);
            param.trace = v.trace.clone();
            param
        };
        for k in captures {
            if let Some(b) = f.env.get(&k) {
                if matches!(b, Binding::Row(_) | Binding::Column(..)) {
                    return Err(f.fail("pass the projected field as a scalar helper argument"));
                }
                let b = if let Binding::Local(v) = b {
                    Binding::Local(capture(&mut inner, v))
                } else {
                    b.clone()
                };
                inner.env.insert(k, b);
            }
        }
        if inner
            .env
            .values()
            .chain(&values)
            .any(|b| matches!(b, Binding::State | Binding::Field(_)))
        {
            for (name, v) in &f.slots {
                let p = capture(&mut inner, v);
                inner.slots.insert(name.clone(), p);
            }
        }
        if let Some(v) = &f.event
            && inner
                .env
                .values()
                .any(|b| matches!(b, Binding::Event | Binding::EventField(_)))
        {
            inner.event = Some(capture(&mut inner, v));
            inner.events = f.events.clone();
        }
        if body.params.items.len() != values.len() {
            return Err(f.fail("helper argument count"));
        }
        for (p, b) in body.params.items.iter().zip(values) {
            if p.initializer.is_some() || p.optional {
                return Err(f.fail("use fixed helper parameters"));
            }
            let b = if let Binding::Local(v) = b {
                Binding::Local(capture(&mut inner, &v))
            } else {
                b
            };
            inner.bind(&p.pattern, b)?;
        }
        self.graph.budget.charge(
            &f.file,
            64 * (arguments.len() + inner.env.len() + inner.branch.len() + 1),
        )?;
        let result = self.body(&mut inner, body)?;
        f.branch.extend(inner.branch.clone());
        let ty = result
            .as_ref()
            .map(|v| v.ty)
            .unwrap_or_else(|| self.ty(TypeDef::Unit));
        let function = self.finish(inner, ty, false)?;
        self.active.remove(&key);
        let op = Operation::Call {
            function,
            arguments,
        };
        if let Some(v) = result {
            Ok(Some(f.push(ty, op, v.trace)))
        } else {
            f.effect(op);
            Ok(None)
        }
    }

    fn body(&mut self, f: &mut Frame, body: Body<'a>) -> Result<Option<Value>> {
        for (index, st) in body.body.statements.iter().enumerate() {
            if let Statement::ReturnStatement(r) = st {
                if index + 1 != body.body.statements.len() {
                    return Err(f.fail("unreachable statement"));
                }
                if let Some(e) = &r.argument {
                    let v = self.expr(f, e)?;
                    f.block.exit = Exit::Return { value: Some(v.id) };
                    return Ok(Some(v));
                }
            } else if body.expression
                && let Statement::ExpressionStatement(st) = st
            {
                if let Expression::CallExpression(c) = st.expression.get_inner_expression()
                    && self.graph.writes(&f.file, c)
                {
                    self.action(f, &st.expression)?;
                } else {
                    let v = self.expr(f, &st.expression)?;
                    f.block.exit = Exit::Return { value: Some(v.id) };
                    return Ok(Some(v));
                }
            } else {
                self.statement(f, st)?
            }
        }
        Ok(None)
    }

    pub(super) fn statement(&mut self, f: &mut Frame, st: &'a Statement<'a>) -> Result<()> {
        match st {
            Statement::FunctionDeclaration(_) => Ok(()),
            Statement::VariableDeclaration(v) if v.kind == VariableDeclarationKind::Const => {
                for decl in &v.declarations {
                    let e = decl
                        .init
                        .as_ref()
                        .ok_or_else(|| f.fail("initialize the binding"))?
                        .get_inner_expression();
                    if matches!(e, Expression::ArrowFunctionExpression(_)) {
                        continue;
                    }
                    let binding = if let Some(id) = self.verb(f, e)? {
                        Binding::Verb(id)
                    } else if matches!(self.binding(f, e), Some(Binding::State)) {
                        Binding::State
                    } else if let Some(Binding::Field(name)) = self.binding(f, e)
                        && self.state.get(&name).is_some_and(|s| s.explicit_ref)
                    {
                        Binding::Field(name)
                    } else {
                        Binding::Local(self.expr(f, e)?)
                    };
                    f.bind(&decl.id, binding)?;
                    if matches!(decl.id, BindingPattern::ObjectPattern(_)) {
                        self.snapshot(f, decl.span)?
                    }
                }
                Ok(())
            }
            Statement::ExpressionStatement(st) => self.action(f, &st.expression),
            Statement::BlockStatement(b) => {
                for st in &b.body {
                    if matches!(f.block.exit, Exit::Return { .. }) && !f.path.is_empty() {
                        return Err(f.fail("unreachable statement after return"));
                    }
                    self.statement(f, st)?
                }
                Ok(())
            }
            Statement::ReturnStatement(r) if r.argument.is_none() && !f.path.is_empty() => {
                f.block.exit = Exit::Return { value: None };
                Ok(())
            }
            Statement::IfStatement(i) => {
                let cond = self.expr(f, &i.test)?;
                f.branch.extend(cond.trace);
                let mut arms = vec![];
                let mut after = f.branch.clone();
                for (index, st) in [Some(&i.consequent), i.alternate.as_ref()]
                    .into_iter()
                    .enumerate()
                {
                    self.graph.budget.charge(
                        &f.file,
                        64 * (f.env.len() + f.types.len() + f.branch.len() + 1),
                    )?;
                    let mut inner = Frame {
                        file: f.file.clone(),
                        id: f.id,
                        env: f.env.clone(),
                        slots: f.slots.clone(),
                        event: f.event.clone(),
                        events: f.events.clone(),
                        types: f.types.clone(),
                        block: Block {
                            parameters: f.types.clone(),
                            result: None,
                            instructions: vec![],
                            exit: Exit::Yield { value: None },
                        },
                        path: f.path.clone(),
                        calls: f.calls.clone(),
                        branch: f.branch.clone(),
                        pure: f.pure,
                    };
                    inner
                        .path
                        .extend([f.block.instructions.len() as u32, index as u32]);
                    if let Some(st) = st {
                        self.statement(&mut inner, st)?
                    }
                    if inner.branch != f.branch {
                        for mut read in inner.branch.difference(&f.branch).cloned() {
                            read.dynamic = true;
                            after.insert(read);
                        }
                    }
                    arms.push(Box::new(Arm {
                        arguments: (0..f.types.len() as u32).map(ValueId).collect(),
                        body: inner.block,
                    }));
                }
                f.branch = after;
                f.effect(Operation::If {
                    condition: cond.id,
                    no: arms.pop().unwrap(),
                    yes: arms.pop().unwrap(),
                });
                Ok(())
            }
            _ => Err(self.graph.error(
                &f.file,
                st.span(),
                "PLAN-61",
                "unsupported statement, use const, if, a call or a state assignment",
            )),
        }
    }

    fn action(&mut self, f: &mut Frame, e: &'a Expression<'a>) -> Result<()> {
        match e.get_inner_expression() {
            Expression::AssignmentExpression(a) => {
                let m = a
                    .left
                    .as_member_expression()
                    .ok_or_else(|| f.fail("write a named state field"))?;
                let (_, name) = m
                    .static_property_info()
                    .ok_or_else(|| f.fail("dynamic assignment"))?;
                if !matches!(self.binding(f, m.object()), Some(Binding::State)) {
                    return Err(f.fail("write a bound state field"));
                }
                let v = if a.operator.as_str() == "=" {
                    self.expr(f, &a.right)?
                } else {
                    let old = self.read(f, name, a.span)?;
                    let rhs = self.expr(f, &a.right)?;
                    self.binary(f, old, a.operator.as_str().trim_end_matches('='), rhs)?
                };
                self.write(f, name, a.span, v)
            }
            Expression::UpdateExpression(u) => {
                let m = u
                    .argument
                    .as_member_expression()
                    .ok_or_else(|| f.fail("update a named state field"))?;
                let (_, name) = m
                    .static_property_info()
                    .ok_or_else(|| f.fail("dynamic update"))?;
                if !matches!(self.binding(f, m.object()), Some(Binding::State)) {
                    return Err(f.fail("update a bound state field"));
                }
                let old = self.read(f, name, u.span)?;
                let one = self.literal(
                    f,
                    TypeDef::Number,
                    Literal::Number {
                        value: Number::new(1.),
                    },
                );
                let v = self.binary(
                    f,
                    old,
                    if u.operator.as_str() == "++" {
                        "+"
                    } else {
                        "-"
                    },
                    one,
                )?;
                self.write(f, name, u.span, v)
            }
            Expression::CallExpression(c) if self.graph.writes(&f.file, c) => {
                let Some(m) = c.callee.as_member_expression() else {
                    return Err(f.fail("use a bound write operation"));
                };
                let Some(Binding::Field(name)) = self.binding(f, m.object()) else {
                    return Err(f.fail("write a state field"));
                };
                let [arg] = c.arguments.as_slice() else {
                    return Err(f.fail("write one value"));
                };
                let arg = arg
                    .as_expression()
                    .ok_or_else(|| f.fail("write one argument"))?;
                match self.graph.operation(&f.file, c)? {
                    Ty::Method(_, method) if method == "set" => {
                        let value = self.expr(f, arg)?;
                        self.write(f, &name, c.span, value)
                    }
                    Ty::Method(_, method) if method == "push" => self.create(f, &name, c.span, arg),
                    _ => Err(f.fail("unsupported write operation")),
                }
            }
            Expression::CallExpression(c) => {
                self.call(f, c)?;
                Ok(())
            }
            _ => Err(f.fail("use a handler call or state assignment")),
        }
    }

    fn create(
        &mut self,
        f: &mut Frame,
        name: &str,
        span: Span,
        arg: &'a Expression<'a>,
    ) -> Result<()> {
        let Expression::ObjectExpression(obj) = arg.get_inner_expression() else {
            return Err(f.fail("append a row literal"));
        };
        let slot = self
            .state
            .get(name)
            .filter(|s| s.field.is_none())
            .ok_or_else(|| f.fail("append to a row collection"))?;
        let relation = slot.relation;
        let row_type = self.plan.relations[&relation].row_type;
        let mut fields = vec![];
        let mut trace = Trace::new();
        for prop in &obj.properties {
            let ObjectPropertyKind::ObjectProperty(p) = prop else {
                return Err(f.fail("use named fields"));
            };
            let key = p
                .key
                .static_name()
                .filter(|_| !p.computed)
                .ok_or_else(|| f.fail("use named fields"))?;
            let field = *self.lock.fields[&relation.0]
                .active
                .get(key.as_ref())
                .ok_or_else(|| f.fail("unknown row field"))?;
            let value = self.expr(f, &p.value)?;
            trace.extend(value.trace);
            fields.push(RecordEntry {
                field,
                value: value.id,
            });
        }
        let rel = &self.plan.relations[&relation];
        for (&id, def) in &rel.fields {
            if def.floor.is_some() || def.write_ceiling.is_some() {
                return Err(f.fail("use a collection policy for row creation"));
            }
            if !fields.iter().any(|e| e.field == id.0) {
                let constant = def
                    .default
                    .ok_or_else(|| f.fail("provide every required row field"))?;
                let v = f.push(def.ty.ty, Operation::Constant { constant }, Trace::new());
                fields.push(RecordEntry {
                    field: id.0,
                    value: v.id,
                });
            }
        }
        let record = f
            .push(row_type, Operation::RecordNew { fields }, trace.clone())
            .id;
        let path = self
            .sites
            .get(&(f.file.clone(), span.start))
            .ok_or_else(|| f.fail("allocation requires a named handler"))?;
        let site = self
            .lock
            .site_id(path)
            .map_err(|_| f.fail("missing allocation site"))?;
        self.sink(f, span, name, trace, &rel.policies.clone(), None);
        let ty = self.ty(TypeDef::Reference {
            kind: RefKind::RowRef { row_type },
        });
        f.push(
            ty,
            Operation::RowCreate {
                relation,
                site,
                record,
            },
            Trace::new(),
        );
        Ok(())
    }
}
