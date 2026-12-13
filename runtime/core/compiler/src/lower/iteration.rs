//! Iterates snapshots with a block-local index. The loop's leave edge carries
//! the accumulated result, including the empty input case.
use super::*;
use commonfabric_core_oplib::profile::BootstrapLibraryOp as Op;

impl<'a> Lower<'a, '_> {
    pub(super) fn iterate(
        &mut self,
        f: &mut Frame,
        array: Value,
        initial: Option<Value>,
        mut step: impl FnMut(&mut Self, &mut Frame, Value) -> Result<Trace>,
    ) -> Result<Option<Value>> {
        self.iterate_indexed(f, array, initial, |this, inner, item, _| {
            step(this, inner, item)
        })
    }

    pub(super) fn iterate_indexed(
        &mut self,
        f: &mut Frame,
        array: Value,
        initial: Option<Value>,
        mut step: impl FnMut(&mut Self, &mut Frame, Value, ValueId) -> Result<Trace>,
    ) -> Result<Option<Value>> {
        let TypeDef::Array { element } = self.plan.types[array.ty.0 as usize] else {
            return Err(f.fail("expected an array"));
        };
        let int = self.ty(TypeDef::Int);
        let bool_ty = self.ty(TypeDef::Bool);
        let len = f.push(
            int,
            Operation::ArrayLen { array: array.id },
            array.trace.clone(),
        );
        let zero = self.literal(f, TypeDef::Int, Literal::Int { value: 0 });
        let mut inner = self.branch_frame(f, 0)?;
        inner.branch.extend(array.trace.clone());
        inner.block.result = initial.as_ref().map(|v| v.ty);
        let done = inner.push(
            bool_ty,
            Operation::IntCompare {
                op: Comparison::GreaterEqual,
                left: zero.id,
                right: len.id,
            },
            array.trace.clone(),
        );
        let mut leave = self.branch_frame(&inner, 0)?;
        leave.block.exit = Exit::Branch {
            target: Branch {
                kind: BranchKind::Leave,
                depth: 1,
                arguments: initial.iter().map(|v| v.id).collect(),
            },
        };
        let skip = self.branch_frame(&inner, 1)?;
        inner.effect(Operation::If {
            condition: done.id,
            yes: Box::new(leave.into_arm()),
            no: Box::new(skip.into_arm()),
        });
        let item = inner.push(
            element,
            Operation::ArrayGet {
                array: array.id,
                index: zero.id,
                out_of_range: OutOfRange::Fault,
            },
            array.trace.clone(),
        );
        let mut trace = array.trace;
        trace.extend(step(self, &mut inner, item, zero.id)?);
        f.merge_bindings(&inner);
        if !f.pure {
            f.branch.extend(inner.branch.clone());
            f.branch.extend(trace.clone())
        }
        let one = self.literal(&mut inner, TypeDef::Int, Literal::Int { value: 1 });
        let next = inner.push(
            int,
            Operation::IntArithmetic {
                op: Arithmetic::Add,
                left: zero.id,
                right: one.id,
            },
            Trace::new(),
        );
        let args = (0..f.types.len() as u32).map(ValueId).collect::<Vec<_>>();
        let mut back = args.clone();
        back[zero.id.0 as usize] = next.id;
        inner.block.exit = Exit::Branch {
            target: Branch {
                depth: 0,
                kind: BranchKind::Continue,
                arguments: back,
            },
        };
        let op = Operation::Loop {
            initial: args,
            body: Box::new(inner.block),
        };
        if let Some(v) = initial {
            Ok(Some(f.push(v.ty, op, trace)))
        } else {
            f.effect(op);
            Ok(None)
        }
    }

    pub(super) fn for_of(&mut self, f: &mut Frame, st: &'a ForOfStatement<'a>) -> Result<()> {
        let ForStatementLeft::VariableDeclaration(decl) = &st.left else {
            return Err(f.fail("use a loop binding"));
        };
        let rows = self.expr(f, &st.right)?;
        self.iterate(f, rows, None, |this, inner, v| {
            this.bind_value(inner, &decl.declarations[0].id, v)?;
            this.statement(inner, &st.body)?;
            Ok(inner.branch.clone())
        })?;
        Ok(())
    }

    pub(super) fn construct(&mut self, f: &mut Frame, n: &'a NewExpression<'a>) -> Result<Value> {
        let ty = self.scalar(&self.graph.checked(&f.file, n.span)?.clone())?;
        match (&self.plan.types[ty.0 as usize], n.arguments.as_slice()) {
            (TypeDef::Map { .. }, []) => {
                Ok(f.push(ty, Operation::MapNew { entries: vec![] }, Trace::new()))
            }
            (TypeDef::Set { .. }, args) => {
                let set = f.push(ty, Operation::SetNew { values: vec![] }, Trace::new());
                let Some(arg) = args.first() else {
                    return Ok(set);
                };
                let rows = self.expr(
                    f,
                    arg.as_expression()
                        .ok_or_else(|| f.fail("expected set elements"))?,
                )?;
                Ok(self
                    .iterate(f, rows, Some(set.clone()), |_, inner, v| {
                        inner.push(
                            ty,
                            Operation::SetAdd {
                                set: set.id,
                                value: v.id,
                            },
                            v.trace.clone(),
                        );
                        Ok(v.trace)
                    })?
                    .unwrap())
            }
            _ => Err(f.fail("unsupported constructor")),
        }
    }

    pub(super) fn callback_value(
        &mut self,
        f: &mut Frame,
        cb: &'a Expression<'a>,
        item: Value,
    ) -> Result<Value> {
        let Expression::ArrowFunctionExpression(a) = cb.get_inner_expression() else {
            return Err(f.fail("expected an inline callback"));
        };
        let body = Body::arrow(a);
        let [param] = body.params.items.as_slice() else {
            return Err(f.fail("expected one callback parameter"));
        };
        self.bind_value(f, &param.pattern, item)?;
        let result = body
            .returned()
            .ok_or_else(|| f.fail("return a callback value"))?;
        for st in &body.body.statements[..body.body.statements.len() - 1] {
            self.statement(f, st)?
        }
        self.expr(f, result)
    }

    pub(super) fn comparator(
        &mut self,
        file: &str,
        cb: &'a Expression<'a>,
        ty: TypeId,
        wrapped: Option<TypeId>,
    ) -> Result<(FunctionId, Trace)> {
        let (module, body) = match cb.get_inner_expression() {
            Expression::ArrowFunctionExpression(a) => (file.to_owned(), Body::arrow(a)),
            Expression::Identifier(id) => {
                let key = self
                    .graph
                    .target(file, id)
                    .ok_or_else(|| Error::error(file, "PLAN-4", "unknown comparator"))?;
                let body = self
                    .graph
                    .helper(&key)
                    .ok_or_else(|| Error::error(file, "PLAN-4", "expected comparator"))?;
                (key.0, body)
            }
            _ => return Err(Error::error(file, "PLAN-4", "expected a comparator")),
        };
        let mut f = self.frame(&module, true);
        let number = self.ty(TypeDef::Number);
        f.returns = Some(number);
        let params = body
            .params
            .items
            .iter()
            .map(|_| f.param(ty))
            .collect::<Vec<_>>();
        for (p, v) in body.params.items.iter().zip(params) {
            let v = if let Some(element) = wrapped {
                f.column(&v, 0, element)
            } else {
                v
            };
            self.bind_value(&mut f, &p.pattern, v)?;
        }
        let value = self
            .body(&mut f, body)?
            .ok_or_else(|| f.fail("return a comparison"))?;
        let mut trace = value.trace;
        trace.extend(f.branch.iter().cloned());
        Ok((self.finish(f, number, false)?, trace))
    }

    // A helper can take a snapshot of a collection. Keep its relation binding
    // only when the sole use is a membership test at entry, before any writes.
    pub(super) fn probes_parameter(
        &self,
        file: &str,
        body: Body<'a>,
        index: usize,
        arguments: &[Argument],
    ) -> bool {
        // A later argument must not mutate the relation between evaluation
        // of the snapshot and entry into the helper.
        fn read(e: &Expression) -> bool {
            match e.get_inner_expression() {
                Expression::Identifier(_) => true,
                Expression::StaticMemberExpression(field) => read(&field.object),
                _ => false,
            }
        }
        if !arguments[index + 1..]
            .iter()
            .all(|arg| arg.as_expression().is_some_and(read))
        {
            return false;
        }
        let Some(param) = body
            .params
            .items
            .get(index)
            .and_then(|p| p.pattern.get_binding_identifier())
            .and_then(|p| p.symbol_id.get())
        else {
            return false;
        };
        let expr = match body.body.statements.first() {
            Some(Statement::VariableDeclaration(d)) => {
                d.declarations.first().and_then(|d| d.init.as_ref())
            }
            Some(Statement::ReturnStatement(r)) => r.argument.as_ref(),
            _ if body.expression => body.returned(),
            _ => None,
        };
        let Some(Expression::CallExpression(call)) = expr.map(Expression::get_inner_expression)
        else {
            return false;
        };
        let Some(member) = call.callee.as_member_expression() else {
            return false;
        };
        let Expression::Identifier(receiver) = member.object().get_inner_expression() else {
            return false;
        };
        let Ok(Ty::Method(_, method)) = self.graph.operation(file, call) else {
            return false;
        };
        if !matches!(method.as_str(), "find" | "findLast" | "includes")
            || self.probe_target(file, call, method).is_none()
        {
            return false;
        }
        let span = body.body.span;
        self.graph.sources[file]
            .refs
            .range(span.start..span.end)
            .filter(|(_, symbol)| **symbol == param)
            .map(|(offset, _)| *offset)
            .eq([receiver.span.start])
    }

    fn probe_target(
        &self,
        file: &str,
        call: &'a CallExpression<'a>,
        method: &str,
    ) -> Option<&'a Expression<'a>> {
        if method == "includes" {
            match call.arguments.as_slice() {
                [arg] => arg.as_expression(),
                _ => None,
            }
        } else {
            let body = self.graph.callback(file, call).ok()?;
            let [param] = body.params.items.as_slice() else {
                return None;
            };
            let symbol = param.pattern.get_binding_identifier()?.symbol_id.get()?;
            let Some(Expression::BinaryExpression(test)) =
                body.returned().map(Expression::get_inner_expression)
            else {
                return None;
            };
            if body.body.statements.len() != 1 || test.operator.as_str() != "===" {
                return None;
            }
            let item = |e: &Expression| {
                matches!(e.get_inner_expression(), Expression::Identifier(id)
                    if self.graph.sources[file].refs.get(&id.span.start) == Some(&symbol))
            };
            if item(&test.left) {
                Some(&test.right)
            } else if item(&test.right) {
                Some(&test.left)
            } else {
                None
            }
        }
    }

    // Only an identity comparison against an already bound row is a point
    // read. A predicate with additional tests still needs its callback.
    fn membership(
        &mut self,
        f: &mut Frame,
        call: &'a CallExpression<'a>,
        method: &str,
        source: &str,
    ) -> Result<Option<Value>> {
        let Some(target) = self.probe_target(&f.file, call, method) else {
            return Ok(None);
        };
        let ty = match self.binding(f, target) {
            Some(Binding::Local(v)) => v.ty,
            Some(Binding::EventField(name)) if f.events.contains_key(&name) => f.events[&name].1,
            _ => return Ok(None),
        };
        let relation = self.state[source].relation;
        let rel = &self.plan.relations[&relation];
        if !matches!(self.plan.types[ty.0 as usize],TypeDef::Reference{kind:RefKind::RowRef{row_type}} if row_type==rel.row_type)
        {
            return Ok(None);
        }
        let membership = self.influence(
            f,
            source,
            call.span,
            rel.policies.existence,
            rel.policies.write_ceiling != rel.policies.declared_floor,
        );
        let mut probe = self.expr(f, target)?;
        probe.trace.insert(membership);
        f.branch.extend(probe.trace.iter().cloned());
        let found = f.push(
            self.optional(ty),
            Operation::RowResolve {
                relation,
                row: probe.id,
            },
            probe.trace,
        );
        Ok(Some(if method == "includes" {
            f.push(
                self.ty(TypeDef::Bool),
                Operation::OptionalIsSome { value: found.id },
                found.trace,
            )
        } else {
            found
        }))
    }

    pub(super) fn regex(&mut self, f: &Frame, e: &Expression) -> Result<ConstantId> {
        let Expression::RegExpLiteral(r) = e.get_inner_expression() else {
            return Err(f.fail("expected a regular expression literal"));
        };
        let flags = r.regex.flags;
        if flags.intersects(RegExpFlags::D | RegExpFlags::V | RegExpFlags::Y) {
            return Err(f.fail("unsupported regex flags"));
        }
        let id = ConstantId(self.plan.constants.len() as u32);
        self.plan.constants.push(Constant::Regex {
            source: r.regex.pattern.text.as_str().into(),
            global: flags.contains(RegExpFlags::G),
            ignore_case: flags.contains(RegExpFlags::I),
            multiline: flags.contains(RegExpFlags::M),
            dot_all: flags.contains(RegExpFlags::S),
            unicode: flags.contains(RegExpFlags::U),
        });
        Ok(id)
    }

    pub(super) fn intrinsic(&mut self, f: &mut Frame, c: &'a CallExpression<'a>) -> Result<Value> {
        let args = c
            .arguments
            .iter()
            .map(|a| {
                a.as_expression()
                    .ok_or_else(|| f.fail("expected a positional argument"))
            })
            .collect::<Result<Vec<_>>>()?;
        let target = self.graph.operation(&f.file, c)?.clone();
        if matches!(&target,Ty::Builtin(n) if n=="String") {
            let value = self.expr(f, args[0])?;
            return self.stringify(f, value);
        }
        if let Ty::Author(n) = &target {
            return self.search(f, c, &args, n);
        }
        let Ty::Method(receiver, name) = target else {
            return Err(f.fail("unexpected call"));
        };
        let m = c
            .callee
            .as_member_expression()
            .ok_or_else(|| f.fail("expected a method"))?;
        let bool_ty = self.ty(TypeDef::Bool);
        let int = self.ty(TypeDef::Int);
        match (receiver.as_ref(), name.as_str()) {
            (Ty::Number | Ty::Numeric(_), "toString") if args.is_empty() => {
                let value = self.expr(f, m.object())?;
                return self.stringify(f, value);
            }
            (Ty::Builtin(owner), _) if owner == "Math" => {
                let op = match name.as_str() {
                    "floor" => Op::MathFloor,
                    "ceil" => Op::MathCeil,
                    "round" => Op::MathRound,
                    "trunc" => Op::MathTrunc,
                    "abs" => Op::MathAbs,
                    "min" => Op::MathMin,
                    "max" => Op::MathMax,
                    _ => return Err(f.fail("unsupported math method")),
                };
                let values = args
                    .iter()
                    .map(|e| self.expr(f, e))
                    .collect::<Result<_>>()?;
                return Ok(self.library(f, op, TypeDef::Number, values));
            }
            (Ty::Builtin(_), "isSafeInteger") => {
                let values = args
                    .iter()
                    .map(|e| self.expr(f, e))
                    .collect::<Result<_>>()?;
                return Ok(self.library(f, Op::NumberIsSafeInteger, TypeDef::Bool, values));
            }
            (Ty::Builtin(_), "from") => {
                let set = self.expr(f, args[0])?;
                let TypeDef::Set { element } = self.plan.types[set.ty.0 as usize] else {
                    return Err(f.fail("expected set"));
                };
                return Ok(f.push(
                    self.ty(TypeDef::Array { element }),
                    Operation::SetValues { set: set.id },
                    set.trace,
                ));
            }
            (Ty::Regex, "test") => {
                let id = self.regex(f, m.object())?;
                let v = self.expr(f, args[0])?;
                return Ok(f.push(
                    bool_ty,
                    Operation::Library {
                        op: LibraryOpId(Op::RegExpTest as u32),
                        arguments: vec![v.id],
                        regex: Some(id),
                    },
                    v.trace,
                ));
            }
            _ => {}
        }
        if !f.pure
            && matches!(name.as_str(), "find" | "findLast" | "includes")
            && let Some(Binding::Field(source)) = self.binding(f, m.object())
            && self.state.get(&source).is_some_and(|s| s.field.is_none())
            && let Some(value) = self.membership(f, c, &name, &source)?
        {
            return Ok(value);
        }
        let mut array = if let Some(Binding::Field(n)) = self.binding(f, m.object())
            && let Some(slot) = self.state.get(&n)
            && let TypeDef::Reference {
                kind: RefKind::Members { interface },
            } = self.plan.types[self.plan.inputs[&slot.input].ty.0 as usize]
        {
            let input = slot.input;
            let query = QueryId(input.0);
            let element = self.ty(TypeDef::Reference {
                kind: RefKind::Instance { interface },
            });
            self.plan.queries.entry(query).or_insert_with(|| QueryDef {
                parameters: vec![],
                nodes: vec![QueryNode {
                    row_type: element,
                    operator: Operator::Input {
                        input,
                        arguments: Map::new(),
                    },
                }],
                output: QueryEdge {
                    node: NodeId(0),
                    row_type: element,
                },
                viewer_dependent: false,
                inputs: [ViewInput::Binding { input }].into(),
                identity: ElementIdentity::Input { from: NodeId(0) },
                row_set_mode: RowSetMode::Strict,
                evaluation: Evaluation::Recompute,
                guards: vec![],
            });
            let trace = self.read(f, &n, c.span)?.trace;
            f.push(
                self.ty(TypeDef::Array { element }),
                Operation::Query {
                    query,
                    arguments: vec![],
                    cardinality: Cardinality::Many,
                },
                trace,
            )
        } else {
            self.expr(f, m.object())?
        };
        if name == "has" || name == "get" || name == "set" {
            let key = self.expr(f, args[0])?;
            let key = match self.plan.types[array.ty.0 as usize] {
                TypeDef::Map { key: ty, .. } | TypeDef::Set { element: ty } => {
                    self.cast_value(f, key, ty)?
                }
                _ => key,
            };
            array.trace.extend(key.trace);
            let map = array.id;
            let (ty, op) = match self.plan.types[array.ty.0 as usize] {
                TypeDef::Set { .. } if name == "has" => (
                    bool_ty,
                    Operation::SetHas {
                        set: map,
                        value: key.id,
                    },
                ),
                TypeDef::Map { value, .. } if name == "get" => {
                    (self.optional(value), Operation::MapGet { map, key: key.id })
                }
                TypeDef::Map { .. } if name == "set" => {
                    let v = self.expr(f, args[1])?;
                    array.trace.extend(v.trace);
                    array.trace.extend(f.branch.iter().cloned());
                    for binding in f.env.values_mut() {
                        if let Binding::Local(value) = binding
                            && value.id == map
                        {
                            value.trace.extend(array.trace.iter().cloned());
                        }
                    }
                    (
                        array.ty,
                        Operation::MapSet {
                            map,
                            key: key.id,
                            value: v.id,
                        },
                    )
                }
                _ => return Err(f.fail("unsupported collection operation")),
            };
            return Ok(f.push(ty, op, array.trace));
        }
        let TypeDef::Array { element } = self.plan.types[array.ty.0 as usize] else {
            return Err(f.fail(&format!("unsupported method {name} on {receiver:?}")));
        };
        let scalar = matches!(
            self.plan.types[element.0 as usize],
            TypeDef::Number | TypeDef::String | TypeDef::Bool | TypeDef::Int | TypeDef::Unit
        );
        let library = match name.as_str() {
            "join" => Some((Op::ArrayJoin, TypeDef::String)),
            "at" if scalar => Some((Op::ArrayAt, TypeDef::Optional { value: element })),
            "includes" if scalar => Some((Op::ArrayIncludes, TypeDef::Bool)),
            "indexOf" if scalar => Some((Op::ArrayIndexOf, TypeDef::Number)),
            "lastIndexOf" if scalar => Some((Op::ArrayLastIndexOf, TypeDef::Number)),
            "keys" if scalar => Some((
                Op::ArrayKeys,
                TypeDef::Array {
                    element: self.ty(TypeDef::Number),
                },
            )),
            "concat" if scalar => Some((Op::ArrayConcat, TypeDef::Array { element })),
            "with" if scalar => Some((Op::ArrayWith, TypeDef::Array { element })),
            "toSpliced" if scalar => Some((Op::ArrayToSpliced, TypeDef::Array { element })),
            "toSorted" if scalar && args.is_empty() => {
                Some((Op::ArrayToSorted, TypeDef::Array { element }))
            }
            _ => None,
        };
        if let Some((op, result)) = library {
            let mut values = vec![array];
            for e in args {
                values.push(self.expr(f, e)?)
            }
            return Ok(self.library(f, op, result, values));
        }
        if name == "at" {
            // Row handles and other opaque values cannot cross the library
            // boundary. Normalize the index before the typed array read.
            let raw = self.expr(f, args[0])?;
            let index = self.library(f, Op::MathTrunc, TypeDef::Number, vec![raw]);
            let zero = self.literal(
                f,
                TypeDef::Number,
                Literal::Number {
                    value: Number::new(0.),
                },
            );
            let nan = self.library(f, Op::NumberIsNaN, TypeDef::Bool, vec![index.clone()]);
            let yes = self.branch_frame(f, 0)?;
            let no = self.branch_frame(f, 1)?;
            let index = f.push(
                index.ty,
                Operation::If {
                    condition: nan.id,
                    yes: Box::new(yes.arm(index.ty, Some(zero.id))),
                    no: Box::new(no.arm(index.ty, Some(index.id))),
                },
                index.trace,
            );
            let negative = self.binary(f, index.clone(), "<", zero)?;
            let mut yes = self.branch_frame(f, 0)?;
            let no = self.branch_frame(f, 1)?;
            let length = self.array_length(&mut yes, array.clone());
            let relative = self.binary(&mut yes, length, "+", index.clone())?;
            let index = f.push(
                index.ty,
                Operation::If {
                    condition: negative.id,
                    yes: Box::new(yes.arm(index.ty, Some(relative.id))),
                    no: Box::new(no.arm(index.ty, Some(index.id))),
                },
                index.trace,
            );
            array.trace.extend(index.trace);
            return Ok(f.push(
                self.optional(element),
                Operation::ArrayGet {
                    array: array.id,
                    index: index.id,
                    out_of_range: OutOfRange::Absent,
                },
                array.trace,
            ));
        }
        if matches!(
            name.as_str(),
            "slice" | "values" | "toSorted" | "toReversed" | "findLast"
        ) {
            let mut bounds = vec![];
            if name == "slice" {
                for e in &args {
                    let v = self.expr(f, e)?;
                    array.trace.extend(v.trace);
                    bounds.push(v.id);
                }
            }
            let start = bounds
                .first()
                .copied()
                .unwrap_or_else(|| self.literal(f, TypeDef::Int, Literal::Int { value: 0 }).id);
            array = f.push(
                array.ty,
                Operation::ArraySlice {
                    array: array.id,
                    start,
                    end: bounds.get(1).copied(),
                },
                array.trace,
            );
            if matches!(name.as_str(), "slice" | "values") {
                return Ok(array);
            }
            if name == "toSorted" {
                let [comparator] = args.as_slice() else {
                    return Err(f.fail("provide a sorting comparator"));
                };
                if matches!(
                    self.plan.types[element.0 as usize],
                    TypeDef::Reference { .. }
                ) {
                    // A comparator receives values from an array with no binding
                    // provenance. Resolve row handles inside the comparator.
                    let wrapper = self.layout(&[element]);
                    let mut wrapped = self.map_values(f, array, wrapper, |this, inner, v| {
                        Ok(this.value_record(inner, wrapper, &[v]))
                    })?;
                    let (compare, trace) =
                        self.comparator(&f.file, comparator, wrapper, Some(element))?;
                    wrapped.trace.extend(trace);
                    let sorted = f.push(
                        wrapped.ty,
                        Operation::ArraySort {
                            array: wrapped.id,
                            compare,
                            captures: vec![],
                        },
                        wrapped.trace,
                    );
                    return self.map_values(f, sorted, element, |_, inner, v| {
                        Ok(inner.column(&v, 0, element))
                    });
                }
                let (compare, trace) = self.comparator(&f.file, comparator, element, None)?;
                array.trace.extend(trace);
                return Ok(f.push(
                    array.ty,
                    Operation::ArraySort {
                        array: array.id,
                        compare,
                        captures: vec![],
                    },
                    array.trace,
                ));
            }
            array = f.push(
                array.ty,
                Operation::ArrayReverse { array: array.id },
                array.trace,
            );
            if name == "toReversed" {
                return Ok(array);
            }
        }
        let arg = args.first().ok_or_else(|| f.fail("missing callback"))?;
        let probe = if name == "includes" {
            let value = self.expected(f, arg, element)?;
            if let Some(start) = args.get(1) {
                let start = self.expr(f, start)?;
                array.trace.extend(start.trace);
                array = f.push(
                    array.ty,
                    Operation::ArraySlice {
                        array: array.id,
                        start: start.id,
                        end: None,
                    },
                    array.trace,
                );
            }
            Some(value)
        } else {
            None
        };
        // Loop-carried writable handles have no provable reference origin.
        // Snapshot fields used by a read-only predicate before entering it.
        let mut snapshots = Map::new();
        if !f.pure
            && !self
                .graph
                .facts
                .writes
                .contains(&(f.file.clone(), arg.span().start))
            && let Expression::ArrowFunctionExpression(cb) = arg.get_inner_expression()
        {
            let span = cb.body.span;
            let mut reads = Map::new();
            for (_, m) in self.graph.sources[f.file.as_str()]
                .accesses
                .range(span.start..span.end)
            {
                let name = m.property.name.as_str();
                if matches!(self.binding(f, &m.object), Some(Binding::State))
                    && self.state.get(name).is_some_and(|s| s.field.is_some())
                {
                    reads.insert(name.to_owned(), m.span);
                }
            }
            for (name, span) in reads {
                let v = self.read(f, &name, span)?;
                snapshots.insert(name, v);
            }
        }
        let init = match name.as_str() {
            "map" | "filter" => {
                let ty = if name == "map" {
                    self.scalar(&self.graph.checked(&f.file, c.span)?.clone())?
                } else {
                    array.ty
                };
                f.push(ty, Operation::ArrayNew { elements: vec![] }, Trace::new())
            }
            "find" | "findLast" => f.push(
                self.optional(element),
                Operation::OptionalNone,
                Trace::new(),
            ),
            "some" | "includes" | "every" => self.literal(
                f,
                TypeDef::Bool,
                Literal::Bool {
                    value: name == "every",
                },
            ),
            _ => return Err(f.fail(&format!("unsupported array method {name}"))),
        };
        Ok(self
            .iterate(f, array, Some(init.clone()), |this, inner, item| {
                inner.snapshots.extend(snapshots.clone());
                let test = if let Some(probe) = &probe {
                    this.binary(inner, item.clone(), "===", probe.clone())?
                } else {
                    this.callback_value(inner, arg, item.clone())?
                };
                if name == "map" {
                    inner.push(
                        int,
                        Operation::ArrayPush {
                            array: init.id,
                            value: test.id,
                        },
                        test.trace.clone(),
                    );
                } else {
                    let mut yes = this.branch_frame(inner, 0)?;
                    let mut no = this.branch_frame(inner, 1)?;
                    if name == "filter" {
                        yes.push(
                            int,
                            Operation::ArrayPush {
                                array: init.id,
                                value: item.id,
                            },
                            item.trace,
                        );
                    } else {
                        let arm = if name == "every" { &mut no } else { &mut yes };
                        let matched = if name.starts_with("find") {
                            this.cast_value(arm, item, init.ty)?
                        } else {
                            test.clone()
                        };
                        arm.block.exit = Exit::Branch {
                            target: Branch {
                                kind: BranchKind::Leave,
                                depth: 1,
                                arguments: vec![matched.id],
                            },
                        };
                    }
                    inner.effect(Operation::If {
                        condition: test.id,
                        yes: Box::new(yes.into_arm()),
                        no: Box::new(no.into_arm()),
                    });
                }
                Ok(test.trace)
            })?
            .unwrap())
    }
}
